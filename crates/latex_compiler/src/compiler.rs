use anyhow::Result;
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Task};
use language::{Buffer, BufferEvent};
use project::{buffer_store::BufferStoreEvent, Project};
use regex::Regex;
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::LazyLock,
    time::Duration,
};
use util::ResultExt as _;

const DEBOUNCE_DURATION: Duration = Duration::from_millis(500);
const SUCCESS_DISPLAY_DURATION: Duration = Duration::from_secs(3);

const LATEX_EXTENSIONS: &[&str] = &["tex", "bib", "cls", "sty"];
const CONFIG_FILE_NAME: &str = ".latexide.toml";

static TEX_REFERENCE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\(input|include|bibliography)\{([^}]+)\}")
        .expect("tex reference regex is valid")
});

#[derive(Debug, Deserialize, Default)]
struct LatexProjectConfig {
    main: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TexIncludeKind {
    Input,
    Include,
    Bibliography,
}

#[derive(Debug, Clone)]
pub struct TexInclude {
    pub kind: TexIncludeKind,
    pub raw_path: String,
    pub resolved_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct TexProjectStructure {
    pub root_file: PathBuf,
    pub includes: Vec<TexInclude>,
}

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
    root_tex_files: Vec<PathBuf>,
    project_structure: Option<TexProjectStructure>,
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
            root_tex_files: Vec::new(),
            project_structure: None,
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

    pub fn root_tex_files(&self) -> &[PathBuf] {
        &self.root_tex_files
    }

    pub fn project_structure(&self) -> Option<&TexProjectStructure> {
        self.project_structure.as_ref()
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

        self.build_project_structure(&main_tex_path);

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

    fn find_main_tex_file(&mut self, cx: &App) -> Option<PathBuf> {
        if let Some(config_path) = self.find_main_from_config(cx) {
            self.root_tex_files = vec![config_path.clone()];
            return Some(config_path);
        }

        let mut candidates = Vec::new();

        for worktree in self.project.read(cx).worktrees(cx) {
            let worktree_read = worktree.read(cx);
            let abs_path = worktree_read.abs_path();

            for entry in worktree_read.files(false, 0) {
                let path = &entry.path;
                if path.extension() == Some("tex") {
                    let full_path = abs_path.join(path.as_std_path());
                    if let Ok(contents) = std::fs::read_to_string(&full_path) {
                        if contents.contains("\\documentclass") {
                            candidates.push(full_path);
                        }
                    }
                }
            }
        }

        self.root_tex_files = candidates.clone();

        if candidates.len() > 1 {
            log::info!(
                "Found {} root .tex files with \\documentclass; using first: {:?}",
                candidates.len(),
                candidates.first()
            );
        }

        candidates.into_iter().next()
    }

    fn find_main_from_config(&self, cx: &App) -> Option<PathBuf> {
        for worktree in self.project.read(cx).worktrees(cx) {
            let worktree_read = worktree.read(cx);
            let abs_path = worktree_read.abs_path();
            let config_path = abs_path.join(CONFIG_FILE_NAME);

            if let Ok(contents) = std::fs::read_to_string(&config_path) {
                match toml::from_str::<LatexProjectConfig>(&contents) {
                    Ok(config) => {
                        if let Some(main_file) = config.main {
                            let main_path = abs_path.join(&main_file);
                            if main_path.exists() {
                                log::info!(
                                    "Using main .tex file from {}: {:?}",
                                    CONFIG_FILE_NAME,
                                    main_path
                                );
                                return Some(main_path);
                            } else {
                                log::warn!(
                                    "{} specifies main = {:?} but file does not exist at {:?}",
                                    CONFIG_FILE_NAME,
                                    main_file,
                                    main_path
                                );
                            }
                        }
                    }
                    Err(error) => {
                        log::warn!("Failed to parse {}: {}", CONFIG_FILE_NAME, error);
                    }
                }
            }
        }
        None
    }

    fn build_project_structure(&mut self, main_tex_path: &Path) {
        let worktree_root = main_tex_path.parent().unwrap_or(main_tex_path);
        let includes = resolve_tex_references(main_tex_path, worktree_root);

        self.project_structure = Some(TexProjectStructure {
            root_file: main_tex_path.to_path_buf(),
            includes,
        });
    }
}

fn resolve_tex_references(file_path: &Path, worktree_root: &Path) -> Vec<TexInclude> {
    let contents = match std::fs::read_to_string(file_path) {
        Ok(contents) => contents,
        Err(error) => {
            log::warn!("Could not read {:?} for reference resolution: {}", file_path, error);
            return Vec::new();
        }
    };

    let file_directory = file_path.parent().unwrap_or(worktree_root);

    TEX_REFERENCE_REGEX
        .captures_iter(&contents)
        .filter_map(|captures| {
            let kind_str = captures.get(1)?.as_str();
            let raw_path = captures.get(2)?.as_str().to_string();

            let kind = match kind_str {
                "input" => TexIncludeKind::Input,
                "include" => TexIncludeKind::Include,
                "bibliography" => TexIncludeKind::Bibliography,
                _ => return None,
            };

            let resolved_path = resolve_include_path(&raw_path, &kind, file_directory, worktree_root);

            Some(TexInclude {
                kind,
                raw_path,
                resolved_path,
            })
        })
        .collect()
}

fn resolve_include_path(
    raw_path: &str,
    kind: &TexIncludeKind,
    file_directory: &Path,
    worktree_root: &Path,
) -> Option<PathBuf> {
    let extension = match kind {
        TexIncludeKind::Input | TexIncludeKind::Include => "tex",
        TexIncludeKind::Bibliography => "bib",
    };

    let has_extension = Path::new(raw_path).extension().is_some();

    let candidates = if has_extension {
        vec![
            file_directory.join(raw_path),
            worktree_root.join(raw_path),
        ]
    } else {
        let with_extension = format!("{}.{}", raw_path, extension);
        vec![
            file_directory.join(&with_extension),
            worktree_root.join(&with_extension),
            file_directory.join(raw_path),
            worktree_root.join(raw_path),
        ]
    };

    candidates.into_iter().find(|candidate| candidate.exists())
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_resolve_tex_references_input() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let root = temp_dir.path();

        let main_content = r#"\documentclass{article}
\begin{document}
\input{chapter1}
\input{sections/intro.tex}
\end{document}"#;
        fs::write(root.join("main.tex"), main_content).expect("failed to write main.tex");
        fs::write(root.join("chapter1.tex"), "Chapter 1 content").expect("failed to write chapter1.tex");
        fs::create_dir_all(root.join("sections")).expect("failed to create sections dir");
        fs::write(root.join("sections/intro.tex"), "Intro content").expect("failed to write intro.tex");

        let includes = resolve_tex_references(&root.join("main.tex"), root);

        assert_eq!(includes.len(), 2);
        assert_eq!(includes[0].kind, TexIncludeKind::Input);
        assert_eq!(includes[0].raw_path, "chapter1");
        assert!(includes[0].resolved_path.is_some());
        assert!(includes[0]
            .resolved_path
            .as_ref()
            .expect("resolved path should exist")
            .ends_with("chapter1.tex"));

        assert_eq!(includes[1].kind, TexIncludeKind::Input);
        assert_eq!(includes[1].raw_path, "sections/intro.tex");
        assert!(includes[1].resolved_path.is_some());
    }

