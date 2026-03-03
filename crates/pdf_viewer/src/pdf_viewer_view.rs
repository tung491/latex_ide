use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use editor::{Editor, EditorElement, EditorEvent, EditorStyle};
use gpui::{
    img, list, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ListAlignment, ListState, ParentElement, Render, RenderImage, SharedString, Styled,
    Subscription, Task, TextStyle, Window,
};
use image::RgbaImage;
use settings::Settings;
use theme::ThemeSettings;
use ui::{Tooltip, prelude::*};
use workspace::item::Item;
use workspace::Workspace;

use crate::{
    DismissSearch, FindNextInPdf, FindPreviousInPdf, FitToPage, FitToWidth, GoToPage, NextPage,
    OpenPdfViewer, OpenPdfViewerToTheSide, PreviousPage, SearchInPdf, ToggleCaseSensitiveInPdf,
    ZoomIn, ZoomOut,
};

const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 5.0;
const ZOOM_STEP: f32 = 1.15;
const DEFAULT_DPI: f32 = 144.0;
const SEARCH_HIT_MAX: u32 = 500;

struct RenderedPage {
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
}

#[derive(Clone)]
struct SearchMatch {
    page_index: usize,
    rect: mupdf::Rect,
}

struct PageSearchData {
    page_bounds: mupdf::Rect,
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
    // Search state
    search_visible: bool,
    search_query: String,
    search_matches: Vec<SearchMatch>,
    current_match_index: Option<usize>,
    case_sensitive: bool,
    query_editor: Entity<Editor>,
    page_search_data: Vec<PageSearchData>,
    _search_task: Task<()>,
    highlighted_pages: Vec<Option<Arc<RenderImage>>>,
    _subscriptions: Vec<Subscription>,
}

