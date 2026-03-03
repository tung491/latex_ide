use gpui::{actions, App};
use workspace::Workspace;

pub mod pdf_viewer_view;

pub use zed_actions::preview::pdf::{
    OpenPdfViewer, OpenPdfViewerToTheSide, SyncTexForwardSearch, SyncTexInverseSearch,
    TogglePdfViewer,
};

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
        /// Open text search in PDF viewer.
        SearchInPdf,
        /// Find next match in PDF search.
        FindNextInPdf,
        /// Find previous match in PDF search.
        FindPreviousInPdf,
        /// Toggle case sensitivity for PDF search.
        ToggleCaseSensitiveInPdf,
        /// Dismiss the PDF search bar.
        DismissSearch,
        /// Copy selected text from the PDF viewer.
        CopyFromPdf,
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
