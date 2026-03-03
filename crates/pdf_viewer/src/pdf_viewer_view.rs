use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use gpui::{
    img, list, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ListAlignment, ListState, ParentElement, Render, RenderImage, SharedString, Styled, Task,
    Window,
};
use image::RgbaImage;
use ui::prelude::*;
use workspace::item::Item;
use workspace::Workspace;

use crate::{
    FitToPage, FitToWidth, GoToPage, NextPage, OpenPdfViewer, OpenPdfViewerToTheSide,
    PreviousPage, ZoomIn, ZoomOut,
};

const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 5.0;
const ZOOM_STEP: f32 = 1.15;
const DEFAULT_DPI: f32 = 144.0;

struct RenderedPage {
    image: Arc<RenderImage>,
}

pub struct PdfViewerView {
    focus_handle: FocusHandle,
    pdf_path: PathBuf,
    page_count: usize,
    rendered_pages: Vec<Option<RenderedPage>>,
    zoom_level: f32,
    error_message: Option<String>,
    list_state: ListState,
    _render_task: Task<()>,
    _watch_task: Task<()>,
}

impl PdfViewerView {
    pub fn new(pdf_path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list_state = ListState::new(0, ListAlignment::Top, px(2000.));

        let mut this = Self {
            focus_handle: cx.focus_handle(),
            pdf_path: pdf_path.clone(),
            page_count: 0,
            rendered_pages: Vec::new(),
            zoom_level: 1.0,
            error_message: None,
            list_state,
            _render_task: Task::ready(()),
            _watch_task: Task::ready(()),
        };

        this.load_pdf(window, cx);
        this.start_file_watcher(window, cx);
        this
    }

    fn load_pdf(&mut self, window: &Window, cx: &mut Context<Self>) {
        let path = self.pdf_path.clone();
        let dpi = DEFAULT_DPI * self.zoom_level;

        self._render_task = cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move { render_pdf_pages(&path, dpi) })
                .await;

