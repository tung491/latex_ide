mod compile_log_panel;
mod compiler;
mod status_indicator;

use compile_log_panel::CompileLogPanel;
use compiler::LatexCompiler;
use gpui::App;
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

            let status_indicator = cx.new(|cx| {
                let mut indicator = LatexStatusIndicator::new();
                indicator.set_compiler(compiler.clone(), cx);
                indicator
            });

            workspace.status_bar().update(cx, |status_bar, cx| {
                status_bar.add_left_item(status_indicator, window, cx);
            });

            let compile_log_panel = cx.new(|cx| CompileLogPanel::new(compiler.clone(), cx));
            workspace.add_panel(compile_log_panel, window, cx);

            workspace
                .register_action({
                    let compiler = compiler.clone();
                    move |_workspace, _action: &zed_actions::preview::latex::CompileLatex, _window, cx| {
                        compiler.update(cx, |compiler, cx| {
                            compiler.compile_now(cx);
                        });
                    }
                });

            workspace
                .register_action({
                    let compiler = compiler.clone();
                    move |_workspace, _action: &zed_actions::preview::latex::StopCompilation, _window, cx| {
                        compiler.update(cx, |compiler, cx| {
                            compiler.stop_compilation(cx);
                        });
                    }
                });

            workspace.register_action(
                |workspace, _action: &zed_actions::preview::latex::ShowCompileLog, window, cx| {
                    workspace.toggle_panel_focus::<CompileLogPanel>(window, cx);
                },
            );

            workspace
                .register_action({
                    let compiler = compiler.clone();
                    move |_workspace, _action: &zed_actions::preview::latex::ToggleAutoCompile, _window, cx| {
                        compiler.update(cx, |compiler, cx| {
                            compiler.toggle_auto_compile(cx);
                        });
                    }
                });
        },
    )
    .detach();
}
