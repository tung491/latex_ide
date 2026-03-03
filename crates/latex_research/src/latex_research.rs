mod research_panel;

use gpui::{App, AppContext as _};
use research_panel::ResearchAssistantPanel;
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(
        |workspace: &mut Workspace, window, cx| {
            let Some(window) = window else {
                return;
            };

            let project = workspace.project().clone();

            let research_panel =
                cx.new(|cx| ResearchAssistantPanel::new(project, workspace, cx));
            workspace.add_panel(research_panel, window, cx);

            workspace.register_action(
                |workspace,
                 _action: &zed_actions::preview::latex::AskResearchAssistant,
                 window,
                 cx| {
                    workspace.toggle_panel_focus::<ResearchAssistantPanel>(window, cx);
                },
            );
        },
    )
    .detach();
}
