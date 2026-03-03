use crate::bib_index::{BibIndex, BibIndexEvent};
use crate::bib_parser::{self, BibEntry};
use collections::HashMap;
use futures::AsyncReadExt as _;
use gpui::{App, AppContext as _, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Task};
use http_client::{AsyncBody, HttpRequestExt as _, RedirectPolicy};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use std::sync::Arc;
use ui::prelude::*;
use util::ResultExt as _;
use workspace::dock::{DockPosition, Panel, PanelEvent};

#[derive(Debug, Clone, PartialEq)]
enum InputMode {
    None,
    Doi,
    Arxiv,
    Search,
    ConfirmDelete(usize),
}

#[derive(Debug, Clone, PartialEq)]
enum PanelStatus {
    Idle,
    Loading(String),
    Error(String),
    Success(String),
}

#[derive(Debug, Clone)]
struct SearchResult {
    title: String,
    authors: String,
    year: String,
    doi: Option<String>,
    arxiv_id: Option<String>,
}

pub struct ReferenceManagerPanel {
    bib_index: Entity<BibIndex>,
    focus_handle: FocusHandle,
    width: Option<Pixels>,
    input_mode: InputMode,
    input_text: String,
    status: PanelStatus,
    search_results: Vec<SearchResult>,
    selected_search_index: Option<usize>,
    expanded_entry: Option<usize>,
    editing_fields: Option<EditingState>,
    _subscriptions: Vec<gpui::Subscription>,
    _fetch_task: Option<Task<()>>,
}

#[derive(Debug, Clone)]
struct EditingState {
    entry_index: usize,
    fields: HashMap<String, String>,
}

impl ReferenceManagerPanel {
    pub fn new(bib_index: Entity<BibIndex>, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();

        let subscription =
            cx.subscribe(
                &bib_index,
                |_this, _, event: &BibIndexEvent, cx| match event {
                    BibIndexEvent::Updated => {
                        cx.notify();
                    }
                },
            );

        Self {
            bib_index,
            focus_handle,
            width: None,
            input_mode: InputMode::None,
            input_text: String::new(),
            status: PanelStatus::Idle,
            search_results: Vec::new(),
            selected_search_index: None,
            expanded_entry: None,
            editing_fields: None,
            _subscriptions: vec![subscription],
            _fetch_task: None,
        }
    }

    fn start_doi_input(&mut self, cx: &mut Context<Self>) {
        self.input_mode = InputMode::Doi;
        self.input_text.clear();
        self.status = PanelStatus::Idle;
        cx.notify();
    }

    fn start_arxiv_input(&mut self, cx: &mut Context<Self>) {
        self.input_mode = InputMode::Arxiv;
        self.input_text.clear();
        self.status = PanelStatus::Idle;
        cx.notify();
    }

    fn start_search(&mut self, cx: &mut Context<Self>) {
        self.input_mode = InputMode::Search;
        self.input_text.clear();
        self.search_results.clear();
        self.selected_search_index = None;
        self.status = PanelStatus::Idle;
        cx.notify();
    }

    fn cancel_input(&mut self, cx: &mut Context<Self>) {
        self.input_mode = InputMode::None;
        self.input_text.clear();
        self.status = PanelStatus::Idle;
        self.search_results.clear();
        self.selected_search_index = None;
        cx.notify();
    }

    fn confirm_delete(&mut self, index: usize, cx: &mut Context<Self>) {
        self.input_mode = InputMode::ConfirmDelete(index);
        cx.notify();
    }

    fn submit_input(&mut self, cx: &mut Context<Self>) {
        let text = self.input_text.trim().to_string();
        if text.is_empty() {
            return;
        }

        match self.input_mode.clone() {
            InputMode::Doi => self.fetch_by_doi(text, cx),
            InputMode::Arxiv => self.fetch_by_arxiv(text, cx),
            InputMode::Search => self.search_semantic_scholar(text, cx),
            InputMode::ConfirmDelete(index) => {
                self.delete_entry(index, cx);
            }
            InputMode::None => {}
        }
    }