            this.update_in(cx, |view, _window, cx| match result {
                Ok(pages) => {
                    view.page_count = pages.len();
                    view.rendered_pages = pages.into_iter().map(Some).collect();
                    view.error_message = None;
                    let scroll_top = view.list_state.logical_scroll_top();
                    view.list_state.reset(view.page_count);
                    view.list_state.scroll_to(scroll_top);
                    cx.notify();
                }
                Err(error) => {
                    log::error!("Failed to render PDF: {:?}", error);
                    view.page_count = 0;
                    view.rendered_pages.clear();
                    view.error_message = Some(format!("{:#}", error));
                    view.list_state.reset(0);
                    cx.notify();
                }
            })
            .ok();
        });
    }

    fn start_file_watcher(&mut self, window: &Window, cx: &mut Context<Self>) {
        let path = self.pdf_path.clone();

        self._watch_task = cx.spawn_in(window, async move |this, cx| {
            let mut last_modified = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok();

            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(1))
                    .await;

                let current_modified = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok();

                if current_modified != last_modified && current_modified.is_some() {
                    last_modified = current_modified;
                    let reload_result = this.update_in(cx, |view, window, cx| {
                        view.load_pdf(window, cx);
                    });
                    if reload_result.is_err() {
                        break;
                    }
                }
            }
        });
    }

    fn zoom_in(&mut self, _: &ZoomIn, window: &mut Window, cx: &mut Context<Self>) {
        let new_zoom = (self.zoom_level * ZOOM_STEP).min(MAX_ZOOM);
        if (new_zoom - self.zoom_level).abs() > f32::EPSILON {
            self.zoom_level = new_zoom;
            self.load_pdf(window, cx);
        }
    }

    fn zoom_out(&mut self, _: &ZoomOut, window: &mut Window, cx: &mut Context<Self>) {
        let new_zoom = (self.zoom_level / ZOOM_STEP).max(MIN_ZOOM);
        if (new_zoom - self.zoom_level).abs() > f32::EPSILON {
            self.zoom_level = new_zoom;
            self.load_pdf(window, cx);
        }
    }

    fn fit_to_width(&mut self, _: &FitToWidth, window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_level = 1.0;
        self.load_pdf(window, cx);
    }

    fn fit_to_page(&mut self, _: &FitToPage, window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_level = 1.0;
        self.load_pdf(window, cx);
    }

    fn next_page(&mut self, _: &NextPage, _window: &mut Window, cx: &mut Context<Self>) {
        let scroll_top = self.list_state.logical_scroll_top();
        let current_page = scroll_top.item_ix;
        if current_page + 1 < self.page_count {
            self.list_state.scroll_to_reveal_item(current_page + 1);
            cx.notify();
        }
    }

    fn previous_page(&mut self, _: &PreviousPage, _window: &mut Window, cx: &mut Context<Self>) {
        let scroll_top = self.list_state.logical_scroll_top();
        let current_page = scroll_top.item_ix;
        if current_page > 0 {
            self.list_state.scroll_to_reveal_item(current_page - 1);
            cx.notify();
        }
    }

    fn go_to_page(&mut self, _: &GoToPage, _window: &mut Window, _cx: &mut Context<Self>) {
        // Placeholder for go-to-page dialog — will be implemented in a future story
    }

    fn current_page_label(&self) -> String {
        if self.page_count == 0 {
            return "No pages".to_string();
        }
        let scroll_top = self.list_state.logical_scroll_top();
        let current_page = scroll_top.item_ix + 1;
        format!("Page {} of {}", current_page, self.page_count)
    }

    fn file_name(&self) -> String {
        self.pdf_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "PDF".to_string())
    }

    pub fn open_pdf(
        workspace: &mut Workspace,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let view = cx.new(|cx| PdfViewerView::new(path, window, cx));
        workspace.active_pane().update(cx, |pane, cx| {
            pane.add_item(Box::new(view), true, true, None, window, cx);
        });
        cx.notify();
    }

    pub fn open_pdf_to_the_side(
        workspace: &mut Workspace,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let view = cx.new(|cx| PdfViewerView::new(path, window, cx));
        let pane = workspace
            .find_pane_in_direction(workspace::SplitDirection::Right, cx)
            .unwrap_or_else(|| {
                workspace.split_pane(
                    workspace.active_pane().clone(),
                    workspace::SplitDirection::Right,
                    window,
                    cx,
                )
            });
        pane.update(cx, |pane, cx| {
            pane.add_item(Box::new(view), false, false, None, window, cx);
        });
        cx.notify();
    }

    pub fn register(
        workspace: &mut Workspace,
        _window: &mut Window,
        _cx: &mut Context<Workspace>,
    ) {
        workspace.register_action(move |workspace, _: &OpenPdfViewer, window, cx| {
            if let Some(path) = find_pdf_for_active_tex(workspace, cx) {
                Self::open_pdf(workspace, path, window, cx);
            }
        });

        workspace.register_action(
            move |workspace, _: &OpenPdfViewerToTheSide, window, cx| {
                if let Some(path) = find_pdf_for_active_tex(workspace, cx) {
                    Self::open_pdf_to_the_side(workspace, path, window, cx);
                }
            },
        );
    }
}

fn find_pdf_for_active_tex(workspace: &Workspace, cx: &App) -> Option<PathBuf> {
    let active_item = workspace.active_item(cx)?;
    let project_path = active_item.project_path(cx)?;
    let path = project_path.path.as_ref();

    let ext = path.extension()?;
    if !ext.eq_ignore_ascii_case("tex") {
        return None;
    }

    let worktree = workspace
        .project()
        .read(cx)
        .worktree_for_id(project_path.worktree_id, cx)?;
    let abs_path = worktree.read(cx).abs_path().join(path);
    let pdf_path = abs_path.with_extension("pdf");

    if pdf_path.exists() {
        Some(pdf_path)
    } else {
        None
    }
}

