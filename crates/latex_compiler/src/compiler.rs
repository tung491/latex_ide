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

static LATEX_ERROR_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^! (.+)$").expect("latex error regex is valid")
});

static LATEX_LINE_NUMBER_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^l\.(\d+)\s*(.*)$").expect("latex line number regex is valid")
});

static LATEX_WARNING_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:LaTeX|Package (\w+)) Warning:\s*(.+?)(?:\s+on input line (\d+))?\.?\s*$")
        .expect("latex warning regex is valid")
});

static LATEX_BADBOX_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^((?:Over|Under)full \\[hv]box .+?) at lines? (\d+)(?:--(\d+))?")
        .expect("latex badbox regex is valid")
});

static LATEX_FILE_OPEN_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\(([^\s()]+\.(?:tex|sty|cls|bbl|aux|bib))")
        .expect("latex file open regex is valid")
});

static UNDEFINED_CONTROL_SEQUENCE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)Undefined control sequence.*\\(\w+)")
        .expect("undefined control sequence regex is valid")
});

static MISSING_BEGIN_DOCUMENT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Missing \\begin\{document\}")
        .expect("missing begin document regex is valid")
});

static MISSING_DOLLAR_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Missing \$ inserted")
        .expect("missing dollar regex is valid")
});

static MISSING_BRACE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Missing [{}] inserted")
        .expect("missing brace regex is valid")
});

static UNDEFINED_ENVIRONMENT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Environment (\w+) undefined")
        .expect("undefined environment regex is valid")
});

static FILE_NOT_FOUND_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"File `([^']+)' not found|I can't find file `([^']+)'")
        .expect("file not found regex is valid")
});

static MISSING_END_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\begin\{(\w+)\}.*ended by \\end\{(\w+)\}|Missing \\endgroup")
        .expect("missing end regex is valid")
});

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
pub enum DiagnosticSeverity {
    Error,
    Warning,
    BadBox,
}

#[derive(Debug, Clone)]
pub struct LatexFix {
    pub description: String,
    pub replacement: String,
    pub line: usize,
    pub file: String,
}

#[derive(Debug, Clone)]
pub struct LatexDiagnostic {
    pub file: String,
    pub line: usize,
    pub column: Option<usize>,
    pub message: String,
    pub severity: DiagnosticSeverity,
    pub raw_context: String,
    pub suggested_fixes: Vec<LatexFix>,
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
    DiagnosticsUpdated,
    CompilationSucceeded { pdf_path: PathBuf },
}

pub struct LatexCompiler {
    project: Entity<Project>,
    state: CompilationState,
    auto_compile_enabled: bool,
    auto_fix_enabled: bool,
    compile_log: String,
    diagnostics: Vec<LatexDiagnostic>,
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
            auto_fix_enabled: false,
            compile_log: String::new(),
            diagnostics: Vec::new(),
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

    pub fn diagnostics(&self) -> &[LatexDiagnostic] {
        &self.diagnostics
    }

    pub fn project(&self) -> &Entity<Project> {
        &self.project
    }

    pub fn remove_diagnostic(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.diagnostics.len() {
            self.diagnostics.remove(index);
            cx.emit(CompilerEvent::DiagnosticsUpdated);
            cx.notify();
        }
    }

    pub fn remove_diagnostics_at_indices(
        &mut self,
        indices: &mut Vec<usize>,
        cx: &mut Context<Self>,
    ) {
        indices.sort_unstable();
        indices.dedup();
        for &index in indices.iter().rev() {
            if index < self.diagnostics.len() {
                self.diagnostics.remove(index);
            }
        }
        cx.emit(CompilerEvent::DiagnosticsUpdated);
        cx.notify();
    }

    pub fn resolve_file_path(&self, file_reference: &str, cx: &App) -> Option<PathBuf> {
        for worktree in self.project.read(cx).worktrees(cx) {
            let worktree_read = worktree.read(cx);
            let abs_path = worktree_read.abs_path();

            let candidate = abs_path.join(file_reference);
            if candidate.exists() {
                return Some(candidate);
            }

            let stripped = file_reference.strip_prefix("./").unwrap_or(file_reference);
            let candidate = abs_path.join(stripped);
            if candidate.exists() {
                return Some(candidate);
            }
        }

        let as_path = PathBuf::from(file_reference);
        if as_path.is_absolute() && as_path.exists() {
            return Some(as_path);
        }

        None
    }