    fn fetch_by_doi(&mut self, doi: String, cx: &mut Context<Self>) {
        let doi_cleaned = doi
            .trim()
            .trim_start_matches("https://doi.org/")
            .trim_start_matches("http://doi.org/")
            .to_string();

        if self.bib_index.read(cx).has_doi(&doi_cleaned) {
            self.status = PanelStatus::Error(format!(
                "Duplicate: an entry with DOI {} already exists",
                doi_cleaned
            ));
            cx.notify();
            return;
        }

        self.status =
            PanelStatus::Loading(format!("Fetching metadata for DOI: {}...", doi_cleaned));
        cx.notify();

        let http_client = cx.http_client();
        let bib_index = self.bib_index.clone();
        let url = format!("https://doi.org/{}", doi_cleaned);

        self._fetch_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn({
                    let http_client = http_client.clone();
                    let url = url.clone();
                    async move { fetch_bibtex_from_doi(&http_client, &url).await }
                })
                .await;

            this.update(cx, |this, cx| match result {
                Ok(bibtex) => {
                    let entries = bib_parser::parse_bib_file(&bibtex);
                    if let Some(entry) = entries.first() {
                        if bib_index.read(cx).has_citation_key(&entry.citation_key) {
                            this.status = PanelStatus::Error(format!(
                                "Duplicate: citation key '{}' already exists",
                                entry.citation_key
                            ));
                        } else {
                            match append_entry_to_bib_file(&bib_index, &bibtex, cx) {
                                Ok(()) => {
                                    this.status = PanelStatus::Success(format!(
                                        "Added entry: {}",
                                        entry.citation_key
                                    ));
                                    this.input_mode = InputMode::None;
                                    this.input_text.clear();
                                }
                                Err(err) => {
                                    this.status = PanelStatus::Error(format!(
                                        "Failed to write .bib file: {}",
                                        err
                                    ));
                                }
                            }
                        }
                    } else {
                        this.status =
                            PanelStatus::Error("No valid BibTeX entry in response".to_string());
                    }
                    cx.notify();
                }
                Err(err) => {
                    this.status =
                        PanelStatus::Error(format!("Failed to fetch DOI metadata: {}", err));
                    cx.notify();
                }
            })
            .log_err();
        }));
    }

    fn fetch_by_arxiv(&mut self, arxiv_id: String, cx: &mut Context<Self>) {
        let id_cleaned = arxiv_id
            .trim()
            .trim_start_matches("https://arxiv.org/abs/")
            .trim_start_matches("http://arxiv.org/abs/")
            .trim_start_matches("arXiv:")
            .to_string();

        self.status =
            PanelStatus::Loading(format!("Fetching metadata for arXiv: {}...", id_cleaned));
        cx.notify();

        let http_client = cx.http_client();
        let bib_index = self.bib_index.clone();

        self._fetch_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn({
                    let http_client = http_client.clone();
                    let id_cleaned = id_cleaned.clone();
                    async move { fetch_bibtex_from_arxiv(&http_client, &id_cleaned).await }
                })
                .await;

            this.update(cx, |this, cx| match result {
                Ok(bibtex) => {
                    let entries = bib_parser::parse_bib_file(&bibtex);
                    if let Some(entry) = entries.first() {
                        if bib_index.read(cx).has_citation_key(&entry.citation_key) {
                            this.status = PanelStatus::Error(format!(
                                "Duplicate: citation key '{}' already exists",
                                entry.citation_key
                            ));
                        } else {
                            match append_entry_to_bib_file(&bib_index, &bibtex, cx) {
                                Ok(()) => {
                                    this.status = PanelStatus::Success(format!(
                                        "Added entry: {}",
                                        entry.citation_key
                                    ));
                                    this.input_mode = InputMode::None;
                                    this.input_text.clear();
                                }
                                Err(err) => {
                                    this.status = PanelStatus::Error(format!(
                                        "Failed to write .bib file: {}",
                                        err
                                    ));
                                }
                            }
                        }
                    } else {
                        this.status =
                            PanelStatus::Error("No valid BibTeX entry in response".to_string());
                    }
                    cx.notify();
                }
                Err(err) => {
                    this.status =
                        PanelStatus::Error(format!("Failed to fetch arXiv metadata: {}", err));
                    cx.notify();
                }
            })
            .log_err();
        }));
    }

    fn search_semantic_scholar(&mut self, query: String, cx: &mut Context<Self>) {
        self.status = PanelStatus::Loading(format!("Searching for: {}...", query));
        cx.notify();

        let http_client = cx.http_client();

        self._fetch_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn({
                    let http_client = http_client.clone();
                    let query = query.clone();
                    async move { search_semantic_scholar_api(&http_client, &query).await }
                })
                .await;

            this.update(cx, |this, cx| match result {
                Ok(results) => {
                    if results.is_empty() {
                        this.status = PanelStatus::Error("No results found".to_string());
                    } else {
                        this.status =
                            PanelStatus::Success(format!("Found {} results", results.len()));
                    }
                    this.search_results = results;
                    this.selected_search_index = if this.search_results.is_empty() {
                        None
                    } else {
                        Some(0)
                    };
                    cx.notify();
                }
                Err(err) => {
                    this.status = PanelStatus::Error(format!("Search failed: {}", err));
                    cx.notify();
                }
            })
            .log_err();
        }));
    }

    fn import_search_result(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(result) = self.search_results.get(index).cloned() else {
            return;
        };

        if let Some(doi) = &result.doi {
            if self.bib_index.read(cx).has_doi(doi) {
                self.status = PanelStatus::Error(format!(
                    "Duplicate: an entry with DOI {} already exists",
                    doi
                ));
                cx.notify();
                return;
            }
            self.fetch_by_doi(doi.clone(), cx);
        } else {
            let bibtex = generate_bibtex_from_search_result(&result);
            let entries = bib_parser::parse_bib_file(&bibtex);
            if let Some(entry) = entries.first() {
                if self
                    .bib_index
                    .read(cx)
                    .has_citation_key(&entry.citation_key)
                {
                    self.status = PanelStatus::Error(format!(
                        "Duplicate: citation key '{}' already exists",
                        entry.citation_key
                    ));
                    cx.notify();
                    return;
                }
            }

            match append_entry_to_bib_file(&self.bib_index, &bibtex, cx) {
                Ok(()) => {
                    self.status = PanelStatus::Success("Entry added".to_string());
                    cx.notify();
                }
                Err(err) => {
                    self.status = PanelStatus::Error(format!("Failed to write .bib file: {}", err));
                    cx.notify();
                }
            }
        }
    }

    fn toggle_expand(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.expanded_entry == Some(index) {
            self.expanded_entry = None;
            self.editing_fields = None;
        } else {
            self.expanded_entry = Some(index);
            let entries = self.bib_index.read(cx).entries().to_vec();
            if let Some(entry) = entries.get(index) {
                self.editing_fields = Some(EditingState {
                    entry_index: index,
                    fields: entry.fields.clone(),
                });
            }
        }
        cx.notify();
    }

    fn delete_entry(&mut self, index: usize, cx: &mut Context<Self>) {
        let entries = self.bib_index.read(cx).entries().to_vec();
        let Some(entry) = entries.get(index) else {
            self.input_mode = InputMode::None;
            cx.notify();
            return;
        };

        let citation_key = entry.citation_key.clone();
        let bib_paths = self.bib_index.read(cx).bib_file_paths();

        let removed = remove_entry_from_bib_files(&citation_key, &bib_paths);

        match removed {
            Ok(true) => {
                self.status = PanelStatus::Success(format!("Deleted entry: {}", citation_key));
                self.expanded_entry = None;
                self.editing_fields = None;
            }
            Ok(false) => {
                self.status =
                    PanelStatus::Error(format!("Entry '{}' not found in .bib files", citation_key));
            }
            Err(err) => {
                self.status = PanelStatus::Error(format!("Failed to delete entry: {}", err));
            }
        }
        self.input_mode = InputMode::None;
        cx.notify();
    }

    fn save_edit(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = self.editing_fields.take() else {
            return;
        };

        let entries = self.bib_index.read(cx).entries().to_vec();
        let Some(old_entry) = entries.get(editing.entry_index) else {
            return;
        };

        let new_entry = BibEntry {
            entry_type: old_entry.entry_type.clone(),
            citation_key: old_entry.citation_key.clone(),
            fields: editing.fields,
        };

        let bibtex = new_entry.to_bibtex();
        let bib_paths = self.bib_index.read(cx).bib_file_paths();

        match replace_entry_in_bib_files(&old_entry.citation_key, &bibtex, &bib_paths) {
            Ok(true) => {
                self.status =
                    PanelStatus::Success(format!("Updated entry: {}", old_entry.citation_key));
                self.expanded_entry = None;
            }
            Ok(false) => {
                self.status = PanelStatus::Error(format!(
                    "Entry '{}' not found in .bib files",
                    old_entry.citation_key
                ));
            }
            Err(err) => {
                self.status = PanelStatus::Error(format!("Failed to save edit: {}", err));
            }
        }
        cx.notify();
    }

    fn render_header(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let entry_count = self.bib_index.read(cx).entry_count();
        let border_color = cx.theme().colors().border;

        h_flex()
            .px_2()
            .py_1()
            .gap_2()
            .border_b_1()
            .border_color(border_color)
            .justify_between()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Icon::new(IconName::Library)
                            .size(IconSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new("References")
                            .size(LabelSize::Small)
                            .weight(FontWeight::BOLD),
                    )
                    .child(
                        Label::new(format!("{} entries", entry_count))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("add-doi", "DOI")
                            .style(ButtonStyle::Subtle)
                            .size(ButtonSize::Compact)
                            .on_click(cx.listener(|this, _event, _window, cx| {
                                this.start_doi_input(cx);
                            })),
                    )
                    .child(
                        Button::new("add-arxiv", "arXiv")
                            .style(ButtonStyle::Subtle)
                            .size(ButtonSize::Compact)
                            .on_click(cx.listener(|this, _event, _window, cx| {
                                this.start_arxiv_input(cx);
                            })),
                    )
                    .child(
                        Button::new("search-refs", "Search")
                            .style(ButtonStyle::Subtle)
                            .size(ButtonSize::Compact)
                            .on_click(cx.listener(|this, _event, _window, cx| {
                                this.start_search(cx);
                            })),
                    ),
            )
    }

    fn render_status(&self, cx: &Context<Self>) -> Option<Div> {
        match &self.status {
            PanelStatus::Idle => None,
            PanelStatus::Loading(msg) => Some(
                div()
                    .px_2()
                    .py_1()
                    .bg(cx.theme().colors().surface_background)
                    .child(
                        Label::new(msg.clone())
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
            ),
            PanelStatus::Error(msg) => Some(
                div()
                    .px_2()
                    .py_1()
                    .bg(cx.theme().colors().surface_background)
                    .child(
                        Label::new(msg.clone())
                            .size(LabelSize::Small)
                            .color(Color::Error),
                    ),
            ),
            PanelStatus::Success(msg) => Some(
                div()
                    .px_2()
                    .py_1()
                    .bg(cx.theme().colors().surface_background)
                    .child(
                        Label::new(msg.clone())
                            .size(LabelSize::Small)
                            .color(Color::Success),
                    ),
            ),
        }
    }

    fn render_input_area(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let (prompt, placeholder) = match &self.input_mode {
            InputMode::None => return None,
            InputMode::Doi => ("Add by DOI:", "10.1000/xyz123"),
            InputMode::Arxiv => ("Add by arXiv ID:", "2301.12345"),
            InputMode::Search => ("Search references:", "quantum computing"),
            InputMode::ConfirmDelete(index) => {
                let entries = self.bib_index.read(cx).entries().to_vec();
                let key = entries
                    .get(*index)
                    .map(|e| e.citation_key.as_str())
                    .unwrap_or("unknown");
                return Some(
                    div()
                        .px_2()
                        .py_1()
                        .border_b_1()
                        .border_color(cx.theme().colors().border)
                        .bg(cx.theme().colors().surface_background)
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    Label::new(format!(
                                        "Delete entry '{}'? This cannot be undone.",
                                        key
                                    ))
                                    .size(LabelSize::Small)
                                    .color(Color::Warning),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .child(
                                            Button::new("confirm-delete", "Delete")
                                                .style(ButtonStyle::Filled)
                                                .size(ButtonSize::Compact)
                                                .color(Color::Error)
                                                .on_click({
                                                    let delete_index = *index;
                                                    cx.listener(move |this, _event, _window, cx| {
                                                        this.delete_entry(delete_index, cx);
                                                    })
                                                }),
                                        )
                                        .child(
                                            Button::new("cancel-delete", "Cancel")
                                                .style(ButtonStyle::Subtle)
                                                .size(ButtonSize::Compact)
                                                .on_click(cx.listener(
                                                    |this, _event, _window, cx| {
                                                        this.cancel_input(cx);
                                                    },
                                                )),
                                        ),
                                ),
                        ),
                );
            }
        };

        let input_text = self.input_text.clone();
        let placeholder_text = placeholder.to_string();
        let prompt_text = prompt.to_string();

        Some(
            div()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(cx.theme().colors().border)
                .bg(cx.theme().colors().surface_background)
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            Label::new(prompt_text)
                                .size(LabelSize::Small)
                                .weight(FontWeight::BOLD),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_grow()
                                        .px_1()
                                        .py_px()
                                        .border_1()
                                        .border_color(cx.theme().colors().border)
                                        .rounded_sm()
                                        .child(
                                            Label::new(if input_text.is_empty() {
                                                placeholder_text
                                            } else {
                                                input_text
                                            })
                                            .size(LabelSize::Small)
                                            .color(
                                                if self.input_text.is_empty() {
                                                    Color::Muted
                                                } else {
                                                    Color::Default
                                                },
                                            ),
                                        ),
                                )
                                .child(
                                    Button::new("submit-input", "Go")
                                        .style(ButtonStyle::Filled)
                                        .size(ButtonSize::Compact)
                                        .on_click(cx.listener(|this, _event, _window, cx| {
                                            this.submit_input(cx);
                                        })),
                                )
                                .child(
                                    Button::new("cancel-input", "Cancel")
                                        .style(ButtonStyle::Subtle)
                                        .size(ButtonSize::Compact)
                                        .on_click(cx.listener(|this, _event, _window, cx| {
                                            this.cancel_input(cx);
                                        })),
                                ),
                        ),
                ),
        )
    }

    fn render_search_results(&mut self, cx: &mut Context<Self>) -> Option<gpui::Stateful<Div>> {
        if self.search_results.is_empty() || self.input_mode != InputMode::Search {
            return None;
        }

        let mut result_elements: Vec<Div> = Vec::new();

        for (index, result) in self.search_results.iter().enumerate() {
            let title = result.title.clone();
            let authors = result.authors.clone();
            let year = result.year.clone();
            let has_doi = result.doi.is_some();
            let is_selected = self.selected_search_index == Some(index);

            let mut row = div()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(cx.theme().colors().border)
                .when(is_selected, |this| {
                    this.bg(cx.theme().colors().element_selected)
                })
                .child(
                    v_flex()
                        .gap_px()
                        .child(
                            Label::new(title)
                                .size(LabelSize::Small)
                                .weight(FontWeight::BOLD),
                        )
                        .child(
                            h_flex().gap_2().child(
                                Label::new(format!("{} ({})", authors, year))
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            ),
                        ),
                );

            row = row.child(
                h_flex().mt_1().child(
                    Button::new(
                        ElementId::Name(format!("import-{}", index).into()),
                        if has_doi {
                            "Import (via DOI)"
                        } else {
                            "Import"
                        },
                    )
                    .style(ButtonStyle::Filled)
                    .size(ButtonSize::Compact)
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.import_search_result(index, cx);
                    })),
                ),
            );

            result_elements.push(row);
        }

        Some(
            div()
                .id("search-results")
                .overflow_y_scroll()
                .max_h(px(200.0))
                .children(result_elements),
        )
    }

    fn render_entry_list(&mut self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let entries = self.bib_index.read(cx).entries().to_vec();
        let border_color = cx.theme().colors().border;

        let mut entry_elements: Vec<Div> = Vec::new();

        for (index, entry) in entries.iter().enumerate() {
            let is_expanded = self.expanded_entry == Some(index);
            let citation_key = entry.citation_key.clone();
            let title = entry.title().unwrap_or("Untitled").to_string();
            let author = entry.author().unwrap_or("Unknown author").to_string();
            let year = entry.year().unwrap_or("").to_string();
            let entry_type = entry.entry_type.clone();

            let mut row = div()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(border_color)
                .cursor_pointer()
                .when(is_expanded, |this| {
                    this.bg(cx.theme().colors().element_selected)
                })
                .child(
                    v_flex()
                        .gap_px()
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Label::new(citation_key)
                                        .size(LabelSize::Small)
                                        .weight(FontWeight::BOLD),
                                )
                                .child(
                                    Label::new(entry_type)
                                        .size(LabelSize::XSmall)
                                        .color(Color::Muted),
                                )
                                .when(!year.is_empty(), |this| {
                                    this.child(
                                        Label::new(format!("({})", year))
                                            .size(LabelSize::XSmall)
                                            .color(Color::Muted),
                                    )
                                }),
                        )
                        .child(
                            Label::new(title)
                                .size(LabelSize::Small)
                                .color(Color::Default),
                        )
                        .child(
                            Label::new(author)
                                .size(LabelSize::XSmall)
                                .color(Color::Muted),
                        ),
                );

            if is_expanded {
                row = row.child(self.render_expanded_entry(index, entry, cx));
            }

            entry_elements.push(row);
        }

        if entry_elements.is_empty() {
            div()
                .id("entry-list")
                .overflow_y_scroll()
                .flex_grow()
                .child(
                    div().p_4().child(
                        Label::new(
                            "No bibliography entries found. Add .bib files to your project or use the buttons above to add entries.",
                        )
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                    ),
                )
        } else {
            div()
                .id("entry-list")
                .overflow_y_scroll()
                .flex_grow()
                .children(entry_elements)
        }
    }

    fn render_expanded_entry(
        &mut self,
        index: usize,
        entry: &BibEntry,
        cx: &mut Context<Self>,
    ) -> Div {
        let field_names = vec![
            "title",
            "author",
            "year",
            "journal",
            "booktitle",
            "publisher",
            "volume",
            "number",
            "pages",
            "doi",
            "url",
            "abstract",
        ];

        let border_color = cx.theme().colors().border;
        let mut field_rows: Vec<Div> = Vec::new();

        for field_name in field_names {
            let value = if let Some(editing) = &self.editing_fields {
                if editing.entry_index == index {
                    editing.fields.get(field_name).cloned().unwrap_or_default()
                } else {
                    entry.fields.get(field_name).cloned().unwrap_or_default()
                }
            } else {
                entry.fields.get(field_name).cloned().unwrap_or_default()
            };

            if value.is_empty()
                && self
                    .editing_fields
                    .as_ref()
                    .map_or(true, |e| e.entry_index != index)
            {
                continue;
            }

            field_rows.push(
                h_flex()
                    .gap_2()
                    .child(
                        div().w(px(70.0)).child(
                            Label::new(field_name.to_string())
                                .size(LabelSize::XSmall)
                                .color(Color::Muted)
                                .weight(FontWeight::BOLD),
                        ),
                    )
                    .child(
                        div()
                            .flex_grow()
                            .px_1()
                            .border_1()
                            .border_color(border_color)
                            .rounded_sm()
                            .child(
                                Label::new(if value.is_empty() {
                                    "(empty)".to_string()
                                } else {
                                    value
                                })
                                .size(LabelSize::XSmall)
                                .color(Color::Default),
                            ),
                    ),
            );
        }

        div()
            .mt_1()
            .pt_1()
            .border_t_1()
            .border_color(border_color)
            .child(
                v_flex().gap_1().children(field_rows).child(
                    h_flex()
                        .mt_1()
                        .gap_2()
                        .child(
                            Button::new(
                                ElementId::Name(format!("save-edit-{}", index).into()),
                                "Save",
                            )
                            .style(ButtonStyle::Filled)
                            .size(ButtonSize::Compact)
                            .on_click(cx.listener(
                                |this, _event, _window, cx| {
                                    this.save_edit(cx);
                                },
                            )),
                        )
                        .child(
                            Button::new(
                                ElementId::Name(format!("delete-entry-{}", index).into()),
                                "Delete",
                            )
                            .style(ButtonStyle::Subtle)
                            .size(ButtonSize::Compact)
                            .color(Color::Error)
                            .on_click(cx.listener(
                                move |this, _event, _window, cx| {
                                    this.confirm_delete(index, cx);
                                },
                            )),
                        )
                        .child(
                            Button::new(
                                ElementId::Name(format!("collapse-{}", index).into()),
                                "Collapse",
                            )
                            .style(ButtonStyle::Subtle)
                            .size(ButtonSize::Compact)
                            .on_click(cx.listener(
                                move |this, _event, _window, cx| {
                                    this.toggle_expand(index, cx);
                                },
                            )),
                        ),
                ),
            )
    }
}

