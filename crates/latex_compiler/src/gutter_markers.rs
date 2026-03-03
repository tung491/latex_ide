use crate::compiler::{CompilerEvent, DiagnosticSeverity, LatexCompiler, LatexDiagnostic};
use editor::Editor;
use gpui::{Entity, WeakEntity};
use std::path::Path;
use ui::prelude::*;
use workspace::Workspace;

struct LatexErrorHighlight;
struct LatexWarningHighlight;

pub struct LatexGutterMarkers {
    compiler: WeakEntity<LatexCompiler>,
    workspace: WeakEntity<Workspace>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl LatexGutterMarkers {
    pub fn new(
        compiler: Entity<LatexCompiler>,
        workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&compiler, |this, _, event: &CompilerEvent, cx| {
            if matches!(event, CompilerEvent::DiagnosticsUpdated) {
                this.update_gutter_markers(cx);
            }
        });

        Self {
            compiler: compiler.downgrade(),
            workspace,
            _subscriptions: vec![subscription],
        }
    }

    fn update_gutter_markers(&mut self, cx: &mut Context<Self>) {
        let Some(compiler) = self.compiler.upgrade() else {
            return;
        };
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };

        let diagnostics = compiler.read(cx).diagnostics().to_vec();

        let editors: Vec<Entity<Editor>> = workspace
            .read(cx)
            .items_of_type::<Editor>(cx)
            .collect();

        for editor_entity in editors {
            editor_entity.update(cx, |editor, cx| {
                editor.clear_row_highlights::<LatexErrorHighlight>();
                editor.clear_row_highlights::<LatexWarningHighlight>();

                let file_path = editor_file_path(editor, cx);
                let Some(file_path) = file_path else {
                    return;
                };

                let is_tex = file_path
                    .extension()
                    .is_some_and(|ext| ext == "tex" || ext == "bib" || ext == "cls" || ext == "sty");

                if !is_tex {
                    return;
                }

                let file_name = file_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("");

                let matching_diagnostics: Vec<&LatexDiagnostic> = diagnostics
                    .iter()
                    .filter(|diagnostic| {
                        diagnostic.line > 0 && diagnostic_matches_file(diagnostic, file_name, &file_path)
                    })
                    .collect();

                let snapshot = editor.buffer().read(cx).snapshot(cx);

                for diagnostic in matching_diagnostics {
                    let row = (diagnostic.line as u32).saturating_sub(1);
                    let start_anchor = snapshot.anchor_before(text::Point::new(row, 0));
                    let end_anchor = snapshot.anchor_before(text::Point::new(row + 1, 0));

                    match diagnostic.severity {
                        DiagnosticSeverity::Error => {
                            editor.highlight_rows::<LatexErrorHighlight>(
                                start_anchor..end_anchor,
                                gpui::hsla(0.0, 0.7, 0.5, 0.15),
                                editor::RowHighlightOptions {
                                    autoscroll: false,
                                    include_gutter: true,
                                },
                                cx,
                            );
                        }
                        DiagnosticSeverity::Warning | DiagnosticSeverity::BadBox => {
                            editor.highlight_rows::<LatexWarningHighlight>(
                                start_anchor..end_anchor,
                                gpui::hsla(0.12, 0.7, 0.5, 0.15),
                                editor::RowHighlightOptions {
                                    autoscroll: false,
                                    include_gutter: true,
                                },
                                cx,
                            );
                        }
                    }
                }

                cx.notify();
            });
        }
    }
}

fn editor_file_path(editor: &Editor, cx: &App) -> Option<std::path::PathBuf> {
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let file = buffer.read(cx).file()?;
    Some(file.full_path(cx))
}

fn diagnostic_matches_file(diagnostic: &LatexDiagnostic, file_name: &str, file_path: &Path) -> bool {
    if diagnostic.file.is_empty() {
        return true;
    }

    let diagnostic_path = Path::new(&diagnostic.file);

    if file_path.ends_with(diagnostic_path) {
        return true;
    }

    if let Some(diagnostic_file_name) = diagnostic_path.file_name().and_then(|n| n.to_str()) {
        if diagnostic_file_name == file_name {
            return true;
        }
    }

    false
}