    pub fn auto_fix_enabled(&self) -> bool {
        self.auto_fix_enabled
    }

    pub fn toggle_auto_fix(&mut self, cx: &mut Context<Self>) {
        self.auto_fix_enabled = !self.auto_fix_enabled;
        cx.notify();
    }

    fn update_diagnostics(&mut self, cx: &mut Context<Self>) {
        self.diagnostics = parse_latex_log(&self.compile_log);
        cx.emit(CompilerEvent::DiagnosticsUpdated);
        cx.notify();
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

        let expected_pdf_path = main_tex_path.with_extension("pdf");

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

                        this.update_diagnostics(cx);

                        if exit_success {
                            this.set_state(CompilationState::Success, cx);
                            if expected_pdf_path.exists() {
                                cx.emit(CompilerEvent::CompilationSucceeded {
                                    pdf_path: expected_pdf_path.clone(),
                                });
                            }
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
                        this.update_diagnostics(cx);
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

pub fn parse_latex_log(log: &str) -> Vec<LatexDiagnostic> {
    let mut diagnostics = Vec::new();
    let mut file_stack: Vec<String> = Vec::new();
    let lines: Vec<&str> = log.lines().collect();
    let line_count = lines.len();

    let mut index = 0;
    while index < line_count {
        let line = lines[index];

        track_file_context(line, &mut file_stack);

        if let Some(captures) = LATEX_ERROR_REGEX.captures(line) {
            let message = captures.get(1).map_or("", |m| m.as_str()).to_string();
            let current_file = current_file_from_stack(&file_stack);
            let mut error_line = 0;
            let mut raw_context = line.to_string();

            let mut search_index = index + 1;
            while search_index < line_count && search_index < index + 10 {
                let next_line = lines[search_index];
                raw_context.push('\n');
                raw_context.push_str(next_line);

                if let Some(line_captures) = LATEX_LINE_NUMBER_REGEX.captures(next_line) {
                    error_line = line_captures
                        .get(1)
                        .and_then(|m| m.as_str().parse::<usize>().ok())
                        .unwrap_or(0);
                    break;
                }
                search_index += 1;
            }

            let mut diagnostic = LatexDiagnostic {
                file: current_file,
                line: error_line,
                column: None,
                message: message.clone(),
                severity: DiagnosticSeverity::Error,
                raw_context,
                suggested_fixes: Vec::new(),
            };

            diagnostic.suggested_fixes = suggest_fixes(&diagnostic);
            diagnostics.push(diagnostic);
        } else if let Some(captures) = LATEX_WARNING_REGEX.captures(line) {
            let package = captures.get(1).map(|m| m.as_str().to_string());
            let warning_text = captures.get(2).map_or("", |m| m.as_str()).to_string();
            let warning_line = captures
                .get(3)
                .and_then(|m| m.as_str().parse::<usize>().ok())
                .unwrap_or(0);
            let current_file = current_file_from_stack(&file_stack);

            let message = if let Some(pkg) = package {
                format!("Package {} warning: {}", pkg, warning_text)
            } else {
                warning_text
            };

            let mut diagnostic = LatexDiagnostic {
                file: current_file,
                line: warning_line,
                column: None,
                message,
                severity: DiagnosticSeverity::Warning,
                raw_context: line.to_string(),
                suggested_fixes: Vec::new(),
            };

            diagnostic.suggested_fixes = suggest_fixes(&diagnostic);
            diagnostics.push(diagnostic);
        } else if let Some(captures) = LATEX_BADBOX_REGEX.captures(line) {
            let message = captures.get(1).map_or("", |m| m.as_str()).to_string();
            let badbox_line = captures
                .get(2)
                .and_then(|m| m.as_str().parse::<usize>().ok())
                .unwrap_or(0);
            let current_file = current_file_from_stack(&file_stack);

            diagnostics.push(LatexDiagnostic {
                file: current_file,
                line: badbox_line,
                column: None,
                message,
                severity: DiagnosticSeverity::BadBox,
                raw_context: line.to_string(),
                suggested_fixes: Vec::new(),
            });
        }

        index += 1;
    }

    diagnostics
}

fn track_file_context(line: &str, file_stack: &mut Vec<String>) {
    for captures in LATEX_FILE_OPEN_REGEX.captures_iter(line) {
        if let Some(file_match) = captures.get(1) {
            file_stack.push(file_match.as_str().to_string());
        }
    }

    let close_count = line.chars().filter(|&c| c == ')').count();
    let open_count = line.chars().filter(|&c| c == '(').count();
    let net_close = close_count.saturating_sub(open_count);
    for _ in 0..net_close {
        file_stack.pop();
    }
}

fn current_file_from_stack(file_stack: &[String]) -> String {
    file_stack
        .iter()
        .rev()
        .find(|f| f.ends_with(".tex"))
        .cloned()
        .unwrap_or_default()
}

fn suggest_fixes(diagnostic: &LatexDiagnostic) -> Vec<LatexFix> {
    let mut fixes = Vec::new();
    let message = &diagnostic.message;
    let raw = &diagnostic.raw_context;

    if let Some(captures) = UNDEFINED_CONTROL_SEQUENCE_REGEX.captures(raw) {
        let command = captures.get(1).map_or("", |m| m.as_str());
        if let Some(package) = suggest_package_for_command(command) {
            fixes.push(LatexFix {
                description: format!("Add \\usepackage{{{}}}", package),
                replacement: format!("\\usepackage{{{}}}", package),
                line: 0,
                file: diagnostic.file.clone(),
            });
        }
    }

    if MISSING_DOLLAR_REGEX.is_match(message) {
        fixes.push(LatexFix {
            description: "Wrap expression in math mode ($...$)".to_string(),
            replacement: "$".to_string(),
            line: diagnostic.line,
            file: diagnostic.file.clone(),
        });
    }

    if MISSING_BRACE_REGEX.is_match(message) {
        fixes.push(LatexFix {
            description: "Add missing brace".to_string(),
            replacement: "}".to_string(),
            line: diagnostic.line,
            file: diagnostic.file.clone(),
        });
    }

    if MISSING_BEGIN_DOCUMENT_REGEX.is_match(message) {
        fixes.push(LatexFix {
            description: "Add \\begin{document} before content".to_string(),
            replacement: "\\begin{document}".to_string(),
            line: diagnostic.line,
            file: diagnostic.file.clone(),
        });
    }

    if let Some(captures) = MISSING_END_REGEX.captures(raw) {
        if let Some(env_name) = captures.get(1) {
            fixes.push(LatexFix {
                description: format!("Add \\end{{{}}}", env_name.as_str()),
                replacement: format!("\\end{{{}}}", env_name.as_str()),
                line: diagnostic.line,
                file: diagnostic.file.clone(),
            });
        }
    }

    if let Some(captures) = UNDEFINED_ENVIRONMENT_REGEX.captures(message) {
        if let Some(env_name) = captures.get(1) {
            if let Some(package) = suggest_package_for_environment(env_name.as_str()) {
                fixes.push(LatexFix {
                    description: format!("Add \\usepackage{{{}}}", package),
                    replacement: format!("\\usepackage{{{}}}", package),
                    line: 0,
                    file: diagnostic.file.clone(),
                });
            }
        }
    }

    if FILE_NOT_FOUND_REGEX.is_match(raw) {
        fixes.push(LatexFix {
            description: "Check that the file path is correct and the file exists".to_string(),
            replacement: String::new(),
            line: diagnostic.line,
            file: diagnostic.file.clone(),
        });
    }

    fixes
}

fn suggest_package_for_command(command: &str) -> Option<&'static str> {
    match command {
        "textbf" | "textit" | "emph" => None,
        "includegraphics" | "graphicspath" => Some("graphicx"),
        "url" | "href" => Some("hyperref"),
        "multicolumn" | "multirow" => Some("multirow"),
        "toprule" | "midrule" | "bottomrule" | "cmidrule" => Some("booktabs"),
        "lstlisting" | "lstinline" | "lstset" => Some("listings"),
        "SI" | "si" | "num" | "ang" => Some("siunitx"),
        "textcolor" | "colorbox" | "definecolor" => Some("xcolor"),
        "tikz" | "tikzpicture" | "draw" | "node" | "path" => Some("tikz"),
        "subcaption" | "subfigure" => Some("subcaption"),
        "amsmath" | "align" | "equation" => Some("amsmath"),
        "amssymb" | "mathbb" | "mathfrak" => Some("amssymb"),
        "cancel" | "bcancel" | "xcancel" => Some("cancel"),
        "verbatiminput" | "useverbatim" => Some("verbatim"),
        "geometry" => Some("geometry"),
        "setlength" => None,
        _ => None,
    }
}

fn suggest_package_for_environment(environment: &str) -> Option<&'static str> {
    match environment {
        "align" | "align*" | "gather" | "gather*" | "multline" | "multline*" => Some("amsmath"),
        "figure" | "table" => None,
        "lstlisting" => Some("listings"),
        "tikzpicture" => Some("tikz"),
        "multicols" => Some("multicol"),
        "subfigure" | "subtable" => Some("subcaption"),
        "algorithm" | "algorithmic" => Some("algorithm2e"),
        "forest" => Some("forest"),
        _ => None,
    }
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

    #[test]
    fn test_parse_latex_error_with_line_number() {
        let log = r#"(./main.tex
! Undefined control sequence.
l.15 \badcommand
                {something}
"#;
        let diagnostics = parse_latex_log(log);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity, DiagnosticSeverity::Error);
        assert_eq!(diagnostics[0].message, "Undefined control sequence.");
        assert_eq!(diagnostics[0].line, 15);
        assert_eq!(diagnostics[0].file, "./main.tex");
    }