impl Render for ReferenceManagerPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel_background = cx.theme().colors().panel_background;

        let mut panel = v_flex()
            .id("reference-manager-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(panel_background)
            .child(self.render_header(cx));

        if let Some(input) = self.render_input_area(cx) {
            panel = panel.child(input);
        }

        if let Some(status) = self.render_status(cx) {
            panel = panel.child(status);
        }

        if let Some(search_results) = self.render_search_results(cx) {
            panel = panel.child(search_results);
        }

        panel = panel.child(self.render_entry_list(cx));

        panel
            .on_action(cx.listener(
                |this, _action: &zed_actions::preview::latex::AddReferenceByDoi, _window, cx| {
                    this.start_doi_input(cx);
                },
            ))
            .on_action(cx.listener(
                |this, _action: &zed_actions::preview::latex::AddReferenceByArxiv, _window, cx| {
                    this.start_arxiv_input(cx);
                },
            ))
            .on_action(cx.listener(
                |this, _action: &zed_actions::preview::latex::SearchReferences, _window, cx| {
                    this.start_search(cx);
                },
            ))
    }
}

impl Focusable for ReferenceManagerPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for ReferenceManagerPanel {}

impl Panel for ReferenceManagerPanel {
    fn persistent_name() -> &'static str {
        "ReferenceManagerPanel"
    }

    fn panel_key() -> &'static str {
        "reference_manager"
    }

    fn position(&self, _window: &Window, _cx: &App) -> DockPosition {
        DockPosition::Right
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(
            position,
            DockPosition::Left | DockPosition::Right | DockPosition::Bottom
        )
    }

    fn set_position(
        &mut self,
        _position: DockPosition,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    fn size(&self, _window: &Window, _cx: &App) -> Pixels {
        self.width.unwrap_or(px(350.0))
    }

    fn set_size(&mut self, size: Option<Pixels>, _window: &mut Window, _cx: &mut Context<Self>) {
        self.width = size;
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::Library)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Reference Manager")
    }

    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        Box::new(zed_actions::preview::latex::ToggleReferenceManager)
    }

    fn activation_priority(&self) -> u32 {
        5
    }
}

