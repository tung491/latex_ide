mod template_picker;
mod templates;

use gpui::App;
use template_picker::{TemplatePicker, TemplatePickerDelegate};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(
        |workspace: &mut Workspace, _window, _cx| {
            workspace.register_action(
                move |workspace, _action: &zed_actions::preview::latex::NewLatexProject, window, cx| {
                    let weak_workspace = cx.entity().downgrade();

                    workspace.toggle_modal(window, cx, move |window, cx| {
                        let delegate = TemplatePickerDelegate::new(
                            cx.entity().downgrade(),
                            weak_workspace,
                        );
                        TemplatePicker::new(delegate, window, cx)
                    });
                },
            );
        },
    )
    .detach();
}
