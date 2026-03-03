mod completion_provider;
mod label_index;
mod package_detector;
mod snippet_database;

use completion_provider::LatexCompletionProvider;
use gpui::{App, AppContext as _, Context, Entity};
use label_index::LabelIndex;
use package_detector::PackageDetector;
use std::rc::Rc;
use workspace::Workspace;

struct LatexCompletionState {
    label_index: Entity<LabelIndex>,
    package_detector: Entity<PackageDetector>,
}

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _window, cx| {
        let project = workspace.project().clone();

        let label_index = cx.new(|cx| LabelIndex::new(project.clone(), cx));
        let package_detector = cx.new(|cx| PackageDetector::new(project.clone(), cx));

        let state = Rc::new(LatexCompletionState {
            label_index,
            package_detector,
        });

        cx.observe_new({
            let project = project.clone();
            let state = state.clone();
            move |editor: &mut editor::Editor, _window, cx: &mut Context<editor::Editor>| {
                if !is_tex_editor(editor, cx) {
                    return;
                }

                let provider = LatexCompletionProvider::new(
                    project.clone(),
                    state.label_index.clone(),
                    state.package_detector.clone(),
                );
                editor.set_completion_provider(Some(Rc::new(provider)));
            }
        })
        .detach();
    })
    .detach();
}

fn is_tex_editor(editor: &editor::Editor, cx: &App) -> bool {
    let buffer = editor.buffer().read(cx);
    let Some(buffer) = buffer.as_singleton() else {
        return false;
    };
    let buffer_read = buffer.read(cx);
    buffer_read
        .file()
        .is_some_and(|file| file.path().extension() == Some("tex"))
}