impl PdfViewerView {
    pub fn new(pdf_path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list_state = ListState::new(0, ListAlignment::Top, px(2000.));

        let query_editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Search in PDF...", window, cx);
            editor
        });

        let editor_subscription =
            cx.subscribe_in(&query_editor, window, Self::on_query_editor_event);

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
            search_visible: false,
            search_query: String::new(),
            search_matches: Vec::new(),
            current_match_index: None,
            case_sensitive: false,
            query_editor,
            page_search_data: Vec::new(),
            _search_task: Task::ready(()),
            highlighted_pages: Vec::new(),
            _subscriptions: vec![editor_subscription],
        };

        this.load_pdf(window, cx);
        this.start_file_watcher(window, cx);
        this
    }

    fn on_query_editor_event(
        &mut self,
        _editor: &Entity<Editor>,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let EditorEvent::Edited { .. } = event {
            let query = self.query_editor.read(cx).text(cx);
            if query != self.search_query {
                self.search_query = query;
                self.perform_search(window, cx);
            }
        }
    }

    fn load_pdf(&mut self, window: &Window, cx: &mut Context<Self>) {
        let path = self.pdf_path.clone();
        let dpi = DEFAULT_DPI * self.zoom_level;

        self._render_task = cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move { render_pdf_pages(&path, dpi) })
                .await;

            this.update_in(cx, |view, window, cx| match result {
                Ok((pages, page_data)) => {
                    view.page_count = pages.len();
                    view.page_search_data = page_data;
                    view.rendered_pages = pages.into_iter().map(Some).collect();
                    view.highlighted_pages = vec![None; view.page_count];
                    view.error_message = None;
                    let scroll_top = view.list_state.logical_scroll_top();
                    view.list_state.reset(view.page_count);
                    view.list_state.scroll_to(scroll_top);
                    if !view.search_query.is_empty() {
                        view.perform_search(window, cx);
                    }
                    cx.notify();
                }
                Err(error) => {
                    log::error!("Failed to render PDF: {:?}", error);
                    view.page_count = 0;
                    view.rendered_pages.clear();
                    view.page_search_data.clear();
                    view.highlighted_pages.clear();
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

    fn perform_search(&mut self, window: &Window, cx: &mut Context<Self>) {
        let query = self.search_query.clone();
        let path = self.pdf_path.clone();
        let case_sensitive = self.case_sensitive;
        let dpi = DEFAULT_DPI * self.zoom_level;

        if query.is_empty() {
            self.search_matches.clear();
            self.current_match_index = None;
            self.highlighted_pages = vec![None; self.page_count];
            cx.notify();
            return;
        }

        self._search_task = cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    search_pdf_pages(&path, &query, case_sensitive, dpi)
                })
                .await;

            this.update_in(cx, |view, _window, cx| {
                match result {
                    Ok(matches) => {
                        view.search_matches = matches;
                        if view.search_matches.is_empty() {
                            view.current_match_index = None;
                        } else {
                            view.current_match_index = Some(0);
                        }
                        view.rebuild_highlighted_pages();
                    }
                    Err(error) => {
                        log::error!("PDF search failed: {:?}", error);
                        view.search_matches.clear();
                        view.current_match_index = None;
                        view.highlighted_pages = vec![None; view.page_count];
                    }
                }
                cx.notify();
            })
            .ok();
        });
    }

    fn rebuild_highlighted_pages(&mut self) {
        self.highlighted_pages = vec![None; self.page_count];

        if self.search_matches.is_empty() {
            return;
        }

        for page_idx in 0..self.page_count {
            let page_matches: Vec<&SearchMatch> = self
                .search_matches
                .iter()
                .filter(|m| m.page_index == page_idx)
                .collect();

            if page_matches.is_empty() {
                continue;
            }

            let rendered_page = match self.rendered_pages.get(page_idx) {
                Some(Some(page)) => page,
                _ => continue,
            };

            let page_data = match self.page_search_data.get(page_idx) {
                Some(data) => data,
                None => continue,
            };

            let current_match_page = self
                .current_match_index
                .and_then(|idx| self.search_matches.get(idx))
                .map(|m| m.page_index);

            let current_match_rect = if current_match_page == Some(page_idx) {
                self.current_match_index
                    .and_then(|idx| self.search_matches.get(idx))
                    .map(|m| m.rect)
            } else {
                None
            };

            if let Some(highlighted) = build_highlighted_image(
                rendered_page,
                page_data,
                &page_matches,
                current_match_rect,
                self.zoom_level,
            ) {
                self.highlighted_pages[page_idx] = Some(highlighted);
            }
        }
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
        // Placeholder for go-to-page dialog
    }

    fn search_in_pdf(
        &mut self,
        _: &SearchInPdf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_visible = true;
        window.focus(&self.query_editor.focus_handle(cx), cx);
        cx.notify();
    }

    fn dismiss_search(
        &mut self,
        _: &DismissSearch,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_visible = false;
        self.search_matches.clear();
        self.current_match_index = None;
        self.highlighted_pages = vec![None; self.page_count];
        cx.notify();
    }

    fn find_next_in_pdf(
        &mut self,
        _: &FindNextInPdf,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search_matches.is_empty() {
            return;
        }
        let next = match self.current_match_index {
            Some(idx) => (idx + 1) % self.search_matches.len(),
            None => 0,
        };
        self.current_match_index = Some(next);
        self.scroll_to_current_match();
        self.rebuild_highlighted_pages();
        cx.notify();
    }

    fn find_previous_in_pdf(
        &mut self,
        _: &FindPreviousInPdf,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search_matches.is_empty() {
            return;
        }
        let prev = match self.current_match_index {
            Some(idx) => {
                if idx == 0 {
                    self.search_matches.len() - 1
                } else {
                    idx - 1
                }
            }
            None => self.search_matches.len() - 1,
        };
        self.current_match_index = Some(prev);
        self.scroll_to_current_match();
        self.rebuild_highlighted_pages();
        cx.notify();
    }

    fn toggle_case_sensitive(
        &mut self,
        _: &ToggleCaseSensitiveInPdf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.case_sensitive = !self.case_sensitive;
        if !self.search_query.is_empty() {
            self.perform_search(window, cx);
        }
        cx.notify();
    }

    fn scroll_to_current_match(&mut self) {
        if let Some(idx) = self.current_match_index {
            if let Some(search_match) = self.search_matches.get(idx) {
                self.list_state
                    .scroll_to_reveal_item(search_match.page_index);
            }
        }
    }

    fn current_page_label(&self) -> String {
        if self.page_count == 0 {
            return "No pages".to_string();
        }
        let scroll_top = self.list_state.logical_scroll_top();
        let current_page = scroll_top.item_ix + 1;
        format!("Page {} of {}", current_page, self.page_count)
    }

    fn search_match_label(&self) -> String {
        let total = self.search_matches.len();
        match self.current_match_index {
            Some(idx) if total > 0 => format!("{} of {}", idx + 1, total),
            _ if total > 0 => format!("{} matches", total),
            _ => "No matches".to_string(),
        }
    }

    fn file_name(&self) -> String {
        self.pdf_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "PDF".to_string())
    }

    fn render_search_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = ThemeSettings::get_global(cx);
        let text_style = TextStyle {
            color: cx.theme().colors().text,
            font_family: settings.buffer_font.family.clone(),
            font_features: settings.buffer_font.features.clone(),
            font_fallbacks: settings.buffer_font.fallbacks.clone(),
            font_size: rems(0.875).into(),
            font_weight: settings.buffer_font.weight,
            line_height: relative(1.3),
            ..TextStyle::default()
        };

        let editor_style = EditorStyle {
            background: cx.theme().colors().editor_background,
            local_player: cx.theme().players().local(),
            text: text_style,
            ..EditorStyle::default()
        };

        let match_label = if self.search_query.is_empty() {
            String::new()
        } else {
            self.search_match_label()
        };

        h_flex()
            .px_2()
            .py_1()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().colors().border)
            .bg(cx.theme().colors().toolbar_background)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_32()
                    .h_7()
                    .px_2()
                    .border_1()
                    .border_color(cx.theme().colors().border)
                    .rounded_md()
                    .bg(cx.theme().colors().editor_background)
                    .child(EditorElement::new(&self.query_editor, editor_style)),
            )
            .when(!match_label.is_empty(), |this| {
                this.child(
                    Label::new(match_label)
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
            })
            .child(
                IconButton::new("pdf-search-case-sensitive", IconName::CaseSensitive)
                    .shape(ui::IconButtonShape::Square)
                    .size(ButtonSize::Compact)
                    .toggle_state(self.case_sensitive)
                    .tooltip(Tooltip::text("Toggle Case Sensitivity"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_case_sensitive(&ToggleCaseSensitiveInPdf, window, cx);
                    })),
            )
            .child(
                IconButton::new("pdf-search-prev", IconName::ChevronUp)
                    .shape(ui::IconButtonShape::Square)
                    .size(ButtonSize::Compact)
                    .tooltip(Tooltip::text("Previous Match"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.find_previous_in_pdf(&FindPreviousInPdf, window, cx);
                    })),
            )
            .child(
                IconButton::new("pdf-search-next", IconName::ChevronDown)
                    .shape(ui::IconButtonShape::Square)
                    .size(ButtonSize::Compact)
                    .tooltip(Tooltip::text("Next Match"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.find_next_in_pdf(&FindNextInPdf, window, cx);
                    })),
            )
            .child(
                IconButton::new("pdf-search-dismiss", IconName::Close)
                    .shape(ui::IconButtonShape::Square)
                    .size(ButtonSize::Compact)
                    .tooltip(Tooltip::text("Close Search"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dismiss_search(&DismissSearch, window, cx);
                    })),
            )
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

