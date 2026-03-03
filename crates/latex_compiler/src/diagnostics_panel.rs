use crate::compiler::{
    CompilerEvent, DiagnosticSeverity, LatexCompiler, LatexDiagnostic, LatexFix,
};
use gpui::{App, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, WeakEntity};
use std::collections::HashMap;
use std::path::PathBuf;
use ui::prelude::*;
use workspace::dock::{DockPosition, Panel, PanelEvent};

pub struct DiagnosticsPanel {
    compiler: WeakEntity<LatexCompiler>,
    focus_handle: FocusHandle,
    width: Option<Pixels>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl DiagnosticsPanel {
    pub fn new(
        compiler: Entity<LatexCompiler>,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();

        let subscription = cx.subscribe(&compiler, |_this, _, event: &CompilerEvent, cx| {
            match event {
                CompilerEvent::DiagnosticsUpdated
                | CompilerEvent::StateChanged(_)
                | CompilerEvent::CompilationSucceeded { .. } => {
                    cx.notify();
                }
            }
        });

        Self {
            compiler: compiler.downgrade(),
            focus_handle,
            width: None,
            _subscriptions: vec![subscription],
        }
    }

    fn apply_fix(&mut self, diagnostic_index: usize, cx: &mut Context<Self>) {
        let Some(compiler) = self.compiler.upgrade() else {
            return;
        };

        let diagnostics = compiler.read(cx).diagnostics().to_vec();
        let Some(diagnostic) = diagnostics.get(diagnostic_index) else {
            return;
        };

        let Some(fix) = diagnostic.suggested_fixes.first().cloned() else {
            return;
        };

        if fix.replacement.is_empty() {
            log::info!(
                "Fix for {}:{} is advisory only (no replacement text): {}",
                fix.file,
                fix.line,
                fix.description
            );
            return;
        }

        let file_path = compiler.read(cx).resolve_file_path(&fix.file, cx);
        let Some(file_path) = file_path else {
            log::error!("Could not resolve file path for fix: {}", fix.file);
            return;
        };

        log::info!(
            "Applying fix for diagnostic at {}:{} -- {}",
            fix.file,
            fix.line,
            fix.description
        );

        if let Err(error) = apply_fix_to_file(&file_path, &fix) {
            log::error!("Failed to apply fix to {:?}: {}", file_path, error);
            return;
        }

        compiler.update(cx, |compiler, cx| {
            compiler.remove_diagnostic(diagnostic_index, cx);
            compiler.compile_now(cx);
        });

        cx.notify();
    }

    fn apply_all_fixes(&mut self, cx: &mut Context<Self>) {
        let Some(compiler) = self.compiler.upgrade() else {
            return;
        };

        let diagnostics = compiler.read(cx).diagnostics().to_vec();

        let mut fixes_by_file: HashMap<PathBuf, Vec<LatexFix>> = HashMap::new();
        let mut applied_indices: Vec<usize> = Vec::new();

        for (index, diagnostic) in diagnostics.iter().enumerate() {
            let Some(fix) = diagnostic.suggested_fixes.first().cloned() else {
                continue;
            };

            if fix.replacement.is_empty() {
                continue;
            }

            let Some(file_path) = compiler.read(cx).resolve_file_path(&fix.file, cx) else {
                log::warn!("Could not resolve file path for fix: {}", fix.file);
                continue;
            };

            fixes_by_file
                .entry(file_path)
                .or_default()
                .push(fix);
            applied_indices.push(index);
        }

        if applied_indices.is_empty() {
            log::info!("No applicable fixes to apply");
            return;
        }

        log::info!(
            "Applying {} fixes across {} files",
            applied_indices.len(),
            fixes_by_file.len()
        );

        let mut had_errors = false;
        for (file_path, fixes) in &fixes_by_file {
            if let Err(error) = apply_fixes_to_file(file_path, fixes) {
                log::error!("Failed to apply fixes to {:?}: {}", file_path, error);
                had_errors = true;
            }
        }

        if !had_errors {
            compiler.update(cx, |compiler, cx| {
                compiler.remove_diagnostics_at_indices(&mut applied_indices, cx);
                compiler.compile_now(cx);
            });
        }

        cx.notify();
    }
}

fn apply_fix_to_file(
    file_path: &PathBuf,
    fix: &LatexFix,
) -> anyhow::Result<()> {
    if fix.replacement.is_empty() {
        return Ok(());
    }

    let contents = std::fs::read_to_string(file_path)?;
    let mut lines: Vec<String> = contents.lines().map(String::from).collect();

    if fix.line == 0 {
        insert_preamble_line(&mut lines, &fix.replacement);
    } else {
        let target_index = fix.line.saturating_sub(1);
        if target_index < lines.len() {
            lines.insert(target_index + 1, fix.replacement.clone());
        } else {
            lines.push(fix.replacement.clone());
        }
    }

    let new_contents = lines.join("\n");
    let trailing_newline = contents.ends_with('\n');
    if trailing_newline {
        std::fs::write(file_path, format!("{}\n", new_contents))?;
    } else {
        std::fs::write(file_path, new_contents)?;
    }

    Ok(())
}

fn apply_fixes_to_file(
    file_path: &PathBuf,
    fixes: &[LatexFix],
) -> anyhow::Result<()> {
    let contents = std::fs::read_to_string(file_path)?;
    let mut lines: Vec<String> = contents.lines().map(String::from).collect();

    let mut preamble_fixes: Vec<&LatexFix> = Vec::new();
    let mut line_fixes: Vec<&LatexFix> = Vec::new();

    for fix in fixes {
        if fix.replacement.is_empty() {
            continue;
        }
        if fix.line == 0 {
            preamble_fixes.push(fix);
        } else {
            line_fixes.push(fix);
        }
    }

    // Sort line fixes in reverse order so that earlier insertions
    // don't shift the line numbers of later fixes.
    line_fixes.sort_by(|a, b| b.line.cmp(&a.line));

    for fix in &line_fixes {
        let target_index = fix.line.saturating_sub(1);
        if target_index < lines.len() {
            lines.insert(target_index + 1, fix.replacement.clone());
        } else {
            lines.push(fix.replacement.clone());
        }
    }

    for fix in &preamble_fixes {
        insert_preamble_line(&mut lines, &fix.replacement);
    }

    let new_contents = lines.join("\n");
    let trailing_newline = contents.ends_with('\n');
    if trailing_newline {
        std::fs::write(file_path, format!("{}\n", new_contents))?;
    } else {
        std::fs::write(file_path, new_contents)?;
    }

    Ok(())
}

fn insert_preamble_line(lines: &mut Vec<String>, text: &str) {
    // Find the \documentclass line and insert after it.
    // If not found, insert at the beginning.
    let insert_position = lines
        .iter()
        .position(|line| line.trim_start().starts_with("\\documentclass"))
        .map(|position| position + 1)
        .unwrap_or(0);
    lines.insert(insert_position, text.to_string());
}

fn diagnostic_icon_and_color(severity: DiagnosticSeverity) -> (IconName, Color) {
    match severity {
        DiagnosticSeverity::Error => (IconName::XCircle, Color::Error),
        DiagnosticSeverity::Warning => (IconName::Warning, Color::Warning),
        DiagnosticSeverity::BadBox => (IconName::Warning, Color::Muted),
    }
}

fn severity_label(severity: DiagnosticSeverity) -> &'static str {
    match severity {
        DiagnosticSeverity::Error => "Error",
        DiagnosticSeverity::Warning => "Warning",
        DiagnosticSeverity::BadBox => "Bad Box",
    }
}