async fn fetch_bibtex_from_doi(
    http_client: &Arc<dyn http_client::HttpClient>,
    url: &str,
) -> anyhow::Result<String> {
    let request = http_client::http::Request::builder()
        .method(http_client::Method::GET)
        .uri(url)
        .header("Accept", "application/x-bibtex")
        .follow_redirects(RedirectPolicy::FollowAll)
        .body(AsyncBody::empty())?;

    let mut response = http_client.send(request).await?;

    if !response.status().is_success() {
        anyhow::bail!("DOI lookup failed with status: {}", response.status());
    }

    let mut body = Vec::new();
    response.body_mut().read_to_end(&mut body).await?;
    let text = String::from_utf8(body)?;
    Ok(text)
}

async fn fetch_bibtex_from_arxiv(
    http_client: &Arc<dyn http_client::HttpClient>,
    arxiv_id: &str,
) -> anyhow::Result<String> {
    let url = format!("https://export.arxiv.org/api/query?id_list={}", arxiv_id);

    let request = http_client::http::Request::builder()
        .method(http_client::Method::GET)
        .uri(&url)
        .follow_redirects(RedirectPolicy::FollowAll)
        .body(AsyncBody::empty())?;

    let mut response = http_client.send(request).await?;

    if !response.status().is_success() {
        anyhow::bail!(
            "arXiv API request failed with status: {}",
            response.status()
        );
    }

    let mut body = Vec::new();
    response.body_mut().read_to_end(&mut body).await?;
    let xml = String::from_utf8(body)?;

    parse_arxiv_atom_to_bibtex(&xml, arxiv_id)
}

