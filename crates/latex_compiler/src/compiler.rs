use anyhow::Result;
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Task};
use language::{Buffer, BufferEvent};
use project::{buffer_store::BufferStoreEvent, Project};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use util::ResultExt as _;

const DEBOUNCE_DURATION: Duration = Duration::from_millis(500);
const SUCCESS_DISPLAY_DURATION: Duration = Duration::from_secs(3);

const LATEX_EXTENSIONS: &[&str] = &["tex", "bib", "cls", "sty"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompilationState {
    Idle,
    Compiling,
    Success,
    Error,
}

pub enum CompilerEvent {
    StateChanged(CompilationState),
}

pub struct LatexCompiler {
    project: Entity<Project>,
    state: CompilationState,
    auto_compile_enabled: bool,
    compile_log: String,
    debounce_task: Option<Task<()>>,
    compilation_task: Option<Task<()>>,
    success_reset_task: Option<Task<()>>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl EventEmitter<CompilerEvent> for LatexCompiler {}

impl LatexCompiler {
    pub fn new(
        project: Entity<Project>,
        cx: &mut Context<Self>,
    ) -> Self {
        let buffer_store = project.read(cx).buffer_store().clone();

        let mut subscriptions = Vec::new();

        subscriptions.push(cx.subscribe(&buffer_store, |this, _, event, cx| {
            if let BufferStoreEvent::BufferAdded(buffer) = event {
                this.subscribe_to_buffer(buffer, cx);
            }
        }));

        Self {
            project,
            state: CompilationState::Idle,
            auto_compile_enabled: true,
            compile_log: String::new(),
            debounce_task: None,
            compilation_task: None,
            success_reset_task: None,
            _subscriptions: subscriptions,
        }
    }

    fn subscribe_to_buffer(
        &mut self,
        buffer: &Entity<Buffer>,
        cx: &mut Context<Self>,
    ) {
        let subscription = cx.subscribe(buffer, |this, buffer, event, cx| {
            if matches!(event, BufferEvent::Saved) {
                this.on_buffer_saved(&buffer, cx);
            }
        });
        self._subscriptions.push(subscription);
    }

    fn on_buffer_saved(
        &mut self,
        buffer: &Entity<Buffer>,
        cx: &mut Context<Self>,
    ) {
        if !self.auto_compile_enabled {
            return;
        }

        let has_relevant_extension = buffer.read(cx).file().is_some_and(|file| {
            file.path()
                .extension()
                .is_some_and(|ext| LATEX_EXTENSIONS.contains(&ext))
        });

        if !has_relevant_extension {
            return;
        }

        self.schedule_compilation(cx);
    }

    fn schedule_compilation(&mut self, cx: &mut Context<Self>) {
        self.debounce_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE_DURATION).await;
            this.update(cx, |this, cx| {
                this.run_compilation(cx);
            })
            .log_err();
        }));
    }

    pub fn compile_now(&mut self, cx: &mut Context<Self>) {
        self.debounce_task = None;
        self.run_compilation(cx);
    }

    pub fn stop_compilation(&mut self, cx: &mut Context<Self>) {
        self.compilation_task = None;
        self.debounce_task = None;
        self.set_state(CompilationState::Idle, cx);
    }

    pub fn toggle_auto_compile(&mut self, cx: &mut Context<Self>) {
        self.auto_compile_enabled = !self.auto_compile_enabled;
        cx.notify();
    }

    pub fn state(&self) -> CompilationState {
        self.state
    }

    pub fn auto_compile_enabled(&self) -> bool {
        self.auto_compile_enabled
    }

    pub fn compile_log(&self) -> &str {
        &self.compile_log
    }

    fn set_state(&mut self, state: CompilationState, cx: &mut Context<Self>) {
        self.state = state;
        cx.emit(CompilerEvent::StateChanged(state));
        cx.notify();
    }

    fn run_compilation(&mut self, cx: &mut Context<Self>) {
        let Some(main_tex_path) = self.find_main_tex_file(cx) else {
            self.compile_log = "No main .tex file found (looking for \\documentclass)".to_string();
            self.set_state(CompilationState::Error, cx);
            return;
        };

        let Some(working_directory) = main_tex_path.parent().map(|p| p.to_path_buf()) else {
            self.compile_log = "Could not determine working directory".to_string();
            self.set_state(CompilationState::Error, cx);
            return;
        };

        let file_name = main_tex_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        self.set_state(CompilationState::Compiling, cx);
        self.compile_log = format!("Compiling {}...\n", file_name);
        self.success_reset_task = None;

        let compilation_task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    run_latexmk(&working_directory, &file_name)
                })
                .await;

            this.update(cx, |this, cx| {
                match result {
                    Ok((exit_success, stdout, stderr)) => {
                        this.compile_log.push_str(&stdout);
                        if !stderr.is_empty() {
                            this.compile_log.push_str("\n--- stderr ---\n");
                            this.compile_log.push_str(&stderr);
                        }

                        if exit_success {
                            this.set_state(CompilationState::Success, cx);
                            this.success_reset_task =
                                Some(cx.spawn(async move |this, cx| {
                                    cx.background_executor()
                                        .timer(SUCCESS_DISPLAY_DURATION)
                                        .await;
                                    this.update(cx, |this, cx| {
                                        if this.state == CompilationState::Success {
                                            this.set_state(CompilationState::Idle, cx);
                                        }
                                    })
                                    .log_err();
                                }));
                        } else {
                            this.set_state(CompilationState::Error, cx);
                        }
                    }
                    Err(error) => {
                        this.compile_log
                            .push_str(&format!("\nCompilation failed: {}\n", error));
                        this.set_state(CompilationState::Error, cx);
                    }
                }
            })
            .log_err();
        });

        self.compilation_task = Some(compilation_task);
    }

    fn find_main_tex_file(&self, cx: &App) -> Option<PathBuf> {
        for worktree in self.project.read(cx).worktrees(cx) {
            let worktree_read = worktree.read(cx);
            let abs_path = worktree_read.abs_path();

            for entry in worktree_read.files(false, 0) {
                let path = &entry.path;
                if path.extension() == Some("tex") {
                    let full_path = abs_path.join(path.as_std_path());
                    if let Ok(contents) = std::fs::read_to_string(&full_path) {
                        if contents.contains("\\documentclass") {
                            return Some(full_path);
                        }
                    }
                }
            }
        }
        None
    }
}

fn run_latexmk(
    working_directory: &Path,
    file_name: &str,
) -> Result<(bool, String, String)> {
    let output = std::process::Command::new("latexmk")
        .args([
            "-pdf",
            "-interaction=nonstopmode",
            "-synctex=1",
            file_name,
        ])
        .current_dir(working_directory)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    Ok((output.status.success(), stdout, stderr))
}