    #[test]
    fn test_resolve_tex_references_include() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let root = temp_dir.path();

        let main_content = r#"\documentclass{article}
\begin{document}
\include{appendix}
\end{document}"#;
        fs::write(root.join("main.tex"), main_content).expect("failed to write main.tex");
        fs::write(root.join("appendix.tex"), "Appendix content").expect("failed to write appendix.tex");

        let includes = resolve_tex_references(&root.join("main.tex"), root);

        assert_eq!(includes.len(), 1);
        assert_eq!(includes[0].kind, TexIncludeKind::Include);
        assert_eq!(includes[0].raw_path, "appendix");
        assert!(includes[0].resolved_path.is_some());
    }

    #[test]
    fn test_resolve_tex_references_bibliography() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let root = temp_dir.path();

        let main_content = r#"\documentclass{article}
\begin{document}
\bibliography{refs}
\end{document}"#;
        fs::write(root.join("main.tex"), main_content).expect("failed to write main.tex");
        fs::write(root.join("refs.bib"), "@article{...}").expect("failed to write refs.bib");

        let includes = resolve_tex_references(&root.join("main.tex"), root);

        assert_eq!(includes.len(), 1);
        assert_eq!(includes[0].kind, TexIncludeKind::Bibliography);
        assert_eq!(includes[0].raw_path, "refs");
        assert!(includes[0].resolved_path.is_some());
        assert!(includes[0]
            .resolved_path
            .as_ref()
            .expect("resolved path should exist")
            .ends_with("refs.bib"));
    }

    #[test]
    fn test_resolve_tex_references_missing_file() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let root = temp_dir.path();

        let main_content = r#"\documentclass{article}