fn parse_arxiv_atom_to_bibtex(xml: &str, arxiv_id: &str) -> anyhow::Result<String> {
    let title = extract_xml_element(xml, "title")
        .map(|titles| titles.into_iter().last().unwrap_or_default())
        .unwrap_or_default();

    let authors = extract_xml_elements_nested(xml, "author", "name");
    let author_string = authors.join(" and ");

    let year = extract_xml_element(xml, "published")
        .and_then(|dates| dates.into_iter().next())
        .and_then(|date| date.get(..4).map(|s| s.to_string()))
        .unwrap_or_default();

    let summary = extract_xml_element(xml, "summary")
        .and_then(|summaries| summaries.into_iter().next())
        .unwrap_or_default()
        .trim()
        .to_string();

    if title.is_empty() && author_string.is_empty() {
        anyhow::bail!("Could not parse arXiv response for ID: {}", arxiv_id);
    }

    let citation_key = generate_arxiv_citation_key(&author_string, &year, arxiv_id);

    let mut bibtex = format!("@article{{{},\n", citation_key);
    bibtex.push_str(&format!("  title = {{{}}},\n", title));
    if !author_string.is_empty() {
        bibtex.push_str(&format!("  author = {{{}}},\n", author_string));
    }
    if !year.is_empty() {
        bibtex.push_str(&format!("  year = {{{}}},\n", year));
    }
    bibtex.push_str(&format!("  eprint = {{{}}},\n", arxiv_id));
    bibtex.push_str("  archiveprefix = {arXiv},\n");
    if !summary.is_empty() {
        bibtex.push_str(&format!(
            "  abstract = {{{}}},\n",
            summary.replace('{', "\\{").replace('}', "\\}")
        ));
    }
    bibtex.push('}');

    Ok(bibtex)
}