fn diagnostic_location(diagnostic: &LatexDiagnostic) -> String {
    let file_display = if diagnostic.file.is_empty() {
        "unknown".to_string()
    } else {
        diagnostic.file.clone()
    };

    if diagnostic.line > 0 {
        format!("{}:{}", file_display, diagnostic.line)
    } else {
        file_display
    }
}

impl Render for DiagnosticsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let diagnostics = self
            .compiler
            .upgrade()
            .map(|compiler| compiler.read(cx).diagnostics().to_vec())
            .unwrap_or_default();

        let error_count = diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Error)
            .count();
        let warning_count = diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Warning)
            .count();
        let badbox_count = diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::BadBox)
            .count();

        let has_fixable = diagnostics
            .iter()
            .any(|d| !d.suggested_fixes.is_empty());

        let summary = format!(
            "{} errors, {} warnings, {} bad boxes",
            error_count, warning_count, badbox_count
        );

        let is_empty = diagnostics.is_empty();

        let mut diagnostic_elements: Vec<gpui::Stateful<Div>> = Vec::new();
        for (index, diagnostic) in diagnostics.iter().enumerate() {
            let (icon_name, icon_color) = diagnostic_icon_and_color(diagnostic.severity);
            let label = severity_label(diagnostic.severity);
            let location = diagnostic_location(diagnostic);
            let has_fixes = !diagnostic.suggested_fixes.is_empty();
            let fix_description = diagnostic
                .suggested_fixes
                .first()
                .map(|f| f.description.clone());

            let mut row = v_flex()
                .id(ElementId::Name(format!("diagnostic-{}", index).into()))
                .p_2()
                .gap_1()
                .border_b_1()
                .border_color(cx.theme().colors().border)
                .child(
                    h_flex()
                        .gap_2()
                        .child(Icon::new(icon_name).size(IconSize::Small).color(icon_color))
                        .child(
                            Label::new(label)
                                .size(LabelSize::Small)
                                .color(icon_color),
                        )
                        .child(
                            Label::new(location)
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        ),
                )
                .child(
                    div()
                        .pl_6()
                        .child(
                            Label::new(diagnostic.message.clone())
                                .size(LabelSize::Small)
                                .color(Color::Default),
                        ),
                );

            if has_fixes {
                let mut fix_row = h_flex().pl_6().gap_2();

                if let Some(description) = fix_description {
                    fix_row = fix_row.child(
                        Label::new(description)
                            .size(LabelSize::XSmall)
                            .color(Color::Muted)
                            .italic(),
                    );
                }

                fix_row = fix_row.child(
                    Button::new(
                        ElementId::Name(format!("apply-fix-{}", index).into()),
                        "Apply Fix",
                    )
                    .style(ButtonStyle::Filled)
                    .size(ButtonSize::Compact)
                    .on_click(cx.listener(
                        move |this, _event, _window, cx| {
                            this.apply_fix(index, cx);
                        },
                    )),
                );

                row = row.child(fix_row);
            }

            diagnostic_elements.push(row);
        }

        let panel_background = cx.theme().colors().panel_background;
        let border_color = cx.theme().colors().border;

        let mut header = h_flex()
            .px_2()
            .py_1()
            .gap_2()
            .border_b_1()
            .border_color(border_color)
            .justify_between()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Icon::new(IconName::ToolDiagnostics)
                            .size(IconSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new("LaTeX Diagnostics")
                            .size(LabelSize::Small)
                            .weight(FontWeight::BOLD),
                    )
                    .child(
                        Label::new(summary)
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    ),
            );

        if has_fixable {
            header = header.child(
                Button::new("auto-fix-all", "Fix All")
                    .style(ButtonStyle::Filled)
                    .size(ButtonSize::Compact)
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.apply_all_fixes(cx);
                    })),
            );
        }

        let mut list = div()
            .id("diagnostics-list")
            .overflow_y_scroll()
            .flex_grow()
            .children(diagnostic_elements);

        if is_empty {
            list = list.child(
                div()
                    .p_4()
                    .child(
                        Label::new("No diagnostics. Compile your LaTeX project to see errors and warnings.")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
            );
        }

        v_flex()
            .id("diagnostics-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(panel_background)
            .child(header)
            .child(list)
    }
}