\begin{document}
\input{nonexistent}
\end{document}"#;
        fs::write(root.join("main.tex"), main_content).expect("failed to write main.tex");

        let includes = resolve_tex_references(&root.join("main.tex"), root);

        assert_eq!(includes.len(), 1);
        assert_eq!(includes[0].raw_path, "nonexistent");
        assert!(includes[0].resolved_path.is_none());
    }

    #[test]
    fn test_resolve_tex_references_no_references() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let root = temp_dir.path();

        let main_content = r#"\documentclass{article}
\begin{document}
Hello world
\end{document}"#;
        fs::write(root.join("main.tex"), main_content).expect("failed to write main.tex");

        let includes = resolve_tex_references(&root.join("main.tex"), root);

        assert!(includes.is_empty());
    }

    #[test]
    fn test_resolve_tex_references_nonexistent_file() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let root = temp_dir.path();

        let includes = resolve_tex_references(&root.join("does_not_exist.tex"), root);

        assert!(includes.is_empty());
    }

    #[test]
    fn test_resolve_include_path_with_extension() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let root = temp_dir.path();

        fs::write(root.join("chapter.tex"), "content").expect("failed to write chapter.tex");

        let result = resolve_include_path("chapter.tex", &TexIncludeKind::Input, root, root);
        assert!(result.is_some());
        assert!(result
            .expect("should resolve")
            .ends_with("chapter.tex"));
    }

    #[test]
    fn test_resolve_include_path_without_extension() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let root = temp_dir.path();

        fs::write(root.join("chapter.tex"), "content").expect("failed to write chapter.tex");

        let result = resolve_include_path("chapter", &TexIncludeKind::Input, root, root);
        assert!(result.is_some());
        assert!(result
            .expect("should resolve")
            .ends_with("chapter.tex"));
    }

    #[test]
    fn test_resolve_include_path_bib() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let root = temp_dir.path();

        fs::write(root.join("refs.bib"), "@article{...}").expect("failed to write refs.bib");

        let result = resolve_include_path("refs", &TexIncludeKind::Bibliography, root, root);
        assert!(result.is_some());
        assert!(result
            .expect("should resolve")
            .ends_with("refs.bib"));
    }

    #[test]
    fn test_resolve_include_path_not_found() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let root = temp_dir.path();

        let result = resolve_include_path("nonexistent", &TexIncludeKind::Input, root, root);
        assert!(result.is_none());
    }

    #[test]
    fn test_latex_project_config_deserialization() {
        let toml_str = r#"main = "thesis.tex""#;
        let config: LatexProjectConfig = toml::from_str(toml_str).expect("failed to parse config");
        assert_eq!(config.main, Some("thesis.tex".to_string()));
    }

    #[test]
    fn test_latex_project_config_empty() {
        let toml_str = "";
        let config: LatexProjectConfig = toml::from_str(toml_str).expect("failed to parse empty config");
        assert_eq!(config.main, None);
    }

    #[test]
    fn test_latex_project_config_no_main() {
        let toml_str = r#"other_key = "value""#;
        let config: Result<LatexProjectConfig, _> = toml::from_str(toml_str);
        assert!(config.is_ok());
        assert_eq!(config.expect("should parse").main, None);
    }

    #[test]
    fn test_multiple_references_in_one_file() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let root = temp_dir.path();

        let main_content = r#"\documentclass{article}
\begin{document}
\input{chapter1}
\include{chapter2}
\bibliography{refs}
\end{document}"#;
        fs::write(root.join("main.tex"), main_content).expect("failed to write main.tex");
        fs::write(root.join("chapter1.tex"), "Ch1").expect("failed to write chapter1.tex");
        fs::write(root.join("chapter2.tex"), "Ch2").expect("failed to write chapter2.tex");
        fs::write(root.join("refs.bib"), "@article{...}").expect("failed to write refs.bib");

        let includes = resolve_tex_references(&root.join("main.tex"), root);

        assert_eq!(includes.len(), 3);
        assert_eq!(includes[0].kind, TexIncludeKind::Input);
        assert_eq!(includes[1].kind, TexIncludeKind::Include);
        assert_eq!(includes[2].kind, TexIncludeKind::Bibliography);
        assert!(includes.iter().all(|inc| inc.resolved_path.is_some()));
    }
}