    #[test]
    fn test_parse_latex_error_missing_dollar() {
        let log = r#"(./main.tex
! Missing $ inserted.
<inserted text>
                $
l.10 some math expression
"#;
        let diagnostics = parse_latex_log(log);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity, DiagnosticSeverity::Error);
        assert_eq!(diagnostics[0].line, 10);
        assert!(!diagnostics[0].suggested_fixes.is_empty());
        assert!(diagnostics[0].suggested_fixes[0]
            .description
            .contains("math mode"));
    }

    #[test]
    fn test_parse_latex_warning() {
        let log = "LaTeX Warning: Reference `fig:missing' on page 1 undefined on input line 42.";
        let diagnostics = parse_latex_log(log);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity, DiagnosticSeverity::Warning);
        assert_eq!(diagnostics[0].line, 42);
        assert!(diagnostics[0].message.contains("Reference"));
    }

    #[test]
    fn test_parse_package_warning() {
        let log = "Package hyperref Warning: Token not allowed in a PDF string on input line 55.";
        let diagnostics = parse_latex_log(log);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity, DiagnosticSeverity::Warning);
        assert!(diagnostics[0]
            .message
            .contains("Package hyperref warning"));
        assert_eq!(diagnostics[0].line, 55);
    }

    #[test]
    fn test_parse_badbox() {
        let log = "Overfull \\hbox (15.0pt too wide) in paragraph at lines 20--25";
        let diagnostics = parse_latex_log(log);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity, DiagnosticSeverity::BadBox);
        assert_eq!(diagnostics[0].line, 20);
        assert!(diagnostics[0].message.contains("Overfull"));
    }

    #[test]
    fn test_parse_underfull_hbox() {
        let log = "Underfull \\hbox (badness 10000) in paragraph at lines 30--35";
        let diagnostics = parse_latex_log(log);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity, DiagnosticSeverity::BadBox);
        assert_eq!(diagnostics[0].line, 30);
    }

    #[test]
    fn test_parse_multiple_errors() {
        let log = r#"(./main.tex
! Undefined control sequence.
l.5 \badcmd

! Missing $ inserted.
<inserted text>
                $
l.10 x_2
"#;
        let diagnostics = parse_latex_log(log);
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(diagnostics[0].line, 5);
        assert_eq!(diagnostics[1].line, 10);
    }

    #[test]
    fn test_parse_empty_log() {
        let diagnostics = parse_latex_log("");
        assert!(diagnostics.is_empty());
    }

    #[test]
    fn test_parse_success_log() {
        let log = r#"This is pdfTeX, Version 3.14159265
entering extended mode
(./main.tex
LaTeX2e <2023-11-01>
(./main.aux)
Output written on main.pdf (1 page, 1234 bytes).
Transcript written on main.log."#;
        let diagnostics = parse_latex_log(log);
        let errors: Vec<_> = diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Error)
            .collect();
        assert!(errors.is_empty());
    }

    #[test]
    fn test_suggest_fix_undefined_control_sequence_graphicx() {
        let diagnostic = LatexDiagnostic {
            file: "./main.tex".to_string(),
            line: 10,
            column: None,
            message: "Undefined control sequence.".to_string(),
            severity: DiagnosticSeverity::Error,
            raw_context: "! Undefined control sequence.\nl.10 \\includegraphics".to_string(),
            suggested_fixes: Vec::new(),
        };
        let fixes = suggest_fixes(&diagnostic);
        assert!(!fixes.is_empty());
        assert!(fixes[0].description.contains("graphicx"));
    }

    #[test]
    fn test_suggest_fix_missing_begin_document() {
        let diagnostic = LatexDiagnostic {
            file: "./main.tex".to_string(),
            line: 1,
            column: None,
            message: "Missing \\begin{document}".to_string(),
            severity: DiagnosticSeverity::Error,
            raw_context: "! Missing \\begin{document}".to_string(),
            suggested_fixes: Vec::new(),
        };
        let fixes = suggest_fixes(&diagnostic);
        assert!(!fixes.is_empty());
        assert!(fixes[0].description.contains("\\begin{document}"));
    }

    #[test]
    fn test_suggest_fix_no_fix_for_generic_error() {
        let diagnostic = LatexDiagnostic {
            file: "./main.tex".to_string(),
            line: 5,
            column: None,
            message: "Something went wrong".to_string(),
            severity: DiagnosticSeverity::Error,
            raw_context: "! Something went wrong".to_string(),
            suggested_fixes: Vec::new(),
        };
        let fixes = suggest_fixes(&diagnostic);
        assert!(fixes.is_empty());
    }

    #[test]
    fn test_file_context_tracking() {
        let log = r#"(./main.tex
(./chapter1.tex
! Undefined control sequence.
l.5 \badcmd
)
! Another error.
l.20 \oops
"#;
        let diagnostics = parse_latex_log(log);
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(diagnostics[0].file, "./chapter1.tex");
        assert_eq!(diagnostics[1].file, "./main.tex");
    }

    #[test]
    fn test_suggest_package_for_known_commands() {
        assert_eq!(suggest_package_for_command("includegraphics"), Some("graphicx"));
        assert_eq!(suggest_package_for_command("href"), Some("hyperref"));
        assert_eq!(suggest_package_for_command("toprule"), Some("booktabs"));
        assert_eq!(suggest_package_for_command("textcolor"), Some("xcolor"));
        assert_eq!(suggest_package_for_command("textbf"), None);
        assert_eq!(suggest_package_for_command("unknowncmd"), None);
    }

    #[test]
    fn test_suggest_package_for_known_environments() {
        assert_eq!(suggest_package_for_environment("align"), Some("amsmath"));
        assert_eq!(suggest_package_for_environment("tikzpicture"), Some("tikz"));
        assert_eq!(suggest_package_for_environment("figure"), None);
        assert_eq!(suggest_package_for_environment("unknownenv"), None);
    }

    #[test]
    fn test_parse_file_not_found_error() {
        let log = r#"(./main.tex
! LaTeX Error: File `missing.sty' not found.
l.3 \usepackage{missing}
"#;
        let diagnostics = parse_latex_log(log);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity, DiagnosticSeverity::Error);
        assert!(diagnostics[0]
            .suggested_fixes
            .iter()
            .any(|f| f.description.contains("file path")));
    }
}
