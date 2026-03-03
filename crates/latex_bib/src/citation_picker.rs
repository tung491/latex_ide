use crate::bib_index::BibIndex;
use crate::bib_parser::BibEntry;
use editor::Editor;
use fuzzy::{StringMatch, StringMatchCandidate};
use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Render, Task, WeakEntity, Window, prelude::*,
};
use picker::{Picker, PickerDelegate};
use std::sync::{
    Arc,
    atomic::{self, AtomicBool},
};
use ui::{ListItem, ListItemSpacing, prelude::*};
use util::ResultExt as _;
use workspace::{ModalView, Workspace};

pub struct CitationPicker {
    picker: Entity<Picker<CitationPickerDelegate>>,
}

impl ModalView for CitationPicker {}

impl EventEmitter<DismissEvent> for CitationPicker {}

impl Focusable for CitationPicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl Render for CitationPicker {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().w(rems(34.)).child(self.picker.clone())
    }
}

impl CitationPicker {
    pub fn new(
        delegate: CitationPickerDelegate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let picker = cx.new(|cx| Picker::uniform_list(delegate, window, cx));
        Self { picker }
    }
}

pub struct CitationPickerDelegate {
    picker: WeakEntity<CitationPicker>,
    bib_index: Entity<BibIndex>,
    editor: WeakEntity<Editor>,
    all_entries: Vec<BibEntry>,
    matches: Vec<StringMatch>,
    selected_index: usize,
    cancel_flag: Arc<AtomicBool>,
}

impl CitationPickerDelegate {
    pub fn new(
        picker: WeakEntity<CitationPicker>,
        _workspace: WeakEntity<Workspace>,
        bib_index: Entity<BibIndex>,
        editor: WeakEntity<Editor>,
        cx: &App,
    ) -> Self {
        let all_entries = bib_index.read(cx).entries().to_vec();
        let matches = all_entries
            .iter()
            .enumerate()
            .map(|(index, entry)| StringMatch {
                candidate_id: index,
                score: 0.,
                positions: Vec::new(),
                string: entry.search_text(),
            })
            .collect();

        Self {
            picker,
            bib_index,
            editor,
            all_entries,
            matches,
            selected_index: 0,
            cancel_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    fn entry_for_match(&self, string_match: &StringMatch) -> Option<&BibEntry> {
        self.all_entries.get(string_match.candidate_id)
    }
}

impl PickerDelegate for CitationPickerDelegate {
    type ListItem = ListItem;

    fn placeholder_text(&self, _window: &mut Window, _cx: &mut App) -> Arc<str> {
        "Search citations (key, author, title)...".into()
    }

    fn match_count(&self) -> usize {
        self.matches.len()
    }

    fn selected_index(&self) -> usize {
        self.selected_index
    }

    fn set_selected_index(
        &mut self,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        self.selected_index = index;
        cx.notify();
    }

    fn update_matches(
        &mut self,
        query: String,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        self.all_entries = self.bib_index.read(cx).entries().to_vec();

        let candidates: Vec<StringMatchCandidate> = self
            .all_entries
            .iter()
            .enumerate()
            .map(|(index, entry)| StringMatchCandidate::new(index, &entry.search_text()))
            .collect();

        self.cancel_flag.store(true, atomic::Ordering::Release);
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_flag = self.cancel_flag.clone();

        cx.spawn_in(window, async move |picker, cx| {
            let matches = if query.is_empty() {
                candidates
                    .iter()
                    .enumerate()
                    .map(|(index, candidate)| StringMatch {
                        candidate_id: index,
                        score: 0.,
                        positions: Vec::new(),
                        string: candidate.string.clone(),
                    })
                    .collect()
            } else {
                fuzzy::match_strings(
                    &candidates,
                    &query,
                    true,
                    false,
                    100,
                    &cancel_flag,
                    cx.background_executor().clone(),
                )
                .await
            };

            picker
                .update(cx, |picker, cx| {
                    picker.delegate.matches = matches;
                    picker.delegate.selected_index = 0;
                    cx.notify();
                })
                .log_err();
        })
    }

    fn confirm(
        &mut self,
        _secondary: bool,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        if let Some(string_match) = self.matches.get(self.selected_index) {
            if let Some(entry) = self.entry_for_match(string_match) {
                let citation_key = entry.citation_key.clone();
                if let Some(editor) = self.editor.upgrade() {
                    editor.update(cx, |editor, cx| {
                        editor.insert(&citation_key, window, cx);
                    });
                }
            }
        }

        self.picker
            .update(cx, |_, cx| cx.emit(DismissEvent))
            .log_err();
    }

    fn dismissed(&mut self, _window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.picker
            .update(cx, |_, cx| cx.emit(DismissEvent))
            .log_err();
    }

    fn render_match(
        &self,
        index: usize,
        selected: bool,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        let string_match = self.matches.get(index)?;
        let entry = self.entry_for_match(string_match)?;

        let citation_key = &entry.citation_key;
        let summary = entry.display_summary();

        Some(
            ListItem::new(index)
                .spacing(ListItemSpacing::Sparse)
                .inset(true)
                .toggle_state(selected)
                .child(
                    v_flex()
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    ui::Label::new(citation_key.clone())
                                        .weight(gpui::FontWeight::BOLD),
                                )
                                .child(
                                    ui::Label::new(entry.entry_type.clone())
                                        .color(ui::Color::Muted)
                                        .size(ui::LabelSize::Small),
                                ),
                        )
                        .child(
                            ui::Label::new(summary)
                                .color(ui::Color::Muted)
                                .size(ui::LabelSize::Small),
                        ),
                ),
        )
    }
}
