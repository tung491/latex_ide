use gpui::{actions, App};
use workspace::Workspace;

pub mod pdf_viewer_view;

pub use zed_actions::preview::pdf::{OpenPdfViewer, OpenPdfViewerToTheSide};

actions!(
    pdf_viewer,
    [
        /// Zoom in the PDF viewer.
        ZoomIn,
        /// Zoom out the PDF viewer.
        ZoomOut,
        /// Reset zoom to fit width.
        FitToWidth,
        /// Fit the page to the view height.
        FitToPage,
        /// Go to a specific page.
        GoToPage,
        /// Go to the next page.
        NextPage,
        /// Go to the previous page.
        PreviousPage,
    ]
);

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        crate::pdf_viewer_view::PdfViewerView::register(workspace, window, cx);
    })
    .detach();
}