fn render_pdf_pages(
    path: &Path,
    dpi: f32,
) -> Result<(Vec<RenderedPage>, Vec<PageSearchData>)> {
    let path_str = path
        .to_str()
        .context("PDF path contains non-UTF-8 characters")?;
    let document = mupdf::Document::open(path_str).context("Failed to open PDF document")?;

    let page_count = document
        .page_count()
        .context("Failed to get page count")?;
    let mut pages = Vec::with_capacity(page_count as usize);
    let mut page_data = Vec::with_capacity(page_count as usize);

    let scale = dpi / 72.0;
    let transform = mupdf::Matrix::new_scale(scale, scale);

    for page_idx in 0..page_count {
        let page = document
            .load_page(page_idx)
            .with_context(|| format!("Failed to load page {}", page_idx))?;

        let page_bounds = page
            .bounds()
            .with_context(|| format!("Failed to get bounds for page {}", page_idx))?;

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
            width,
            height,
        });

        page_data.push(PageSearchData { page_bounds });
    }

    Ok((pages, page_data))
}

fn search_pdf_pages(
    path: &Path,
    query: &str,
    case_sensitive: bool,
    _dpi: f32,
) -> Result<Vec<SearchMatch>> {
    let path_str = path
        .to_str()
        .context("PDF path contains non-UTF-8 characters")?;
    let document = mupdf::Document::open(path_str).context("Failed to open PDF document")?;

    let page_count = document
        .page_count()
        .context("Failed to get page count")?;
    let mut matches = Vec::new();

    for page_idx in 0..page_count {
        let page = document
            .load_page(page_idx)
            .with_context(|| format!("Failed to load page {} for search", page_idx))?;

        // mupdf's Page::search is case-insensitive by default.
        let quads = page
            .search(query, SEARCH_HIT_MAX)
            .with_context(|| format!("Failed to search page {}", page_idx))?;

        if case_sensitive && !quads.is_empty() {
            // mupdf search is case-insensitive, so for case-sensitive mode we
            // extract the full page text and count exact case matches, then take
            // only that many quad positions from the mupdf results.
            let text_page = page
                .to_text_page(mupdf::TextPageFlags::empty())
                .with_context(|| {
                    format!("Failed to extract text from page {}", page_idx)
                })?;
            let page_text = text_page
                .to_text()
                .with_context(|| format!("Failed to get text for page {}", page_idx))?;

            let case_sensitive_count = page_text.matches(query).count();
            for quad in quads.iter().take(case_sensitive_count) {
                let rect: mupdf::Rect = (*quad).into();
                matches.push(SearchMatch {
                    page_index: page_idx as usize,
                    rect,
                });
            }
        } else {
            for quad in quads.iter() {
                let rect: mupdf::Rect = (*quad).into();
                matches.push(SearchMatch {
                    page_index: page_idx as usize,
                    rect,
                });
            }
        }
    }

    Ok(matches)
}