fn extract_xml_element(xml: &str, tag: &str) -> Option<Vec<String>> {
    let open_tag = format!("<{}", tag);
    let close_tag = format!("</{}>", tag);
    let mut results = Vec::new();

    let mut search_from = 0;
    while let Some(start_pos) = xml[search_from..].find(&open_tag) {
        let abs_start = search_from + start_pos;
        let after_tag = &xml[abs_start + open_tag.len()..];
        let content_start = after_tag.find('>')? + 1;
        let content = &xml[abs_start + open_tag.len() + content_start..];
        if let Some(end_pos) = content.find(&close_tag) {
            results.push(content[..end_pos].to_string());
            search_from = abs_start + open_tag.len() + content_start + end_pos + close_tag.len();
        } else {
            break;
        }
    }

    if results.is_empty() {
        None
    } else {
        Some(results)
    }
}

fn extract_xml_elements_nested(xml: &str, outer_tag: &str, inner_tag: &str) -> Vec<String> {
    let open_outer = format!("<{}", outer_tag);
    let close_outer = format!("</{}>", outer_tag);
    let mut results = Vec::new();

    let mut search_from = 0;
    while let Some(start_pos) = xml[search_from..].find(&open_outer) {
        let abs_start = search_from + start_pos;
        if let Some(end_pos) = xml[abs_start..].find(&close_outer) {
            let outer_content = &xml[abs_start..abs_start + end_pos + close_outer.len()];
            if let Some(inner_values) = extract_xml_element(outer_content, inner_tag) {
                for value in inner_values {
                    results.push(value);
                }
            }
            search_from = abs_start + end_pos + close_outer.len();
        } else {
            break;
        }
    }

    results
}

fn generate_arxiv_citation_key(authors: &str, year: &str, arxiv_id: &str) -> String {
    let first_author_last = authors
        .split(" and ")
        .next()
        .unwrap_or("")
        .split_whitespace()
        .last()
        .unwrap_or("unknown")
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>();

    if !first_author_last.is_empty() && !year.is_empty() {
        format!("{}{}", first_author_last, year)
    } else {
        format!("arxiv_{}", arxiv_id.replace('.', "_").replace('/', "_"))
    }
}

#[derive(serde::Deserialize)]
struct SemanticScholarResponse {
    data: Option<Vec<SemanticScholarPaper>>,
}