/// Render all pages of a PDF document to images.
///
/// This function is designed to run on a background thread. All mupdf types
/// are created and destroyed within this synchronous function — they never
/// cross thread boundaries.
fn render_pdf_pages(path: &Path, dpi: f32) -> Result<Vec<RenderedPage>> {
    let path_str = path
        .to_str()
        .context("PDF path contains non-UTF-8 characters")?;
    let document =
        mupdf::Document::open(path_str).context("Failed to open PDF document")?;

    let page_count = document
        .page_count()
        .context("Failed to get page count")?;
    let mut pages = Vec::with_capacity(page_count as usize);

    let scale = dpi / 72.0;
    let transform = mupdf::Matrix::new_scale(scale, scale);

    for page_idx in 0..page_count {
        let page = document
            .load_page(page_idx)
            .with_context(|| format!("Failed to load page {}", page_idx))?;

        // Render with RGB colorspace and no alpha (opaque white background)
        let pixmap = page
            .to_pixmap(
                &transform,
                &mupdf::Colorspace::device_rgb(),
                false,
                true,
            )
            .with_context(|| format!("Failed to render page {}", page_idx))?;

        let width = pixmap.width();
        let height = pixmap.height();
        let samples = pixmap.samples();
        let components = pixmap.n() as usize;

        // Convert to BGRA for RenderImage (GPUI expects BGRA pixel data)
        let pixel_count = (width as usize) * (height as usize);
        let mut bgra_data = Vec::with_capacity(pixel_count * 4);

        for i in 0..pixel_count {
            let offset = i * components;
            if offset + 2 < samples.len() {
                let r = samples[offset];
                let g = samples[offset + 1];
                let b = samples[offset + 2];
                let a = if components >= 4 && offset + 3 < samples.len() {
                    samples[offset + 3]
                } else {
                    255
                };
                bgra_data.push(b);
                bgra_data.push(g);
                bgra_data.push(r);
                bgra_data.push(a);
            }
        }

        let rgba_image = RgbaImage::from_raw(width, height, bgra_data)
            .context("Failed to create image from pixel data")?;

        let render_image = Arc::new(RenderImage::new(vec![image::Frame::new(rgba_image)]));

        pages.push(RenderedPage {
            image: render_image,
        });
    }

    Ok(pages)
}

impl Render for PdfViewerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page_label = self.current_page_label();
        let zoom_pct = (self.zoom_level * 100.0) as u32;
        let zoom_label = format!("{}%", zoom_pct);

        v_flex()
            .id("PdfViewer")
            .key_context("PdfViewer")
            .track_focus(&self.focus_handle(cx))
            .size_full()
            .bg(cx.theme().colors().editor_background)
            .on_action(cx.listener(Self::zoom_in))
            .on_action(cx.listener(Self::zoom_out))
            .on_action(cx.listener(Self::fit_to_width))
            .on_action(cx.listener(Self::fit_to_page))
            .on_action(cx.listener(Self::next_page))
            .on_action(cx.listener(Self::previous_page))
            .on_action(cx.listener(Self::go_to_page))
            .child(
                h_flex()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().colors().border)
                    .child(
                        Label::new(page_label)
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new(zoom_label)
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
            )
            .map(|element| {
                if let Some(error) = &self.error_message {
                    element.child(
                        div()
                            .flex_grow()
                            .flex()
                            .justify_center()
                            .items_center()
                            .p_4()
                            .child(
                                Label::new(format!("Failed to load PDF: {}", error))
                                    .color(Color::Error),
                            ),
                    )
                } else if self.page_count > 0 {
                    element.child(
                        div().flex_grow().child(
                            list(
                                self.list_state.clone(),
                                cx.processor(|this, page_idx, _window, _cx| {
                                    if let Some(Some(page)) =
                                        this.rendered_pages.get(page_idx)
                                    {
                                        div()
                                            .flex()
                                            .justify_center()
                                            .py_1()
                                            .child(
                                                img(page.image.clone()).max_w_full().id(
                                                    SharedString::from(format!(
                                                        "pdf-page-{}",
                                                        page_idx
                                                    )),
                                                ),
                                            )
                                            .into_any()
                                    } else {
                                        div()
                                            .h(px(800.))
                                            .flex()
                                            .justify_center()
                                            .items_center()
                                            .child(
                                                Label::new("Loading...")
                                                    .color(Color::Muted),
                                            )
                                            .into_any()
                                    }
                                }),
                            )
                            .size_full(),
                        ),
                    )
                } else {
                    element.child(
                        div()
                            .flex_grow()
                            .flex()
                            .justify_center()
                            .items_center()
                            .child(Label::new("No PDF loaded").color(Color::Muted)),
                    )
                }
            })
    }
}

impl Focusable for PdfViewerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<()> for PdfViewerView {}

impl Item for PdfViewerView {
    type Event = ();

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::File))
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        self.file_name().into()
    }

    fn telemetry_event_text(&self) -> Option<&'static str> {
        Some("pdf viewer: open")
    }

    fn to_item_events(_event: &Self::Event, _f: &mut dyn FnMut(workspace::item::ItemEvent)) {}
}
