mod bib_index;
mod bib_parser;
mod citation_picker;
mod reference_manager;

use bib_index::BibIndex;
use citation_picker::{CitationPicker, CitationPickerDelegate};
use editor::Editor;
use gpui::{App, AppContext as _};
use reference_manager::ReferenceManagerPanel;
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(
        |workspace: &mut Workspace, window, cx| {
            let Some(window) = window else {
                return;
            };

            let project = workspace.project().clone();
            let bib_index = cx.new(|cx| BibIndex::new(project, cx));

            let reference_panel =
                cx.new(|cx| ReferenceManagerPanel::new(bib_index.clone(), cx));
            workspace.add_panel(reference_panel, window, cx);

            workspace.register_action({
                let bib_index = bib_index.clone();
                move |workspace, _action: &zed_actions::preview::latex::InsertCitation, window, cx| {
                    let Some(editor) = workspace
                        .active_item_as::<Editor>(cx)
                    else {
                        return;
                    };

                    let bib_index = bib_index.clone();
                    let weak_workspace = cx.entity().downgrade();
                    let weak_editor = editor.downgrade();

                    workspace.toggle_modal(window, cx, move |window, cx| {
                        let delegate = CitationPickerDelegate::new(
                            cx.entity().downgrade(),
                            weak_workspace,
                            bib_index,
                            weak_editor,
                            cx,
                        );
                        CitationPicker::new(delegate, window, cx)
                    });
                }
            });
        },
    )
    .detach();
}