#[derive(serde::Deserialize)]
struct SemanticScholarPaper {
    title: Option<String>,
    year: Option<i32>,
    authors: Option<Vec<SemanticScholarAuthor>>,
    #[serde(rename = "externalIds")]
    external_ids: Option<SemanticScholarExternalIds>,
}

#[derive(serde::Deserialize)]
struct SemanticScholarAuthor {
    name: Option<String>,
}

#[derive(serde::Deserialize)]
struct SemanticScholarExternalIds {
    #[serde(rename = "DOI")]
    doi: Option<String>,
    #[serde(rename = "ArXiv")]
    arxiv: Option<String>,
}

// Encodes unreserved characters per RFC 3986, but preserves alphanumerics,
// '-', '_', '.', '~' and converts spaces to '+' for query parameter use.
const QUERY_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

fn url_encode_query(query: &str) -> String {
    utf8_percent_encode(query, QUERY_ENCODE_SET)
        .to_string()
        .replace("%20", "+")
}

async fn search_semantic_scholar_api(
    http_client: &Arc<dyn http_client::HttpClient>,
    query: &str,
) -> anyhow::Result<Vec<SearchResult>> {
    let encoded_query = url_encode_query(query);
    let url = format!(
        "https://api.semanticscholar.org/graph/v1/paper/search?query={}&fields=title,authors,year,externalIds&limit=10",
        encoded_query
    );

    let request = http_client::http::Request::builder()
        .method(http_client::Method::GET)
        .uri(&url)
        .follow_redirects(RedirectPolicy::FollowAll)
        .body(AsyncBody::empty())?;

    let mut response = http_client.send(request).await?;

    if !response.status().is_success() {
        anyhow::bail!(
            "Semantic Scholar search failed with status: {}",
            response.status()
        );
    }

    let mut body = Vec::new();
    response.body_mut().read_to_end(&mut body).await?;
    let text = String::from_utf8(body)?;

    let parsed: SemanticScholarResponse = serde_json::from_str(&text)?;

    let results = parsed
        .data
        .unwrap_or_default()
        .into_iter()
        .map(|paper| {
            let authors = paper
                .authors
                .unwrap_or_default()
                .into_iter()
                .filter_map(|a| a.name)
                .collect::<Vec<_>>()
                .join(", ");

            SearchResult {
                title: paper.title.unwrap_or_else(|| "Untitled".to_string()),
                authors: if authors.is_empty() {
                    "Unknown".to_string()
                } else {
                    authors
                },
                year: paper
                    .year
                    .map(|y| y.to_string())
                    .unwrap_or_else(|| "n.d.".to_string()),
                doi: paper.external_ids.as_ref().and_then(|ids| ids.doi.clone()),
                arxiv_id: paper
                    .external_ids
                    .as_ref()
                    .and_then(|ids| ids.arxiv.clone()),
            }
        })
        .collect();

    Ok(results)
}

fn generate_bibtex_from_search_result(result: &SearchResult) -> String {
    let first_author_last = result
        .authors
        .split(',')
        .next()
        .unwrap_or("")
        .split_whitespace()
        .last()
        .unwrap_or("unknown")
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>();

    let citation_key = format!("{}{}", first_author_last, result.year);
    let bib_authors = result.authors.replace(", ", " and ");

    let mut bibtex = format!("@article{{{},\n", citation_key);
    bibtex.push_str(&format!("  title = {{{}}},\n", result.title));
    bibtex.push_str(&format!("  author = {{{}}},\n", bib_authors));
    bibtex.push_str(&format!("  year = {{{}}},\n", result.year));
    if let Some(doi) = &result.doi {
        bibtex.push_str(&format!("  doi = {{{}}},\n", doi));
    }
    if let Some(arxiv) = &result.arxiv_id {
        bibtex.push_str(&format!("  eprint = {{{}}},\n", arxiv));
        bibtex.push_str("  archiveprefix = {arXiv},\n");
    }
    bibtex.push('}');
    bibtex
}

fn append_entry_to_bib_file(
    bib_index: &Entity<BibIndex>,
    bibtex: &str,
    cx: &App,
) -> anyhow::Result<()> {
    let bib_path = bib_index.read(cx).first_bib_file_path().ok_or_else(|| {
        anyhow::anyhow!("No .bib file found in project. Create a .bib file first.")
    })?;

    let existing = std::fs::read_to_string(&bib_path).unwrap_or_default();

    let separator = if existing.is_empty() || existing.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };

    let new_content = format!("{}{}{}\n", existing, separator, bibtex);
    std::fs::write(&bib_path, new_content)?;
    Ok(())
}