impl Focusable for DiagnosticsPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for DiagnosticsPanel {}

impl Panel for DiagnosticsPanel {
    fn persistent_name() -> &'static str {
        "DiagnosticsPanel"
    }

    fn panel_key() -> &'static str {
        "latex_diagnostics"
    }

    fn position(&self, _window: &Window, _cx: &App) -> DockPosition {
        DockPosition::Bottom
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Bottom | DockPosition::Right)
    }

    fn set_position(
        &mut self,
        _position: DockPosition,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    fn size(&self, _window: &Window, _cx: &App) -> Pixels {
        self.width.unwrap_or(px(300.0))
    }

    fn set_size(
        &mut self,
        size: Option<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.width = size;
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::ToolDiagnostics)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("LaTeX Diagnostics")
    }

    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        Box::new(zed_actions::preview::latex::ShowDiagnostics)
    }

    fn activation_priority(&self) -> u32 {
        4
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn make_fix(line: usize, replacement: &str, file: &str) -> LatexFix {
        LatexFix {
            description: format!("Test fix at line {}", line),
            replacement: replacement.to_string(),
            line,
            file: file.to_string(),
        }
    }

    #[test]
    fn test_apply_fix_inserts_after_target_line() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let file_path = temp_dir.path().join("main.tex");
        fs::write(
            &file_path,
            "\\documentclass{article}\n\\begin{document}\nHello world\n\\end{document}\n",
        )
        .expect("failed to write file");

        let fix = make_fix(2, "\\usepackage{graphicx}", "main.tex");
        apply_fix_to_file(&file_path, &fix).expect("apply_fix_to_file failed");

        let result = fs::read_to_string(&file_path).expect("failed to read file");
        let lines: Vec<&str> = result.lines().collect();
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0], "\\documentclass{article}");
        assert_eq!(lines[1], "\\begin{document}");
        assert_eq!(lines[2], "\\usepackage{graphicx}");
        assert_eq!(lines[3], "Hello world");
        assert_eq!(lines[4], "\\end{document}");
    }

    #[test]
    fn test_apply_fix_preamble_insertion() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let file_path = temp_dir.path().join("main.tex");
        fs::write(
            &file_path,
            "\\documentclass{article}\n\\begin{document}\nContent\n\\end{document}\n",
        )
        .expect("failed to write file");

        let fix = make_fix(0, "\\usepackage{amsmath}", "main.tex");
        apply_fix_to_file(&file_path, &fix).expect("apply_fix_to_file failed");

        let result = fs::read_to_string(&file_path).expect("failed to read file");
        let lines: Vec<&str> = result.lines().collect();
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0], "\\documentclass{article}");
        assert_eq!(lines[1], "\\usepackage{amsmath}");
        assert_eq!(lines[2], "\\begin{document}");
    }

    #[test]
    fn test_apply_fix_preserves_trailing_newline() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let file_path = temp_dir.path().join("main.tex");
        let original = "\\documentclass{article}\n\\begin{document}\n\\end{document}\n";
        fs::write(&file_path, original).expect("failed to write file");

        let fix = make_fix(0, "\\usepackage{hyperref}", "main.tex");
        apply_fix_to_file(&file_path, &fix).expect("apply_fix_to_file failed");

        let result = fs::read_to_string(&file_path).expect("failed to read file");
        assert!(result.ends_with('\n'));
    }

    #[test]
    fn test_apply_fix_no_trailing_newline() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let file_path = temp_dir.path().join("main.tex");
        let original = "\\documentclass{article}\n\\begin{document}\n\\end{document}";
        fs::write(&file_path, original).expect("failed to write file");

        let fix = make_fix(0, "\\usepackage{hyperref}", "main.tex");
        apply_fix_to_file(&file_path, &fix).expect("apply_fix_to_file failed");

        let result = fs::read_to_string(&file_path).expect("failed to read file");
        assert!(!result.ends_with('\n'));
    }

    #[test]
    fn test_apply_fix_at_end_of_file() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let file_path = temp_dir.path().join("main.tex");
        fs::write(&file_path, "line1\nline2\n").expect("failed to write file");

        let fix = make_fix(100, "appended line", "main.tex");
        apply_fix_to_file(&file_path, &fix).expect("apply_fix_to_file failed");

        let result = fs::read_to_string(&file_path).expect("failed to read file");
        let lines: Vec<&str> = result.lines().collect();
        assert_eq!(lines.last(), Some(&"appended line"));
    }

    #[test]
    fn test_apply_fix_empty_replacement_is_skipped() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let file_path = temp_dir.path().join("main.tex");
        let original = "\\documentclass{article}\n\\begin{document}\n\\end{document}\n";
        fs::write(&file_path, original).expect("failed to write file");

        let fix = make_fix(1, "", "main.tex");
        apply_fix_to_file(&file_path, &fix).expect("apply_fix_to_file failed");

        let result = fs::read_to_string(&file_path).expect("failed to read file");
        assert_eq!(result, original);
    }

    #[test]
    fn test_apply_fixes_to_file_multiple_line_fixes() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let file_path = temp_dir.path().join("main.tex");
        fs::write(
            &file_path,
            "\\documentclass{article}\n\\begin{document}\nline3\nline4\n\\end{document}\n",
        )
        .expect("failed to write file");

        let fixes = vec![
            make_fix(3, "inserted-after-3", "main.tex"),
            make_fix(4, "inserted-after-4", "main.tex"),
        ];
        apply_fixes_to_file(&file_path, &fixes).expect("apply_fixes_to_file failed");

        let result = fs::read_to_string(&file_path).expect("failed to read file");
        let lines: Vec<&str> = result.lines().collect();
        assert_eq!(lines.len(), 7);
        assert_eq!(lines[2], "line3");
        assert_eq!(lines[3], "inserted-after-3");
        assert_eq!(lines[4], "line4");
        assert_eq!(lines[5], "inserted-after-4");
        assert_eq!(lines[6], "\\end{document}");
    }

    #[test]
    fn test_apply_fixes_to_file_mixed_preamble_and_line() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let file_path = temp_dir.path().join("main.tex");
        fs::write(
            &file_path,
            "\\documentclass{article}\n\\begin{document}\nContent\n\\end{document}\n",
        )
        .expect("failed to write file");

        let fixes = vec![
            make_fix(0, "\\usepackage{graphicx}", "main.tex"),
            make_fix(3, "\\end{itemize}", "main.tex"),
        ];
        apply_fixes_to_file(&file_path, &fixes).expect("apply_fixes_to_file failed");

        let result = fs::read_to_string(&file_path).expect("failed to read file");
        let lines: Vec<&str> = result.lines().collect();
        assert!(lines.contains(&"\\usepackage{graphicx}"));
        assert!(lines.contains(&"\\end{itemize}"));
    }

    #[test]
    fn test_apply_fixes_reverse_order_avoids_offset_issues() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let file_path = temp_dir.path().join("main.tex");
        fs::write(
            &file_path,
            "line1\nline2\nline3\nline4\nline5\n",
        )
        .expect("failed to write file");

        let fixes = vec![
            make_fix(1, "after-1", "main.tex"),
            make_fix(3, "after-3", "main.tex"),
            make_fix(5, "after-5", "main.tex"),
        ];
        apply_fixes_to_file(&file_path, &fixes).expect("apply_fixes_to_file failed");

        let result = fs::read_to_string(&file_path).expect("failed to read file");
        let lines: Vec<&str> = result.lines().collect();
        assert_eq!(lines[0], "line1");
        assert_eq!(lines[1], "after-1");
        assert_eq!(lines[2], "line2");
        assert_eq!(lines[3], "line3");
        assert_eq!(lines[4], "after-3");
        assert_eq!(lines[5], "line4");
        assert_eq!(lines[6], "line5");
        assert_eq!(lines[7], "after-5");
    }

    #[test]
    fn test_insert_preamble_line_with_documentclass() {
        let mut lines = vec![
            "\\documentclass{article}".to_string(),
            "\\begin{document}".to_string(),
            "\\end{document}".to_string(),
        ];
        insert_preamble_line(&mut lines, "\\usepackage{amsmath}");
        assert_eq!(lines[1], "\\usepackage{amsmath}");
    }

    #[test]
    fn test_insert_preamble_line_without_documentclass() {
        let mut lines = vec![
            "\\begin{document}".to_string(),
            "\\end{document}".to_string(),
        ];
        insert_preamble_line(&mut lines, "\\usepackage{amsmath}");
        assert_eq!(lines[0], "\\usepackage{amsmath}");
    }

    #[test]
    fn test_apply_fix_to_nonexistent_file_returns_error() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let file_path = temp_dir.path().join("nonexistent.tex");
        let fix = make_fix(1, "some fix", "nonexistent.tex");
        assert!(apply_fix_to_file(&file_path, &fix).is_err());
    }
}