fn build_highlighted_image(
    rendered_page: &RenderedPage,
    page_data: &PageSearchData,
    page_matches: &[&SearchMatch],
    current_match_rect: Option<mupdf::Rect>,
    zoom_level: f32,
) -> Option<Arc<RenderImage>> {
    if page_matches.is_empty() {
        return None;
    }

    let source_image = &rendered_page.image;
    let source_bytes = source_image.as_bytes(0)?;
    let (width, height) = (rendered_page.width, rendered_page.height);

    let mut image_data = source_bytes.to_vec();

    let page_bounds = &page_data.page_bounds;
    if page_bounds.x1 <= page_bounds.x0 || page_bounds.y1 <= page_bounds.y0 {
        return None;
    }

    let scale = (DEFAULT_DPI * zoom_level) / 72.0;

    for search_match in page_matches {
        let rect = &search_match.rect;

        let is_current = current_match_rect
            .as_ref()
            .map(|cr| {
                (cr.x0 - rect.x0).abs() < 0.1
                    && (cr.y0 - rect.y0).abs() < 0.1
                    && (cr.x1 - rect.x1).abs() < 0.1
                    && (cr.y1 - rect.y1).abs() < 0.1
            })
            .unwrap_or(false);

        // Convert PDF coordinates to pixel coordinates
        let px_x0 = ((rect.x0 - page_bounds.x0) * scale).round() as i32;
        let px_y0 = ((rect.y0 - page_bounds.y0) * scale).round() as i32;
        let px_x1 = ((rect.x1 - page_bounds.x0) * scale).round() as i32;
        let px_y1 = ((rect.y1 - page_bounds.y0) * scale).round() as i32;

        let px_x0 = px_x0.max(0) as u32;
        let px_y0 = px_y0.max(0) as u32;
        let px_x1 = (px_x1.max(0) as u32).min(width);
        let px_y1 = (px_y1.max(0) as u32).min(height);

        // Highlight color: yellow for normal matches, orange for current match
        // In BGRA format (since the image data is already BGRA)
        let (highlight_b, highlight_g, highlight_r, highlight_a) = if is_current {
            (0u8, 165u8, 255u8, 128u8) // orange, semi-transparent
        } else {
            (0u8, 255u8, 255u8, 80u8) // yellow, semi-transparent
        };

        for y in px_y0..px_y1 {
            for x in px_x0..px_x1 {
                let pixel_offset = ((y * width + x) * 4) as usize;
                if pixel_offset + 3 < image_data.len() {
                    // Alpha blend the highlight over the existing pixel
                    let alpha = highlight_a as f32 / 255.0;
                    let inv_alpha = 1.0 - alpha;

                    let existing_b = image_data[pixel_offset] as f32;
                    let existing_g = image_data[pixel_offset + 1] as f32;
                    let existing_r = image_data[pixel_offset + 2] as f32;

                    image_data[pixel_offset] =
                        (existing_b * inv_alpha + highlight_b as f32 * alpha) as u8;
                    image_data[pixel_offset + 1] =
                        (existing_g * inv_alpha + highlight_g as f32 * alpha) as u8;
                    image_data[pixel_offset + 2] =
                        (existing_r * inv_alpha + highlight_r as f32 * alpha) as u8;
                }
            }
        }
    }

    let highlighted = RgbaImage::from_raw(width, height, image_data)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(
        highlighted,
    )])))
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
            .on_action(cx.listener(Self::search_in_pdf))
            .on_action(cx.listener(Self::dismiss_search))
            .on_action(cx.listener(Self::find_next_in_pdf))
            .on_action(cx.listener(Self::find_previous_in_pdf))
            .on_action(cx.listener(Self::toggle_case_sensitive))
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
            .when(self.search_visible, |element| {
                element.child(self.render_search_bar(cx))
            })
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
                                    let page_image =
                                        this.highlighted_pages.get(page_idx).cloned().flatten().or_else(
                                            || {
                                                this.rendered_pages
                                                    .get(page_idx)
                                                    .and_then(|p| p.as_ref())
                                                    .map(|p| p.image.clone())
                                            },
                                        );

                                    if let Some(image) = page_image {
                                        div()
                                            .flex()
                                            .justify_center()
                                            .py_1()
                                            .child(
                                                img(image).max_w_full().id(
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