fn remove_entry_from_bib_files(
    citation_key: &str,
    bib_paths: &[std::path::PathBuf],
) -> anyhow::Result<bool> {
    for path in bib_paths {
        let content = std::fs::read_to_string(path)?;
        let entries = bib_parser::parse_bib_file(&content);

        if entries.iter().any(|e| e.citation_key == citation_key) {
            let new_content = remove_entry_from_content(&content, citation_key);
            std::fs::write(path, new_content)?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn remove_entry_from_content(content: &str, citation_key: &str) -> String {
    let mut result = String::new();
    let mut chars = content.chars().peekable();

    while let Some(&character) = chars.peek() {
        if character == '@' {
            let remaining: String = chars.clone().collect();

            if let Some(brace_pos) = remaining[1..].find('{') {
                let after_brace = &remaining[brace_pos + 2..];
                let key_end = after_brace
                    .find(|c: char| c == ',' || c == '}')
                    .unwrap_or(after_brace.len());
                let found_key = after_brace[..key_end].trim();

                if found_key == citation_key {
                    // Skip the @ and everything up to and including the opening brace
                    for _ in 0..=brace_pos + 1 {
                        chars.next();
                    }
                    let mut depth = 1;
                    while let Some(c) = chars.next() {
                        match c {
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    // Skip trailing whitespace/newlines
                    while let Some(&next) = chars.peek() {
                        if next == '\n' || next == '\r' {
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    continue;
                }
            }
        }

        result.push(character);
        chars.next();
    }

    result
}

fn replace_entry_in_bib_files(
    citation_key: &str,
    new_bibtex: &str,
    bib_paths: &[std::path::PathBuf],
) -> anyhow::Result<bool> {
    for path in bib_paths {
        let content = std::fs::read_to_string(path)?;
        let entries = bib_parser::parse_bib_file(&content);

        if entries.iter().any(|e| e.citation_key == citation_key) {
            let without_old = remove_entry_from_content(&content, citation_key);
            let separator = if without_old.is_empty() || without_old.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            let new_content = format!("{}{}{}\n", without_old, separator, new_bibtex);
            std::fs::write(path, new_content)?;
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_arxiv_atom_to_bibtex() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <title>Attention Is All You Need</title>
    <author><name>Ashish Vaswani</name></author>
    <author><name>Noam Shazeer</name></author>
    <published>2017-06-12T00:00:00Z</published>
    <summary>The dominant sequence transduction models...</summary>
  </entry>
</feed>"#;

        let result = parse_arxiv_atom_to_bibtex(xml, "1706.03762").expect("should parse");
        assert!(result.contains("@article{"));
        assert!(result.contains("Attention Is All You Need"));
        assert!(result.contains("Ashish Vaswani"));
        assert!(result.contains("2017"));
        assert!(result.contains("1706.03762"));
    }

    #[test]
    fn test_generate_bibtex_from_search_result() {
        let result = SearchResult {
            title: "Deep Learning".to_string(),
            authors: "Yann LeCun, Yoshua Bengio".to_string(),
            year: "2015".to_string(),
            doi: Some("10.1038/nature14539".to_string()),
            arxiv_id: None,
        };

        let bibtex = generate_bibtex_from_search_result(&result);
        assert!(bibtex.contains("@article{"));
        assert!(bibtex.contains("Deep Learning"));
        assert!(bibtex.contains("10.1038/nature14539"));
    }

    #[test]
    fn test_remove_entry_from_content() {
        let content = r#"@article{smith2020,
  title = {First Paper},
  author = {Smith},
  year = {2020}
}

@article{jones2021,
  title = {Second Paper},
  author = {Jones},
  year = {2021}
}
"#;

        let result = remove_entry_from_content(content, "smith2020");
        assert!(!result.contains("smith2020"));
        assert!(!result.contains("First Paper"));
        assert!(result.contains("jones2021"));
        assert!(result.contains("Second Paper"));
    }

    #[test]
    fn test_remove_only_entry() {
        let content = r#"@article{only2023,
  title = {Only Paper},
  author = {Only Author},
  year = {2023}
}
"#;

        let result = remove_entry_from_content(content, "only2023");
        assert!(!result.contains("only2023"));
        assert!(result.trim().is_empty() || !result.contains("Only Paper"));
    }

    #[test]
    fn test_generate_arxiv_citation_key() {
        let key =
            generate_arxiv_citation_key("Ashish Vaswani and Noam Shazeer", "2017", "1706.03762");
        assert_eq!(key, "vaswani2017");

        let key = generate_arxiv_citation_key("", "", "1706.03762");
        assert_eq!(key, "arxiv_1706_03762");
    }

    #[test]
    fn test_extract_xml_element() {
        let xml = "<title>Hello World</title>";
        let result = extract_xml_element(xml, "title");
        assert_eq!(result, Some(vec!["Hello World".to_string()]));
    }

    #[test]
    fn test_extract_xml_elements_nested() {
        let xml = r#"<author><name>Alice</name></author><author><name>Bob</name></author>"#;
        let result = extract_xml_elements_nested(xml, "author", "name");
        assert_eq!(result, vec!["Alice".to_string(), "Bob".to_string()]);
    }

    #[test]
    fn test_url_encode_query_spaces() {
        assert_eq!(url_encode_query("machine learning"), "machine+learning");
    }

    #[test]
    fn test_url_encode_query_special_characters() {
        assert_eq!(url_encode_query("a&b"), "a%26b");
        assert_eq!(url_encode_query("a#b"), "a%23b");
        assert_eq!(url_encode_query("a=b"), "a%3Db");
        assert_eq!(url_encode_query("a?b"), "a%3Fb");
        assert_eq!(url_encode_query("a+b"), "a%2Bb");
        assert_eq!(url_encode_query("100%"), "100%25");
    }

    #[test]
    fn test_url_encode_query_unicode() {
        let encoded = url_encode_query("Schr\u{00f6}dinger");
        assert!(encoded.contains("Schr"));
        assert!(encoded.contains("%C3%B6"));
        assert!(encoded.contains("dinger"));
    }

    #[test]
    fn test_url_encode_query_empty() {
        assert_eq!(url_encode_query(""), "");
    }

    #[test]
    fn test_url_encode_query_preserves_unreserved() {
        assert_eq!(
            url_encode_query("abc-def_ghi.jkl~mno"),
            "abc-def_ghi.jkl~mno"
        );
    }

    #[test]
    fn test_url_encode_query_mixed() {
        assert_eq!(
            url_encode_query("deep learning & NLP: a survey?"),
            "deep+learning+%26+NLP%3A+a+survey%3F"
        );
    }
}
