use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use editor::{Editor, EditorElement, EditorEvent, EditorStyle, ToPoint};
use gpui::{
    anchored, canvas, deferred, img, list, App, Bounds, ClipboardItem, Context, Corner,
    DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, ListAlignment,
    ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Point, Render, RenderImage, SharedString, Styled, Subscription, Task, TextStyle, Window,
};
use image::RgbaImage;
use settings::Settings;
use theme::ThemeSettings;
use ui::{ContextMenu, Tooltip, prelude::*};
use workspace::item::Item;
use workspace::Workspace;

use crate::{
    CopyFromPdf, DismissSearch, FindNextInPdf, FindPreviousInPdf, FitToPage, FitToWidth, GoToPage,
    NextPage, OpenPdfViewer, OpenPdfViewerToTheSide, PreviousPage, SearchInPdf,
    SyncTexForwardSearch, SyncTexInverseSearch, ToggleCaseSensitiveInPdf, TogglePdfViewer, ZoomIn,
    ZoomOut,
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

#[derive(Clone, Debug)]
struct SelectionPoint {
    page_index: usize,
    pdf_x: f32,
    pdf_y: f32,
}

#[derive(Clone)]
struct SelectionRect {
    page_index: usize,
    rect: mupdf::Rect,
}

#[derive(Clone, Debug)]
struct SyncTexResult {
    page: usize,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

struct SyncTexHighlight {
    page_index: usize,
    rect: mupdf::Rect,
    highlighted_page: Option<Arc<RenderImage>>,
}

#[derive(Clone, Debug)]
struct SyncTexInverseResult {
    input: PathBuf,
    line: u32,
    column: u32,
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
    // Text selection state
    selection_start: Option<SelectionPoint>,
    selection_end: Option<SelectionPoint>,
    is_selecting: bool,
    selected_text: String,
    selection_rects: Vec<SelectionRect>,
    selection_highlighted_pages: Vec<Option<Arc<RenderImage>>>,
    _selection_task: Task<()>,
    // Page image bounds tracking (for mouse coordinate mapping)
    page_image_bounds: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    // Context menu state
    context_menu: Option<(Entity<ContextMenu>, Point<Pixels>, Subscription)>,
    // SyncTeX forward search highlight state
    synctex_highlight: Option<SyncTexHighlight>,
    _synctex_fade_task: Task<()>,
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
            selection_start: None,
            selection_end: None,
            is_selecting: false,
            selected_text: String::new(),
            selection_rects: Vec::new(),
            selection_highlighted_pages: Vec::new(),
            _selection_task: Task::ready(()),
            page_image_bounds: Rc::new(RefCell::new(HashMap::default())),
            context_menu: None,
            synctex_highlight: None,
            _synctex_fade_task: Task::ready(()),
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
                    view.selection_highlighted_pages = vec![None; view.page_count];
                    view.clear_selection();
                    view.synctex_highlight = None;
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
                    view.selection_highlighted_pages.clear();
                    view.clear_selection();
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

    fn clear_selection(&mut self) {
        self.selection_start = None;
        self.selection_end = None;
        self.is_selecting = false;
        self.selected_text.clear();
        self.selection_rects.clear();
    }

    pub fn pdf_path(&self) -> &Path {
        &self.pdf_path
    }

    pub fn scroll_to_synctex_result(
        &mut self,
        result: SyncTexResult,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let page_index = result.page.saturating_sub(1);
        if page_index >= self.page_count {
            return;
        }

        // Build a highlight rect from SyncTeX coordinates.
        // SyncTeX gives (x, y) as the top-left of the reference point and (width, height)
        // as the bounding box dimensions. The y coordinate in SyncTeX is from the top of the page.
        let highlight_rect = mupdf::Rect {
            x0: result.x,
            y0: result.y - result.height,
            x1: result.x + result.width.max(200.0),
            y1: result.y,
        };

        // Build highlight image for this page
        let highlighted_page = self
            .rendered_pages
            .get(page_index)
            .and_then(|p| p.as_ref())
            .and_then(|rendered_page| {
                self.page_search_data
                    .get(page_index)
                    .and_then(|page_data| {
                        build_synctex_highlighted_image(
                            rendered_page,
                            page_data,
                            &highlight_rect,
                            self.zoom_level,
                        )
                    })
            });

        self.synctex_highlight = Some(SyncTexHighlight {
            page_index,
            rect: highlight_rect,
            highlighted_page,
        });

        // Scroll to the page
        self.list_state.scroll_to_reveal_item(page_index);
        cx.notify();

        // Fade the highlight after 2 seconds
        self._synctex_fade_task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(2))
                .await;
            this.update_in(cx, |view, _window, cx| {
                view.synctex_highlight = None;
                cx.notify();
            })
            .ok();
        });
    }

    fn window_pos_to_pdf_coords(
        &self,
        page_index: usize,
        window_position: Point<Pixels>,
    ) -> Option<(f32, f32)> {
        let image_bounds = self.page_image_bounds.borrow();
        let element_bounds = image_bounds.get(&page_index)?;
        let page_data = self.page_search_data.get(page_index)?;
        let page_bounds = &page_data.page_bounds;
        let scale = (DEFAULT_DPI * self.zoom_level) / 72.0;
        let position_in_page = Point::new(
            window_position.x - element_bounds.origin.x,
            window_position.y - element_bounds.origin.y,
        );
        let pdf_x = position_in_page.x.0 / scale + page_bounds.x0;
        let pdf_y = position_in_page.y.0 / scale + page_bounds.y0;
        Some((pdf_x, pdf_y))
    }

    fn page_index_at_position(&self, window_position: Point<Pixels>) -> Option<usize> {
        let image_bounds = self.page_image_bounds.borrow();
        for (page_idx, bounds) in image_bounds.iter() {
            if bounds.contains(&window_position) {
                return Some(*page_idx);
            }
        }
        None
    }

    fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button == MouseButton::Right {
            self.on_right_click(event, window, cx);
            return;
        }

        if event.button != MouseButton::Left {
            return;
        }

        let page_index = match self.page_index_at_position(event.position) {
            Some(idx) => idx,
            None => return,
        };

        // Cmd+Click (macOS) / Ctrl+Click (linux/windows) or double-click triggers inverse search
        if event.modifiers.platform || event.click_count >= 2 {
            if let Some((pdf_x, pdf_y)) =
                self.window_pos_to_pdf_coords(page_index, event.position)
            {
                self.perform_inverse_search(page_index, pdf_x, pdf_y, window, cx);
                return;
            }
        }

        if let Some((pdf_x, pdf_y)) = self.window_pos_to_pdf_coords(page_index, event.position) {
            self.selection_start = Some(SelectionPoint {
                page_index,
                pdf_x,
                pdf_y,
            });
            self.selection_end = None;
            self.is_selecting = true;
            self.selected_text.clear();
            self.selection_rects.clear();
            self.selection_highlighted_pages = vec![None; self.page_count];
            self.context_menu = None;
            cx.notify();
        }
    }

    fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }

        let page_index = self
            .page_index_at_position(event.position)
            .or_else(|| {
                self.selection_start
                    .as_ref()
                    .map(|s| s.page_index)
            })
            .unwrap_or(0);

        if let Some((pdf_x, pdf_y)) = self.window_pos_to_pdf_coords(page_index, event.position) {
            self.selection_end = Some(SelectionPoint {
                page_index,
                pdf_x,
                pdf_y,
            });
            self.update_selection_preview();
            cx.notify();
        }
    }

    fn handle_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button == MouseButton::Left && self.is_selecting {
            let page_index = self
                .page_index_at_position(event.position)
                .or_else(|| {
                    self.selection_end
                        .as_ref()
                        .or(self.selection_start.as_ref())
                        .map(|s| s.page_index)
                })
                .unwrap_or(0);

            if let Some((pdf_x, pdf_y)) =
                self.window_pos_to_pdf_coords(page_index, event.position)
            {
                self.selection_end = Some(SelectionPoint {
                    page_index,
                    pdf_x,
                    pdf_y,
                });
            }
            self.is_selecting = false;
            self.extract_selected_text(window, cx);
        }
    }

    fn on_right_click(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = event.position;
        let has_selection = !self.selected_text.is_empty();

        let selected_text = self.selected_text.clone();
        let entity = cx.entity();
        let context_menu = ContextMenu::build(window, cx, |menu, _, _| {
            menu.when(has_selection, |menu| {
                menu.entry("Copy", Some(Box::new(CopyFromPdf)), {
                    let selected_text = selected_text.clone();
                    move |_window, cx| {
                        if !selected_text.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                selected_text.clone(),
                            ));
                        }
                    }
                })
            })
            .when(!has_selection, |menu| {
                menu.entry("Select All Text on Page", None, {
                    let entity = entity.clone();
                    move |_window, cx| {
                        entity.update(cx, |this, cx| {
                            this.select_all_on_current_page(cx);
                        });
                    }
                })
            })
        });

        window.focus(&context_menu.focus_handle(cx), cx);
        let subscription = cx.subscribe(&context_menu, |this, _, _: &DismissEvent, cx| {
            this.context_menu.take();
            cx.notify();
        });
        self.context_menu = Some((context_menu, position, subscription));
        cx.notify();
    }

    fn select_all_on_current_page(&mut self, cx: &mut Context<Self>) {
        let scroll_top = self.list_state.logical_scroll_top();
        let page_index = scroll_top.item_ix;
        if let Some(page_data) = self.page_search_data.get(page_index) {
            let bounds = &page_data.page_bounds;
            self.selection_start = Some(SelectionPoint {
                page_index,
                pdf_x: bounds.x0,
                pdf_y: bounds.y0,
            });
            self.selection_end = Some(SelectionPoint {
                page_index,
                pdf_x: bounds.x1,
                pdf_y: bounds.y1,
            });
            self.is_selecting = false;
            self.extract_selected_text_sync();
            cx.notify();
        }
    }

    fn update_selection_preview(&mut self) {
        let (start, end) = match (&self.selection_start, &self.selection_end) {
            (Some(start), Some(end)) => (start.clone(), end.clone()),
            _ => return,
        };

        let (first_page, last_page) = if start.page_index <= end.page_index {
            (start.page_index, end.page_index)
        } else {
            (end.page_index, start.page_index)
        };

        self.selection_rects.clear();

        for page_idx in first_page..=last_page {
            if let Some(page_data) = self.page_search_data.get(page_idx) {
                let bounds = &page_data.page_bounds;
                let selection_rect = if first_page == last_page {
                    let x0 = start.pdf_x.min(end.pdf_x);
                    let y0 = start.pdf_y.min(end.pdf_y);
                    let x1 = start.pdf_x.max(end.pdf_x);
                    let y1 = start.pdf_y.max(end.pdf_y);
                    mupdf::Rect {
                        x0,
                        y0,
                        x1,
                        y1,
                    }
                } else if page_idx == first_page {
                    let (sel_start, _sel_end) = if start.page_index <= end.page_index {
                        (&start, &end)
                    } else {
                        (&end, &start)
                    };
                    mupdf::Rect {
                        x0: bounds.x0,
                        y0: sel_start.pdf_y,
                        x1: bounds.x1,
                        y1: bounds.y1,
                    }
                } else if page_idx == last_page {
                    let (_sel_start, sel_end) = if start.page_index <= end.page_index {
                        (&start, &end)
                    } else {
                        (&end, &start)
                    };
                    mupdf::Rect {
                        x0: bounds.x0,
                        y0: bounds.y0,
                        x1: bounds.x1,
                        y1: sel_end.pdf_y,
                    }
                } else {
                    mupdf::Rect {
                        x0: bounds.x0,
                        y0: bounds.y0,
                        x1: bounds.x1,
                        y1: bounds.y1,
                    }
                };

                self.selection_rects.push(SelectionRect {
                    page_index: page_idx,
                    rect: selection_rect,
                });
            }
        }

        self.rebuild_selection_highlighted_pages();
    }

    fn rebuild_selection_highlighted_pages(&mut self) {
        self.selection_highlighted_pages = vec![None; self.page_count];

        if self.selection_rects.is_empty() {
            return;
        }

        for page_idx in 0..self.page_count {
            let page_rects: Vec<&SelectionRect> = self
                .selection_rects
                .iter()
                .filter(|r| r.page_index == page_idx)
                .collect();

            if page_rects.is_empty() {
                continue;
            }

            let base_image = self
                .highlighted_pages
                .get(page_idx)
                .cloned()
                .flatten()
                .or_else(|| {
                    self.rendered_pages
                        .get(page_idx)
                        .and_then(|p| p.as_ref())
                        .map(|p| p.image.clone())
                });

            let rendered_page = match self.rendered_pages.get(page_idx) {
                Some(Some(page)) => page,
                _ => continue,
            };

            let page_data = match self.page_search_data.get(page_idx) {
                Some(data) => data,
                None => continue,
            };

            if let Some(highlighted) = build_selection_highlighted_image(
                base_image.as_ref().unwrap_or(&rendered_page.image),
                rendered_page.width,
                rendered_page.height,
                page_data,
                &page_rects,
                self.zoom_level,
            ) {
                self.selection_highlighted_pages[page_idx] = Some(highlighted);
            }
        }
    }

    fn extract_selected_text(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (start, end) = match (&self.selection_start, &self.selection_end) {
            (Some(start), Some(end)) => (start.clone(), end.clone()),
            _ => return,
        };

        // Skip if selection is too small (just a click)
        if start.page_index == end.page_index
            && (start.pdf_x - end.pdf_x).abs() < 1.0
            && (start.pdf_y - end.pdf_y).abs() < 1.0
        {
            self.clear_selection();
            self.selection_highlighted_pages = vec![None; self.page_count];
            cx.notify();
            return;
        }

        let path = self.pdf_path.clone();
        let page_count = self.page_count;

        self._selection_task = cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    extract_text_in_selection(&path, &start, &end)
                })
                .await;

            this.update_in(cx, |view, _window, cx| {
                match result {
                    Ok((text, rects)) => {
                        view.selected_text = text;
                        view.selection_rects = rects;
                        view.rebuild_selection_highlighted_pages();
                    }
                    Err(error) => {
                        log::error!("Failed to extract selected text: {:?}", error);
                        view.selected_text.clear();
                        view.selection_rects.clear();
                        view.selection_highlighted_pages = vec![None; page_count];
                    }
                }
                cx.notify();
            })
            .ok();
        });
    }

    fn extract_selected_text_sync(&mut self) {
        let (start, end) = match (&self.selection_start, &self.selection_end) {
            (Some(start), Some(end)) => (start.clone(), end.clone()),
            _ => return,
        };

        match extract_text_in_selection(&self.pdf_path, &start, &end) {
            Ok((text, rects)) => {
                self.selected_text = text;
                self.selection_rects = rects;
                self.rebuild_selection_highlighted_pages();
            }
            Err(error) => {
                log::error!("Failed to extract selected text: {:?}", error);
            }
        }
    }

    fn copy_selected_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.selected_text.clone()));
        }
    }

    fn copy_from_pdf(&mut self, _: &CopyFromPdf, window: &mut Window, cx: &mut Context<Self>) {
        self.copy_selected_text(window, cx);
    }

    fn synctex_inverse_search(
        &mut self,
        _: &SyncTexInverseSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scroll_top = self.list_state.logical_scroll_top();
        let page_index = scroll_top.item_ix;

        if let Some(page_data) = self.page_search_data.get(page_index) {
            let bounds = &page_data.page_bounds;
            let center_x = (bounds.x0 + bounds.x1) / 2.0;
            let center_y = (bounds.y0 + bounds.y1) / 2.0;
            self.perform_inverse_search(page_index, center_x, center_y, window, cx);
        }
    }

    fn perform_inverse_search(
        &mut self,
        page_index: usize,
        pdf_x: f32,
        pdf_y: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let pdf_path = self.pdf_path.clone();
        let page_number = page_index + 1;

        cx.spawn_in(window, async move |_this, cx| {
            let result = cx
                .background_spawn(async move {
                    run_synctex_inverse(page_number, pdf_x, pdf_y, &pdf_path)
                })
                .await;

            match result {
                Ok(Some(inverse_result)) => {
                    open_tex_at_location(inverse_result, cx).await;
                }
                Ok(None) => {
                    log::info!("SyncTeX inverse search returned no results");
                }
                Err(error) => {
                    log::error!("SyncTeX inverse search failed: {:?}", error);
                }
            }
        })
        .detach();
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

    pub fn toggle(
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let existing_viewer: Option<Entity<PdfViewerView>> = workspace
            .items_of_type::<PdfViewerView>(cx)
            .next();

        if let Some(viewer) = existing_viewer {
            let item_id = viewer.entity_id();
            if let Some(pane) = workspace.pane_for_item_id(item_id) {
                pane.update(cx, |pane, cx| {
                    pane.close_item_by_id(
                        item_id,
                        workspace::pane::SaveIntent::Skip,
                        window,
                        cx,
                    )
                    .detach_and_log_err(cx);
                });
            }
        } else if let Some(path) = find_pdf_for_active_tex(workspace, cx)
            .or_else(|| find_any_pdf_in_project(workspace, cx))
        {
            Self::open_pdf_to_the_side(workspace, path, window, cx);
        }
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

        workspace.register_action(
            move |workspace, _: &TogglePdfViewer, window, cx| {
                Self::toggle(workspace, window, cx);
            },
        );

        workspace.register_action(
            move |workspace, _: &SyncTexForwardSearch, window, cx| {
                let Some(editor_entity) = workspace.active_item_as::<Editor>(cx) else {
                    return;
                };

                let (line, column) = {
                    let editor = editor_entity.read(cx);
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    let head = editor.selections.newest_anchor().head();
                    let point = head.to_point(&snapshot);
                    (point.row + 1, point.column)
                };

                let Some(active_item) = workspace.active_item(cx) else {
                    return;
                };
                let Some(project_path) = active_item.project_path(cx) else {
                    return;
                };
                let path = project_path.path.as_ref();
                let ext = path.extension();
                if !ext.map_or(false, |e| e.eq_ignore_ascii_case("tex")) {
                    return;
                }

                let Some(worktree) = workspace
                    .project()
                    .read(cx)
                    .worktree_for_id(project_path.worktree_id, cx)
                else {
                    return;
                };
                let worktree_root = worktree.read(cx).abs_path().to_path_buf();
                let tex_abs_path = worktree_root.join(path);

                let Some(pdf_path) =
                    find_pdf_for_synctex(workspace, &tex_abs_path, &worktree_root, cx)
                else {
                    log::info!("No PDF found for SyncTeX forward search");
                    return;
                };

                let viewer = workspace
                    .items_of_type::<PdfViewerView>(cx)
                    .find(|v| v.read(cx).pdf_path() == pdf_path);

                let viewer = match viewer {
                    Some(v) => v,
                    None => {
                        let view =
                            cx.new(|cx| PdfViewerView::new(pdf_path.clone(), window, cx));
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
                            pane.add_item(
                                Box::new(view.clone()),
                                false,
                                false,
                                None,
                                window,
                                cx,
                            );
                        });
                        view
                    }
                };

                cx.spawn_in(window, async move |_this, cx| {
                    let result = cx
                        .background_spawn(async move {
                            run_synctex_forward(line, column, &tex_abs_path, &pdf_path)
                        })
                        .await;

                    match result {
                        Ok(Some(synctex_result)) => {
                            viewer
                                .update_in(cx, |view, window, cx| {
                                    view.scroll_to_synctex_result(synctex_result, window, cx);
                                })
                                .ok();
                        }
                        Ok(None) => {
                            log::info!("SyncTeX forward search returned no results");
                        }
                        Err(error) => {
                            log::error!("SyncTeX forward search failed: {:?}", error);
                        }
                    }
                })
                .detach();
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

fn find_any_pdf_in_project(workspace: &Workspace, cx: &App) -> Option<PathBuf> {
    for worktree in workspace.project().read(cx).worktrees(cx) {
        let worktree_read = worktree.read(cx);
        let abs_path = worktree_read.abs_path();

        for entry in worktree_read.files(false, 0) {
            let path = &entry.path;
            if path.extension().is_some_and(|ext| ext == "tex") {
                let full_path = abs_path.join(path.as_std_path());
                let pdf_path = full_path.with_extension("pdf");
                if pdf_path.exists() {
                    return Some(pdf_path);
                }
            }
        }
    }
    None
}

fn find_pdf_for_synctex(
    workspace: &Workspace,
    tex_abs_path: &Path,
    worktree_root: &Path,
    cx: &App,
) -> Option<PathBuf> {
    // First, check if there's already an open PDF viewer with a synctex.gz file
    for viewer in workspace.items_of_type::<PdfViewerView>(cx) {
        let viewer_pdf_path = viewer.read(cx).pdf_path().to_owned();
        let synctex_path = viewer_pdf_path.with_extension("synctex.gz");
        if synctex_path.exists() {
            return Some(viewer_pdf_path);
        }
    }

    // Try current file with .pdf extension
    let pdf_path = tex_abs_path.with_extension("pdf");
    if pdf_path.exists() {
        return Some(pdf_path);
    }

    // Scan the worktree root for .synctex.gz files (multi-file project case)
    if let Ok(entries) = std::fs::read_dir(worktree_root) {
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            let file_name = match path.file_name().and_then(|n| n.to_str()) {
                Some(name) => name.to_owned(),
                None => continue,
            };
            if let Some(stem) = file_name.strip_suffix(".synctex.gz") {
                let pdf_path = worktree_root.join(format!("{}.pdf", stem));
                if pdf_path.exists() {
                    return Some(pdf_path);
                }
            }
        }
    }

    None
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

fn extract_text_in_selection(
    path: &Path,
    start: &SelectionPoint,
    end: &SelectionPoint,
) -> Result<(String, Vec<SelectionRect>)> {
    let path_str = path
        .to_str()
        .context("PDF path contains non-UTF-8 characters")?;
    let document =
        mupdf::Document::open(path_str).context("Failed to open PDF document for text extraction")?;

    let page_count = document
        .page_count()
        .context("Failed to get page count")?;

    if page_count == 0 {
        return Ok((String::new(), Vec::new()));
    }

    let (first, last) = if start.page_index <= end.page_index {
        (start, end)
    } else {
        (end, start)
    };

    let max_page = (page_count as usize).saturating_sub(1);
    let first_page = first.page_index.min(max_page);
    let last_page = last.page_index.min(max_page);

    let mut collected_text = String::new();
    let mut selection_rects = Vec::new();

    for page_idx in first_page..=last_page {
        let page = document
            .load_page(page_idx as i32)
            .with_context(|| format!("Failed to load page {} for text extraction", page_idx))?;

        let text_page = page
            .to_text_page(mupdf::TextPageFlags::empty())
            .with_context(|| format!("Failed to create text page for page {}", page_idx))?;

        let selection_y_start = if page_idx == first_page {
            first.pdf_y
        } else {
            f32::MIN
        };
        let selection_y_end = if page_idx == last_page {
            last.pdf_y
        } else {
            f32::MAX
        };

        let (sel_x_start, sel_x_end) = if first_page == last_page {
            (first.pdf_x.min(last.pdf_x), first.pdf_x.max(last.pdf_x))
        } else if page_idx == first_page {
            (first.pdf_x, f32::MAX)
        } else if page_idx == last_page {
            (f32::MIN, last.pdf_x)
        } else {
            (f32::MIN, f32::MAX)
        };

        let mut page_text = String::new();

        for block in text_page.blocks() {
            let block_bounds = block.bounds();

            if block_bounds.y1 < selection_y_start || block_bounds.y0 > selection_y_end {
                continue;
            }

            for line in block.lines() {
                let line_bounds = line.bounds();

                if line_bounds.y1 < selection_y_start || line_bounds.y0 > selection_y_end {
                    continue;
                }

                let mut line_text = String::new();
                let mut line_has_selected_chars = false;
                let mut line_rect: Option<mupdf::Rect> = None;

                for character in line.chars() {
                    let char_value = match character.char() {
                        Some(c) => c,
                        None => continue,
                    };

                    let char_origin = character.origin();
                    let char_quad = character.quad();
                    let char_rect: mupdf::Rect = char_quad.into();

                    let char_in_y_range =
                        char_rect.y1 >= selection_y_start && char_rect.y0 <= selection_y_end;

                    let char_in_x_range = if first_page == last_page {
                        char_rect.x1 >= sel_x_start && char_rect.x0 <= sel_x_end
                    } else if page_idx == first_page {
                        // On the first page of a multi-page selection, select
                        // from the start position to the end of each line
                        char_rect.y0 > first.pdf_y
                            || (char_rect.y1 >= first.pdf_y && char_origin.x >= sel_x_start)
                    } else if page_idx == last_page {
                        // On the last page, select from the start of each line
                        // to the end position
                        char_rect.y1 < last.pdf_y
                            || (char_rect.y0 <= last.pdf_y && char_origin.x <= sel_x_end)
                    } else {
                        true
                    };

                    if char_in_y_range && char_in_x_range {
                        line_text.push(char_value);
                        line_has_selected_chars = true;
                        match &mut line_rect {
                            Some(rect) => {
                                rect.x0 = rect.x0.min(char_rect.x0);
                                rect.y0 = rect.y0.min(char_rect.y0);
                                rect.x1 = rect.x1.max(char_rect.x1);
                                rect.y1 = rect.y1.max(char_rect.y1);
                            }
                            None => {
                                line_rect = Some(char_rect);
                            }
                        }
                    }
                }

                if line_has_selected_chars {
                    if !page_text.is_empty() && !page_text.ends_with('\n') {
                        page_text.push('\n');
                    }
                    page_text.push_str(&line_text);
                    if let Some(rect) = line_rect {
                        selection_rects.push(SelectionRect {
                            page_index: page_idx,
                            rect,
                        });
                    }
                }
            }
        }

        if !page_text.is_empty() {
            if !collected_text.is_empty() {
                collected_text.push('\n');
            }
            collected_text.push_str(&page_text);
        }
    }

    Ok((collected_text, selection_rects))
}

fn build_selection_highlighted_image(
    source_image: &RenderImage,
    width: u32,
    height: u32,
    page_data: &PageSearchData,
    selection_rects: &[&SelectionRect],
    zoom_level: f32,
) -> Option<Arc<RenderImage>> {
    if selection_rects.is_empty() {
        return None;
    }

    let source_bytes = source_image.as_bytes(0)?;
    let mut image_data = source_bytes.to_vec();

    let page_bounds = &page_data.page_bounds;
    if page_bounds.x1 <= page_bounds.x0 || page_bounds.y1 <= page_bounds.y0 {
        return None;
    }

    let scale = (DEFAULT_DPI * zoom_level) / 72.0;

    // BGRA blue highlight for selection
    let (highlight_b, highlight_g, highlight_r, highlight_a) = (200u8, 120u8, 60u8, 80u8);

    for selection_rect in selection_rects {
        let rect = &selection_rect.rect;

        let px_x0 = ((rect.x0 - page_bounds.x0) * scale).round() as i32;
        let px_y0 = ((rect.y0 - page_bounds.y0) * scale).round() as i32;
        let px_x1 = ((rect.x1 - page_bounds.x0) * scale).round() as i32;
        let px_y1 = ((rect.y1 - page_bounds.y0) * scale).round() as i32;

        let px_x0 = px_x0.max(0) as u32;
        let px_y0 = px_y0.max(0) as u32;
        let px_x1 = (px_x1.max(0) as u32).min(width);
        let px_y1 = (px_y1.max(0) as u32).min(height);

        for y in px_y0..px_y1 {
            for x in px_x0..px_x1 {
                let pixel_offset = ((y * width + x) * 4) as usize;
                if pixel_offset + 3 < image_data.len() {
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

fn build_synctex_highlighted_image(
    rendered_page: &RenderedPage,
    page_data: &PageSearchData,
    highlight_rect: &mupdf::Rect,
    zoom_level: f32,
) -> Option<Arc<RenderImage>> {
    let source_image = &rendered_page.image;
    let source_bytes = source_image.as_bytes(0)?;
    let (width, height) = (rendered_page.width, rendered_page.height);

    let mut image_data = source_bytes.to_vec();

    let page_bounds = &page_data.page_bounds;
    if page_bounds.x1 <= page_bounds.x0 || page_bounds.y1 <= page_bounds.y0 {
        return None;
    }

    let scale = (DEFAULT_DPI * zoom_level) / 72.0;

    let px_x0 = ((highlight_rect.x0 - page_bounds.x0) * scale).round() as i32;
    let px_y0 = ((highlight_rect.y0 - page_bounds.y0) * scale).round() as i32;
    let px_x1 = ((highlight_rect.x1 - page_bounds.x0) * scale).round() as i32;
    let px_y1 = ((highlight_rect.y1 - page_bounds.y0) * scale).round() as i32;

    let px_x0 = px_x0.max(0) as u32;
    let px_y0 = px_y0.max(0) as u32;
    let px_x1 = (px_x1.max(0) as u32).min(width);
    let px_y1 = (px_y1.max(0) as u32).min(height);

    // Orange highlight in BGRA format for SyncTeX forward search
    let (highlight_b, highlight_g, highlight_r, highlight_a) = (0u8, 140u8, 255u8, 100u8);

    for y in px_y0..px_y1 {
        for x in px_x0..px_x1 {
            let pixel_offset = ((y * width + x) * 4) as usize;
            if pixel_offset + 3 < image_data.len() {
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

    let highlighted = RgbaImage::from_raw(width, height, image_data)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(
        highlighted,
    )])))
}

fn run_synctex_forward(
    line: u32,
    column: u32,
    tex_path: &Path,
    pdf_path: &Path,
) -> Result<Option<SyncTexResult>> {
    let tex_path_str = tex_path
        .to_str()
        .context("TeX path contains non-UTF-8 characters")?;
    let pdf_path_str = pdf_path
        .to_str()
        .context("PDF path contains non-UTF-8 characters")?;

    let input_spec = format!("{}:{}:{}", line, column, tex_path_str);

    let output = Command::new("synctex")
        .args(["view", "-i", &input_spec, "-o", pdf_path_str])
        .output();

    let output = match output {
        Ok(output) => output,
        Err(error) => {
            if error.kind() == std::io::ErrorKind::NotFound {
                log::warn!("synctex command not found; install a TeX distribution to enable forward search");
                return Ok(None);
            }
            return Err(error).context("Failed to run synctex command");
        }
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_synctex_output(&stdout)
}

fn parse_synctex_output(output: &str) -> Result<Option<SyncTexResult>> {
    let mut page = None;
    let mut x = None;
    let mut y = None;
    let mut h = None;
    let mut v = None;
    let mut width = None;
    let mut height = None;

    for line in output.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("Page:") {
            page = value.trim().parse::<usize>().ok();
        } else if let Some(value) = line.strip_prefix("x:") {
            x = value.trim().parse::<f32>().ok();
        } else if let Some(value) = line.strip_prefix("y:") {
            y = value.trim().parse::<f32>().ok();
        } else if let Some(value) = line.strip_prefix("h:") {
            h = value.trim().parse::<f32>().ok();
        } else if let Some(value) = line.strip_prefix("v:") {
            v = value.trim().parse::<f32>().ok();
        } else if let Some(value) = line.strip_prefix("W:") {
            width = value.trim().parse::<f32>().ok();
        } else if let Some(value) = line.strip_prefix("H:") {
            height = value.trim().parse::<f32>().ok();
        }
    }

    // Prefer h/v coordinates over x/y when both are present
    let final_x = h.or(x);
    let final_y = v.or(y);

    match (page, final_x, final_y) {
        (Some(page), Some(x), Some(y)) => Ok(Some(SyncTexResult {
            page,
            x,
            y,
            width: width.unwrap_or(0.0),
            height: height.unwrap_or(10.0),
        })),
        _ => Ok(None),
    }
}

fn run_synctex_inverse(
    page: usize,
    x: f32,
    y: f32,
    pdf_path: &Path,
) -> Result<Option<SyncTexInverseResult>> {
    let pdf_path_str = pdf_path
        .to_str()
        .context("PDF path contains non-UTF-8 characters")?;

    let output_spec = format!("{}:{}:{}:{}", page, x, y, pdf_path_str);

    let output = Command::new("synctex")
        .args(["edit", "-o", &output_spec])
        .output();

    let output = match output {
        Ok(output) => output,
        Err(error) => {
            if error.kind() == std::io::ErrorKind::NotFound {
                log::warn!(
                    "synctex command not found; install a TeX distribution to enable inverse search"
                );
                return Ok(None);
            }
            return Err(error).context("Failed to run synctex command");
        }
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_synctex_inverse_output(&stdout, pdf_path)
}

fn parse_synctex_inverse_output(
    output: &str,
    pdf_path: &Path,
) -> Result<Option<SyncTexInverseResult>> {
    let mut input: Option<String> = None;
    let mut line: Option<u32> = None;
    let mut column: Option<u32> = None;

    for text_line in output.lines() {
        let text_line = text_line.trim();
        if let Some(value) = text_line.strip_prefix("Input:") {
            input = Some(value.trim().to_string());
        } else if let Some(value) = text_line.strip_prefix("Line:") {
            line = value.trim().parse::<u32>().ok();
        } else if let Some(value) = text_line.strip_prefix("Column:") {
            column = value.trim().parse::<u32>().ok();
        }
    }

    match (input, line) {
        (Some(input_path), Some(line)) => {
            let resolved_path = if Path::new(&input_path).is_absolute() {
                PathBuf::from(&input_path)
            } else if let Some(pdf_dir) = pdf_path.parent() {
                pdf_dir.join(&input_path)
            } else {
                PathBuf::from(&input_path)
            };

            Ok(Some(SyncTexInverseResult {
                input: resolved_path,
                line,
                column: column.unwrap_or(0),
            }))
        }
        _ => Ok(None),
    }
}

struct SyncTexGutterHighlight;

async fn open_tex_at_location(
    inverse_result: SyncTexInverseResult,
    cx: &mut gpui::AsyncWindowContext,
) {
    let tex_path = inverse_result.input.clone();
    let line = inverse_result.line;
    let column = inverse_result.column;

    let open_task = cx
        .update(|window, cx| {
            let workspace = window.root::<Workspace>()??;
            Some(workspace.update(cx, |workspace, cx| {
                workspace.open_abs_path(
                    tex_path,
                    workspace::OpenOptions::default(),
                    window,
                    cx,
                )
            }))
        })
        .ok()
        .flatten();

    let Some(open_task) = open_task else {
        log::warn!("Could not find workspace for inverse search");
        return;
    };

    let item = match open_task.await {
        Ok(item) => item,
        Err(error) => {
            log::error!("Failed to open .tex file for inverse search: {:?}", error);
            return;
        }
    };

    let Some(editor) = item.downcast::<Editor>() else {
        log::warn!("Opened item is not an editor");
        return;
    };

    editor
        .update_in(cx, |editor, window, cx| {
            let row = line.saturating_sub(1);
            let point = text::Point::new(row, column);
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let anchor = snapshot.anchor_before(point);

            editor.change_selections(
                editor::SelectionEffects::default(),
                window,
                cx,
                |selections| {
                    selections.select_ranges(vec![anchor..anchor]);
                },
            );

            let start_anchor = snapshot.anchor_before(text::Point::new(row, 0));
            let end_anchor = snapshot.anchor_before(text::Point::new(row + 1, 0));

            editor.highlight_rows::<SyncTexGutterHighlight>(
                start_anchor..end_anchor,
                gpui::hsla(0.15, 0.8, 0.5, 0.3),
                editor::RowHighlightOptions {
                    autoscroll: false,
                    include_gutter: true,
                },
                cx,
            );

            editor.request_autoscroll(
                editor::scroll::Autoscroll::center().for_anchor(anchor),
                cx,
            );
        })
        .ok();

    cx.background_executor()
        .timer(Duration::from_secs(3))
        .await;

    editor
        .update_in(cx, |editor, _window, cx| {
            editor.clear_row_highlights::<SyncTexGutterHighlight>();
            cx.notify();
        })
        .ok();
}

impl Render for PdfViewerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page_label = self.current_page_label();
        let zoom_pct = (self.zoom_level * 100.0) as u32;
        let zoom_label = format!("{}%", zoom_pct);
        let page_image_bounds = self.page_image_bounds.clone();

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
            .on_action(cx.listener(Self::copy_from_pdf))
            .on_action(cx.listener(Self::synctex_inverse_search))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(Self::handle_mouse_down),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(Self::handle_mouse_down),
            )
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(Self::handle_mouse_up),
            )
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
                                cx.processor(move |this, page_idx, _window, _cx| {
                                    let page_image = this
                                        .synctex_highlight
                                        .as_ref()
                                        .filter(|h| h.page_index == page_idx)
                                        .and_then(|h| h.highlighted_page.clone())
                                        .or_else(|| {
                                            this.selection_highlighted_pages
                                                .get(page_idx)
                                                .cloned()
                                                .flatten()
                                        })
                                        .or_else(|| {
                                            this.highlighted_pages
                                                .get(page_idx)
                                                .cloned()
                                                .flatten()
                                        })
                                        .or_else(|| {
                                            this.rendered_pages
                                                .get(page_idx)
                                                .and_then(|p| p.as_ref())
                                                .map(|p| p.image.clone())
                                        });

                                    if let Some(image) = page_image {
                                        let bounds_tracker = page_image_bounds.clone();
                                        div()
                                            .flex()
                                            .justify_center()
                                            .py_1()
                                            .child(
                                                div()
                                                    .relative()
                                                    .child(
                                                        img(image).max_w_full().id(
                                                            SharedString::from(format!(
                                                                "pdf-page-{}",
                                                                page_idx
                                                            )),
                                                        ),
                                                    )
                                                    .child(
                                                        canvas(
                                                            move |bounds, _window, _cx| {
                                                                bounds_tracker
                                                                    .borrow_mut()
                                                                    .insert(page_idx, bounds);
                                                            },
                                                            |_bounds, _state, _window, _cx| {},
                                                        )
                                                        .size_full()
                                                        .absolute(),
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
                                                Label::new("Loading...").color(Color::Muted),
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
            .children(self.context_menu.as_ref().map(|(menu, position, _)| {
                deferred(
                    anchored()
                        .position(*position)
                        .anchor(Corner::TopLeft)
                        .child(menu.clone()),
                )
                .with_priority(3)
            }))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn test_parse_synctex_output_basic() {
        let output = "\
SyncTeX result:
Output:/path/to/doc.pdf
Page:1
x:72.0
y:650.0
h:133.768
v:654.413
W:343.711
H:9.963
before:
offset:0
middle:
after:";

        let result = parse_synctex_output(output).unwrap().unwrap();
        assert_eq!(result.page, 1);
        assert!((result.x - 133.768).abs() < 0.001);
        assert!((result.y - 654.413).abs() < 0.001);
        assert!((result.width - 343.711).abs() < 0.001);
        assert!((result.height - 9.963).abs() < 0.001);
    }

    #[test]
    fn test_parse_synctex_output_xy_fallback() {
        let output = "\
Page:2
x:100.5
y:200.3";

        let result = parse_synctex_output(output).unwrap().unwrap();
        assert_eq!(result.page, 2);
        assert!((result.x - 100.5).abs() < 0.001);
        assert!((result.y - 200.3).abs() < 0.001);
    }

    #[test]
    fn test_parse_synctex_output_hv_preferred_over_xy() {
        let output = "\
Page:1
x:10.0
y:20.0
h:30.0
v:40.0
W:50.0
H:60.0";

        let result = parse_synctex_output(output).unwrap().unwrap();
        assert_eq!(result.page, 1);
        assert!((result.x - 30.0).abs() < 0.001);
        assert!((result.y - 40.0).abs() < 0.001);
        assert!((result.width - 50.0).abs() < 0.001);
        assert!((result.height - 60.0).abs() < 0.001);
    }

    #[test]
    fn test_parse_synctex_output_empty() {
        let result = parse_synctex_output("").unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_synctex_output_missing_page() {
        let output = "\
x:72.0
y:650.0
h:133.768
v:654.413";

        let result = parse_synctex_output(output).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_synctex_output_default_dimensions() {
        let output = "\
Page:3
h:100.0
v:200.0";

        let result = parse_synctex_output(output).unwrap().unwrap();
        assert_eq!(result.page, 3);
        assert!((result.x - 100.0).abs() < 0.001);
        assert!((result.y - 200.0).abs() < 0.001);
        assert!((result.width - 0.0).abs() < 0.001);
        assert!((result.height - 10.0).abs() < 0.001);
    }

    #[test]
    fn test_parse_synctex_inverse_basic() {
        let output = "\
SyncTeX result:
Output:/home/user/doc.pdf
Input:/home/user/chapter1.tex
Line:42
Column:5
Offset:0
Context:";

        let pdf_path = Path::new("/home/user/doc.pdf");
        let result = parse_synctex_inverse_output(output, pdf_path)
            .unwrap()
            .unwrap();
        assert_eq!(result.input, PathBuf::from("/home/user/chapter1.tex"));
        assert_eq!(result.line, 42);
        assert_eq!(result.column, 5);
    }

    #[test]
    fn test_parse_synctex_inverse_relative_path() {
        let output = "\
Input:src/chapter1.tex
Line:10
Column:3";

        let pdf_path = Path::new("/home/user/project/output/doc.pdf");
        let result = parse_synctex_inverse_output(output, pdf_path)
            .unwrap()
            .unwrap();
        assert_eq!(
            result.input,
            PathBuf::from("/home/user/project/output/src/chapter1.tex")
        );
        assert_eq!(result.line, 10);
        assert_eq!(result.column, 3);
    }

    #[test]
    fn test_parse_synctex_inverse_absolute_path() {
        let output = "\
Input:/absolute/path/to/main.tex
Line:100
Column:0";

        let pdf_path = Path::new("/different/dir/doc.pdf");
        let result = parse_synctex_inverse_output(output, pdf_path)
            .unwrap()
            .unwrap();
        assert_eq!(
            result.input,
            PathBuf::from("/absolute/path/to/main.tex")
        );
        assert_eq!(result.line, 100);
        assert_eq!(result.column, 0);
    }

    #[test]
    fn test_parse_synctex_inverse_empty() {
        let pdf_path = Path::new("/home/user/doc.pdf");
        let result = parse_synctex_inverse_output("", pdf_path).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_synctex_inverse_missing_line() {
        let output = "\
Input:/home/user/chapter1.tex
Column:5";

        let pdf_path = Path::new("/home/user/doc.pdf");
        let result = parse_synctex_inverse_output(output, pdf_path).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_synctex_inverse_default_column() {
        let output = "\
Input:/home/user/main.tex
Line:7";

        let pdf_path = Path::new("/home/user/doc.pdf");
        let result = parse_synctex_inverse_output(output, pdf_path)
            .unwrap()
            .unwrap();
        assert_eq!(result.input, PathBuf::from("/home/user/main.tex"));
        assert_eq!(result.line, 7);
        assert_eq!(result.column, 0);
    }
}
