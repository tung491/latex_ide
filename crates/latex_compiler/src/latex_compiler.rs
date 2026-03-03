mod compile_log_panel;
pub mod compiler;
mod diagnostics_panel;
mod gutter_markers;
mod status_indicator;

use compile_log_panel::CompileLogPanel;
use compiler::{CompilerEvent, LatexCompiler};
use diagnostics_panel::DiagnosticsPanel;
use gpui::{App, AppContext as _, Context};
use gutter_markers::LatexGutterMarkers;
use pdf_viewer::pdf_viewer_view::PdfViewerView;
use status_indicator::LatexStatusIndicator;
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(
        |workspace: &mut Workspace, window, cx| {
            let Some(window) = window else {
                return;
            };

            let project = workspace.project().clone();
            let compiler = cx.new(|cx| LatexCompiler::new(project, cx));

            let workspace_weak = workspace.weak_handle();
            let gutter_markers = cx.new(|cx| {
                LatexGutterMarkers::new(compiler.clone(), workspace_weak, cx)
            });

            let status_indicator = cx.new(|cx| {
                let mut indicator = LatexStatusIndicator::new();
                indicator.set_compiler(compiler.clone(), cx);
                indicator.set_gutter_markers(gutter_markers);
                indicator
            });

            workspace.status_bar().update(cx, |status_bar, cx| {
                status_bar.add_left_item(status_indicator, window, cx);
            });

            let compile_log_panel = cx.new(|cx| CompileLogPanel::new(compiler.clone(), cx));
            workspace.add_panel(compile_log_panel, window, cx);

            let diagnostics_panel = cx.new(|cx| DiagnosticsPanel::new(compiler.clone(), cx));
            workspace.add_panel(diagnostics_panel, window, cx);

            cx.subscribe_in(
                &compiler,
                window,
                |workspace, _compiler, event: &CompilerEvent, window, cx| {
                    let CompilerEvent::CompilationSucceeded { pdf_path } = event else {
                        return;
                    };

                    let already_open = workspace
                        .items_of_type::<PdfViewerView>(cx)
                        .any(|viewer| viewer.read(cx).pdf_path() == *pdf_path);

                    if already_open {
                        return;
                    }

                    PdfViewerView::open_pdf_to_the_side(
                        workspace,
                        pdf_path.clone(),
                        window,
                        cx,
                    );
                },
            )
            .detach();

            workspace
                .register_action({
                    let compiler = compiler.clone();
                    move |_workspace, _action: &zed_actions::preview::latex::CompileLatex, _window, cx| {
                        compiler.update(cx, |compiler: &mut LatexCompiler, cx: &mut Context<LatexCompiler>| {
                            compiler.compile_now(cx);
                        });
                    }
                });

            workspace
                .register_action({
                    let compiler = compiler.clone();
                    move |_workspace, _action: &zed_actions::preview::latex::StopCompilation, _window, cx| {
                        compiler.update(cx, |compiler: &mut LatexCompiler, cx: &mut Context<LatexCompiler>| {
                            compiler.stop_compilation(cx);
                        });
                    }
                });

            workspace.register_action(
                |workspace, _action: &zed_actions::preview::latex::ShowCompileLog, window, cx| {
                    workspace.toggle_panel_focus::<CompileLogPanel>(window, cx);
                },
            );

            workspace.register_action(
                |workspace, _action: &zed_actions::preview::latex::ShowDiagnostics, window, cx| {
                    workspace.toggle_panel_focus::<DiagnosticsPanel>(window, cx);
                },
            );

            workspace
                .register_action({
                    let compiler = compiler.clone();
                    move |_workspace, _action: &zed_actions::preview::latex::ToggleAutoCompile, _window, cx| {
                        compiler.update(cx, |compiler: &mut LatexCompiler, cx: &mut Context<LatexCompiler>| {
                            compiler.toggle_auto_compile(cx);
                        });
                    }
                });

            workspace
                .register_action({
                    let compiler = compiler.clone();
                    move |_workspace, _action: &zed_actions::preview::latex::ToggleAutoFix, _window, cx| {
                        compiler.update(cx, |compiler: &mut LatexCompiler, cx: &mut Context<LatexCompiler>| {
                            compiler.toggle_auto_fix(cx);
                        });
                    }
                });
        },
    )
    .detach();
}
