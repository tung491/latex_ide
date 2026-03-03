use anyhow::Context as _;
use editor::Editor;
use futures::AsyncReadExt as _;
use gpui::{App, AppContext as _, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Task};
use http_client::{AsyncBody, HttpRequestExt as _, RedirectPolicy};
use language::BufferEvent;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use project::Project;
use regex::Regex;
use std::sync::{Arc, LazyLock};
use ui::TintColor;
use ui::prelude::*;
use util::ResultExt as _;
use workspace::Workspace;
use workspace::dock::{DockPosition, Panel, PanelEvent};

static DOI_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:https?://(?:dx\.)?doi\.org/)?10\.\d{4,}/\S+$").expect("valid regex")
});

static ARXIV_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:https?://arxiv\.org/abs/)?(\d{4}\.\d{4,5}(?:v\d+)?)$")
        .expect("valid regex")
});

#[derive(Debug, Clone)]
enum MessageRole {
    User,
    Assistant,
}

#[derive(Debug, Clone)]
struct ChatMessage {
    role: MessageRole,
    content: String,
    actions: Vec<MessageAction>,
}

#[derive(Debug, Clone)]
enum MessageAction {
    InsertCitation {
        bibtex: String,
        citation_key: String,
    },
    InsertEquation {
        latex: String,
    },
    CopyToClipboard {
        text: String,
    },
}

#[derive(Debug, Clone)]
struct PaperInfo {
    title: String,
    authors: String,
    year: String,
    abstract_text: String,
    doi: Option<String>,
    arxiv_id: Option<String>,
    bibtex: Option<String>,
}

pub struct ResearchAssistantPanel {
    project: Entity<Project>,
    weak_workspace: gpui::WeakEntity<Workspace>,
    focus_handle: FocusHandle,
    width: Option<Pixels>,
    messages: Vec<ChatMessage>,
    input_text: String,
    is_loading: bool,
    document_context: Option<String>,
    _subscriptions: Vec<gpui::Subscription>,
    _task: Option<Task<()>>,
}

impl ResearchAssistantPanel {
    pub fn new(project: Entity<Project>, workspace: &Workspace, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();

        let mut subscriptions = Vec::new();

        let buffer_store = project.read(cx).buffer_store().clone();
        subscriptions.push(cx.subscribe(&buffer_store, |this, _, event, cx| {
            if let project::buffer_store::BufferStoreEvent::BufferAdded(buffer) = event {
                let is_tex_file = buffer
                    .read(cx)
                    .file()
                    .is_some_and(|file| file.path().extension() == Some("tex"));
                if is_tex_file {
                    this.subscribe_to_buffer(buffer, cx);
                }
            }
        }));

        let weak_workspace = workspace.weak_handle();

        let welcome_message = ChatMessage {
            role: MessageRole::Assistant,
            content: "Welcome to the LaTeX Research Assistant! I can help you with:\n\n\
                      - **Search papers**: Type a topic to search Semantic Scholar\n\
                      - **Summarize by DOI**: Paste a DOI (e.g., 10.1234/example)\n\
                      - **Summarize by arXiv**: Paste an arXiv ID (e.g., 2301.12345)\n\
                      - **Generate equations**: Start with `eq:` (e.g., `eq: quadratic formula`)\n\n\
                      I'm aware of your current document context."
                .to_string(),
            actions: Vec::new(),
        };

        Self {
            project,
            weak_workspace,
            focus_handle,
            width: None,
            messages: vec![welcome_message],
            input_text: String::new(),
            is_loading: false,
            document_context: None,
            _subscriptions: subscriptions,
            _task: None,
        }
    }

    fn subscribe_to_buffer(&mut self, buffer: &Entity<language::Buffer>, cx: &mut Context<Self>) {
        let subscription = cx.subscribe(buffer, |this, _buffer, event, cx| {
            if matches!(event, BufferEvent::Saved) {
                this.document_context = None;
                cx.notify();
            }
        });
        self._subscriptions.push(subscription);
    }

    fn update_document_context(
        &mut self,
        weak_workspace: &gpui::WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = weak_workspace.upgrade() else {
            return;
        };

        let workspace_read = workspace.read(cx);
        let Some(editor) = workspace_read.active_item_as::<Editor>(cx) else {
            return;
        };

        let editor_read = editor.read(cx);
        let snapshot = editor_read.buffer().read(cx).snapshot(cx);
        let text = snapshot.text();

        let context = truncate_to_char_boundary(&text, 2000).to_string();

        self.document_context = Some(context);
    }

    fn submit_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.input_text.trim().to_string();
        if query.is_empty() || self.is_loading {
            return;
        }

        self.update_document_context(&self.weak_workspace.clone(), cx);

        self.messages.push(ChatMessage {
            role: MessageRole::User,
            content: query.clone(),
            actions: Vec::new(),
        });
        self.input_text.clear();
        self.is_loading = true;
        cx.notify();

        if query.to_lowercase().starts_with("eq:") || query.to_lowercase().starts_with("equation:")
        {
            let description = if query.to_lowercase().starts_with("eq:") {
                query[3..].trim().to_string()
            } else {
                query[9..].trim().to_string()
            };
            self.generate_equation(description, cx);
        } else if DOI_PATTERN.is_match(&query) {
            let doi = if query.contains("doi.org/") {
                query.split("doi.org/").last().unwrap_or(&query).to_string()
            } else {
                query.clone()
            };
            self.fetch_paper_by_doi(doi, window, cx);
        } else if ARXIV_PATTERN.is_match(&query) {
            let arxiv_id = ARXIV_PATTERN
                .captures(&query)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string())
                .unwrap_or(query.clone());
            self.fetch_paper_by_arxiv(arxiv_id, window, cx);
        } else {
            self.search_papers(query, window, cx);
        }
    }

    fn search_papers(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        let http_client = cx.http_client();
        let document_context = self.document_context.clone();

        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let search_query = if let Some(context) = &document_context {
                let doc_keywords = extract_document_keywords(context);
                if doc_keywords.is_empty() {
                    query.clone()
                } else {
                    format!("{} {}", query, doc_keywords)
                }
            } else {
                query.clone()
            };

            let result = cx.background_spawn({
                let http_client = http_client.clone();
                let search_query = search_query.clone();
                async move { search_semantic_scholar(&http_client, &search_query).await }
            }).await;

            this.update_in(&mut *cx, |this, _window, cx| {
                this.is_loading = false;
                match result {
                    Ok(papers) if papers.is_empty() => {
                        this.messages.push(ChatMessage {
                            role: MessageRole::Assistant,
                            content: format!("No papers found for \"{}\".", query),
                            actions: Vec::new(),
                        });
                    }
                    Ok(papers) => {
                        let mut content = format!("Found {} papers for \"{}\":\n\n", papers.len(), query);
                        let mut actions = Vec::new();

                        for (index, paper) in papers.iter().enumerate() {
                            content.push_str(&format!(
                                "**{}. {}**\n{} ({})\n",
                                index + 1,
                                paper.title,
                                paper.authors,
                                paper.year,
                            ));
                            if let Some(doi) = &paper.doi {
                                content.push_str(&format!("DOI: {}\n", doi));
                            }
                            if let Some(arxiv) = &paper.arxiv_id {
                                content.push_str(&format!("arXiv: {}\n", arxiv));
                            }
                            content.push('\n');

                            if let Some(bibtex) = &paper.bibtex {
                                let citation_key = extract_citation_key(bibtex);
                                actions.push(MessageAction::InsertCitation {
                                    bibtex: bibtex.clone(),
                                    citation_key,
                                });
                            }
                        }

                        content.push_str("Use the buttons below to insert citations, or paste a DOI/arXiv ID for a detailed summary.");

                        this.messages.push(ChatMessage {
                            role: MessageRole::Assistant,
                            content,
                            actions,
                        });
                    }
                    Err(err) => {
                        this.messages.push(ChatMessage {
                            role: MessageRole::Assistant,
                            content: format!("Search failed: {}", err),
                            actions: Vec::new(),
                        });
                    }
                }
                cx.notify();
            }).log_err();
        }));
    }

    fn fetch_paper_by_doi(&mut self, doi: String, window: &mut Window, cx: &mut Context<Self>) {
        let http_client = cx.http_client();

        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn({
                    let http_client = http_client.clone();
                    let doi = doi.clone();
                    async move { fetch_paper_info_by_doi(&http_client, &doi).await }
                })
                .await;

            this.update_in(&mut *cx, |this, _window, cx| {
                this.is_loading = false;
                match result {
                    Ok(paper) => {
                        let mut content = format!(
                            "**{}**\n{} ({})\n\n",
                            paper.title, paper.authors, paper.year
                        );

                        if !paper.abstract_text.is_empty() {
                            content
                                .push_str(&format!("**Abstract:**\n{}\n\n", paper.abstract_text));
                        }

                        if let Some(doi) = &paper.doi {
                            content.push_str(&format!("**DOI:** {}\n", doi));
                        }
                        if let Some(arxiv) = &paper.arxiv_id {
                            content.push_str(&format!("**arXiv:** {}\n", arxiv));
                        }

                        let mut actions = Vec::new();
                        if let Some(bibtex) = &paper.bibtex {
                            let citation_key = extract_citation_key(bibtex);
                            actions.push(MessageAction::InsertCitation {
                                bibtex: bibtex.clone(),
                                citation_key,
                            });
                            actions.push(MessageAction::CopyToClipboard {
                                text: bibtex.clone(),
                            });
                        }

                        this.messages.push(ChatMessage {
                            role: MessageRole::Assistant,
                            content,
                            actions,
                        });
                    }
                    Err(err) => {
                        this.messages.push(ChatMessage {
                            role: MessageRole::Assistant,
                            content: format!("Failed to fetch paper by DOI: {}", err),
                            actions: Vec::new(),
                        });
                    }
                }
                cx.notify();
            })
            .log_err();
        }));
    }

    fn fetch_paper_by_arxiv(
        &mut self,
        arxiv_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let http_client = cx.http_client();

        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn({
                    let http_client = http_client.clone();
                    let arxiv_id = arxiv_id.clone();
                    async move { fetch_paper_info_by_arxiv(&http_client, &arxiv_id).await }
                })
                .await;

            this.update_in(&mut *cx, |this, _window, cx| {
                this.is_loading = false;
                match result {
                    Ok(paper) => {
                        let mut content = format!(
                            "**{}**\n{} ({})\n\n",
                            paper.title, paper.authors, paper.year
                        );

                        if !paper.abstract_text.is_empty() {
                            content
                                .push_str(&format!("**Abstract:**\n{}\n\n", paper.abstract_text));
                        }

                        if let Some(arxiv) = &paper.arxiv_id {
                            content.push_str(&format!("**arXiv:** {}\n", arxiv));
                        }

                        let mut actions = Vec::new();
                        if let Some(bibtex) = &paper.bibtex {
                            let citation_key = extract_citation_key(bibtex);
                            actions.push(MessageAction::InsertCitation {
                                bibtex: bibtex.clone(),
                                citation_key,
                            });
                            actions.push(MessageAction::CopyToClipboard {
                                text: bibtex.clone(),
                            });
                        }

                        this.messages.push(ChatMessage {
                            role: MessageRole::Assistant,
                            content,
                            actions,
                        });
                    }
                    Err(err) => {
                        this.messages.push(ChatMessage {
                            role: MessageRole::Assistant,
                            content: format!("Failed to fetch paper by arXiv ID: {}", err),
                            actions: Vec::new(),
                        });
                    }
                }
                cx.notify();
            })
            .log_err();
        }));
    }

    fn generate_equation(&mut self, description: String, cx: &mut Context<Self>) {
        self.is_loading = false;

        let latex = generate_latex_equation(&description);

        let content = format!(
            "**Generated equation for:** \"{}\"\n\n```latex\n{}\n```",
            description, latex
        );

        self.messages.push(ChatMessage {
            role: MessageRole::Assistant,
            content,
            actions: vec![
                MessageAction::InsertEquation {
                    latex: latex.clone(),
                },
                MessageAction::CopyToClipboard { text: latex },
            ],
        });

        cx.notify();
    }

    fn insert_bibtex_to_file(
        &mut self,
        bibtex: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut bib_file_path = None;

        for worktree in self.project.read(cx).worktrees(cx) {
            let worktree_read = worktree.read(cx);
            let abs_path = worktree_read.abs_path();
            for entry in worktree_read.files(false, 0) {
                if entry.path.extension() == Some("bib") {
                    bib_file_path = Some(abs_path.join(entry.path.as_std_path()));
                    break;
                }
            }
            if bib_file_path.is_some() {
                break;
            }
        }

        let Some(path) = bib_file_path else {
            self.messages.push(ChatMessage {
                role: MessageRole::Assistant,
                content: "No .bib file found in the project. Create one first.".to_string(),
                actions: Vec::new(),
            });
            cx.notify();
            return;
        };

        let bibtex_to_write = bibtex.clone();
        let citation_key = extract_citation_key(&bibtex);

        cx.spawn_in(window, async move |this, cx| {
            let write_result = cx
                .background_spawn({
                    let path = path.clone();
                    let bibtex = bibtex_to_write.clone();
                    async move {
                        let existing = std::fs::read_to_string(&path).unwrap_or_default();
                        let separator = if existing.ends_with('\n') || existing.is_empty() {
                            "\n"
                        } else {
                            "\n\n"
                        };
                        let new_content = format!("{}{}{}\n", existing, separator, bibtex);
                        std::fs::write(&path, new_content)
                            .with_context(|| format!("Failed to write to {}", path.display()))
                    }
                })
                .await;

            this.update_in(&mut *cx, |this, _window, cx| {
                match write_result {
                    Ok(()) => {
                        this.messages.push(ChatMessage {
                            role: MessageRole::Assistant,
                            content: format!(
                                "Citation `{}` inserted into `{}`.",
                                citation_key,
                                path.file_name()
                                    .map(|n| n.to_string_lossy().to_string())
                                    .unwrap_or_else(|| "references.bib".to_string())
                            ),
                            actions: Vec::new(),
                        });
                    }
                    Err(err) => {
                        this.messages.push(ChatMessage {
                            role: MessageRole::Assistant,
                            content: format!("Failed to insert citation: {}", err),
                            actions: Vec::new(),
                        });
                    }
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    fn insert_equation_to_editor(
        &self,
        latex: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = window.root::<Workspace>() else {
            return;
        };
        let Some(workspace) = workspace else {
            return;
        };

        let workspace_read = workspace.read(cx);
        let Some(editor) = workspace_read.active_item_as::<Editor>(cx) else {
            return;
        };

        editor.update(cx, |editor, cx| {
            editor.insert(&latex, window, cx);
        });
    }

    fn copy_to_clipboard(&self, text: String, _window: &mut Window, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
    }
}

impl Focusable for ResearchAssistantPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for ResearchAssistantPanel {}

impl Panel for ResearchAssistantPanel {
    fn persistent_name() -> &'static str {
        "ResearchAssistantPanel"
    }

    fn panel_key() -> &'static str {
        "research_assistant"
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
        self.width.unwrap_or(px(400.0))
    }

    fn set_size(&mut self, size: Option<Pixels>, _window: &mut Window, _cx: &mut Context<Self>) {
        self.width = size;
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::Sparkle)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Research Assistant")
    }

    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        Box::new(zed_actions::preview::latex::ToggleResearchAssistant)
    }

    fn activation_priority(&self) -> u32 {
        6
    }
}

impl Render for ResearchAssistantPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut message_list = v_flex()
            .id("research-messages")
            .flex_grow()
            .overflow_y_scroll()
            .p_2()
            .gap_1();

        for (index, message) in self.messages.iter().enumerate() {
            let is_user = matches!(message.role, MessageRole::User);
            let bg_color = if is_user {
                cx.theme().colors().element_background
            } else {
                cx.theme().colors().surface_background
            };
            let role_label = if is_user { "You" } else { "Research Assistant" };

            let mut msg_container = v_flex()
                .id(SharedString::from(format!("msg-{}", index)))
                .p_2()
                .mb_1()
                .rounded_md()
                .bg(bg_color)
                .w_full();

            msg_container = msg_container.child(
                h_flex().gap_1().mb_1().child(
                    Label::new(role_label)
                        .size(LabelSize::Small)
                        .weight(FontWeight::BOLD),
                ),
            );

            msg_container = msg_container
                .child(div().child(Label::new(message.content.clone()).size(LabelSize::Small)));

            if !message.actions.is_empty() {
                let mut action_row = h_flex().gap_1().mt_1().flex_wrap();

                for (action_index, action) in message.actions.iter().enumerate() {
                    match action {
                        MessageAction::InsertCitation {
                            bibtex,
                            citation_key,
                        } => {
                            let bibtex = bibtex.clone();
                            let citation_key = citation_key.clone();
                            action_row = action_row.child(
                                Button::new(
                                    SharedString::from(format!(
                                        "insert-cite-{}-{}",
                                        index, action_index
                                    )),
                                    format!("Insert {}", citation_key),
                                )
                                .style(ButtonStyle::Tinted(TintColor::Accent))
                                .size(ButtonSize::Compact)
                                .on_click(cx.listener(
                                    move |this, _event, window, cx| {
                                        this.insert_bibtex_to_file(bibtex.clone(), window, cx);
                                    },
                                )),
                            );
                        }
                        MessageAction::InsertEquation { latex } => {
                            let latex = latex.clone();
                            action_row = action_row.child(
                                Button::new(
                                    SharedString::from(format!(
                                        "insert-eq-{}-{}",
                                        index, action_index
                                    )),
                                    "Insert at Cursor",
                                )
                                .style(ButtonStyle::Tinted(TintColor::Accent))
                                .size(ButtonSize::Compact)
                                .on_click(cx.listener(
                                    move |this, _event, window, cx| {
                                        this.insert_equation_to_editor(latex.clone(), window, cx);
                                    },
                                )),
                            );
                        }
                        MessageAction::CopyToClipboard { text } => {
                            let text = text.clone();
                            action_row = action_row.child(
                                Button::new(
                                    SharedString::from(format!("copy-{}-{}", index, action_index)),
                                    "Copy BibTeX",
                                )
                                .style(ButtonStyle::Subtle)
                                .size(ButtonSize::Compact)
                                .on_click(cx.listener(
                                    move |this, _event, window, cx| {
                                        this.copy_to_clipboard(text.clone(), window, cx);
                                    },
                                )),
                            );
                        }
                    }
                }

                msg_container = msg_container.child(action_row);
            }

            message_list = message_list.child(msg_container);
        }

        if self.is_loading {
            message_list = message_list.child(
                h_flex()
                    .p_2()
                    .gap_2()
                    .child(Label::new("Searching...").size(LabelSize::Small).italic()),
            );
        }

        let context_indicator = if self.document_context.is_some() {
            Label::new("Context: active document")
                .size(LabelSize::XSmall)
                .color(Color::Success)
        } else {
            Label::new("Context: none (open a .tex file)")
                .size(LabelSize::XSmall)
                .color(Color::Muted)
        };

        v_flex()
            .key_context("ResearchAssistantPanel")
            .track_focus(&self.focus_handle)
            .size_full()
            .child(
                h_flex()
                    .p_2()
                    .border_b_1()
                    .border_color(cx.theme().colors().border)
                    .justify_between()
                    .child(Label::new("Research Assistant").weight(FontWeight::BOLD))
                    .child(context_indicator),
            )
            .child(message_list)
            .child(
                h_flex()
                    .p_2()
                    .border_t_1()
                    .border_color(cx.theme().colors().border)
                    .gap_1()
                    .child(
                        div().flex_grow().child(
                            v_flex().child(
                                div()
                                    .id("research-input")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(cx.theme().colors().border)
                                    .bg(cx.theme().colors().editor_background)
                                    .child(
                                        Label::new(if self.input_text.is_empty() {
                                            "Search papers, paste DOI/arXiv, or eq: ...".to_string()
                                        } else {
                                            self.input_text.clone()
                                        })
                                        .size(LabelSize::Small)
                                        .color(
                                            if self.input_text.is_empty() {
                                                Color::Muted
                                            } else {
                                                Color::Default
                                            },
                                        ),
                                    )
                                    .on_click(cx.listener(|_this, _event, window, cx| {
                                        cx.focus_self(window);
                                    })),
                            ),
                        ),
                    )
                    .child(
                        Button::new("send-btn", "Send")
                            .style(ButtonStyle::Filled)
                            .size(ButtonSize::Compact)
                            .disabled(self.input_text.trim().is_empty() || self.is_loading)
                            .on_click(cx.listener(|this, _event, window, cx| {
                                this.submit_query(window, cx);
                            })),
                    ),
            )
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                match &event.keystroke.key {
                    key if key == "enter" && !event.keystroke.modifiers.shift => {
                        this.submit_query(window, cx);
                    }
                    key if key == "backspace" => {
                        this.input_text.pop();
                        cx.notify();
                    }
                    _ => {
                        if let Some(key_char) = &event.keystroke.key_char {
                            this.input_text.push_str(key_char);
                            cx.notify();
                        }
                    }
                }
            }))
    }
}

// --- API Functions ---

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
    #[serde(rename = "abstract")]
    abstract_text: Option<String>,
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

async fn search_semantic_scholar(
    http_client: &Arc<dyn http_client::HttpClient>,
    query: &str,
) -> anyhow::Result<Vec<PaperInfo>> {
    let encoded_query = url_encode_query(query);
    let url = format!(
        "https://api.semanticscholar.org/graph/v1/paper/search?query={}&fields=title,authors,year,externalIds,abstract&limit=10",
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

            let year = paper
                .year
                .map(|y| y.to_string())
                .unwrap_or_else(|| "n.d.".to_string());

            let doi = paper.external_ids.as_ref().and_then(|ids| ids.doi.clone());
            let arxiv_id = paper
                .external_ids
                .as_ref()
                .and_then(|ids| ids.arxiv.clone());

            let bibtex = generate_bibtex_from_paper(
                paper.title.as_deref().unwrap_or("Untitled"),
                &authors,
                &year,
                doi.as_deref(),
                arxiv_id.as_deref(),
            );

            PaperInfo {
                title: paper.title.unwrap_or_else(|| "Untitled".to_string()),
                authors: if authors.is_empty() {
                    "Unknown".to_string()
                } else {
                    authors
                },
                year,
                abstract_text: paper.abstract_text.unwrap_or_default(),
                doi,
                arxiv_id,
                bibtex: Some(bibtex),
            }
        })
        .collect();

    Ok(results)
}

async fn fetch_paper_info_by_doi(
    http_client: &Arc<dyn http_client::HttpClient>,
    doi: &str,
) -> anyhow::Result<PaperInfo> {
    let url = format!("https://doi.org/{}", doi);

    let request = http_client::http::Request::builder()
        .method(http_client::Method::GET)
        .uri(&url)
        .header("Accept", "application/x-bibtex")
        .follow_redirects(RedirectPolicy::FollowAll)
        .body(AsyncBody::empty())?;

    let mut response = http_client.send(request).await?;

    if !response.status().is_success() {
        anyhow::bail!("DOI lookup failed with status: {}", response.status());
    }

    let mut body = Vec::new();
    response.body_mut().read_to_end(&mut body).await?;
    let bibtex = String::from_utf8(body)?;

    let title = extract_bibtex_field(&bibtex, "title");
    let authors = extract_bibtex_field(&bibtex, "author");
    let year = extract_bibtex_field(&bibtex, "year");

    let ss_url = format!(
        "https://api.semanticscholar.org/graph/v1/paper/DOI:{}?fields=abstract",
        doi
    );

    let abstract_text = fetch_abstract_from_semantic_scholar(http_client, &ss_url)
        .await
        .unwrap_or_default();

    Ok(PaperInfo {
        title: title.unwrap_or_else(|| "Unknown Title".to_string()),
        authors: authors.unwrap_or_else(|| "Unknown Authors".to_string()),
        year: year.unwrap_or_else(|| "n.d.".to_string()),
        abstract_text,
        doi: Some(doi.to_string()),
        arxiv_id: None,
        bibtex: Some(bibtex),
    })
}

async fn fetch_paper_info_by_arxiv(
    http_client: &Arc<dyn http_client::HttpClient>,
    arxiv_id: &str,
) -> anyhow::Result<PaperInfo> {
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

    let title = extract_xml_element(&xml, "title")
        .and_then(|titles| titles.into_iter().last())
        .unwrap_or_default()
        .trim()
        .to_string();

    let authors = extract_xml_elements_nested(&xml, "author", "name");
    let author_string = authors.join(", ");
    let bib_author_string = authors.join(" and ");

    let year = extract_xml_element(&xml, "published")
        .and_then(|dates| dates.into_iter().next())
        .and_then(|date| date.get(..4).map(|s| s.to_string()))
        .unwrap_or_default();

    let abstract_text = extract_xml_element(&xml, "summary")
        .and_then(|summaries| summaries.into_iter().next())
        .unwrap_or_default()
        .trim()
        .to_string();

    if title.is_empty() && author_string.is_empty() {
        anyhow::bail!("Could not parse arXiv response for ID: {}", arxiv_id);
    }

    let citation_key = generate_citation_key(&bib_author_string, &year, Some(arxiv_id));

    let mut bibtex = format!("@article{{{},\n", citation_key);
    bibtex.push_str(&format!("  title = {{{}}},\n", title));
    if !bib_author_string.is_empty() {
        bibtex.push_str(&format!("  author = {{{}}},\n", bib_author_string));
    }
    if !year.is_empty() {
        bibtex.push_str(&format!("  year = {{{}}},\n", year));
    }
    bibtex.push_str(&format!("  eprint = {{{}}},\n", arxiv_id));
    bibtex.push_str("  archiveprefix = {arXiv},\n");
    if !abstract_text.is_empty() {
        bibtex.push_str(&format!(
            "  abstract = {{{}}},\n",
            abstract_text.replace('{', "\\{").replace('}', "\\}")
        ));
    }
    bibtex.push('}');

    Ok(PaperInfo {
        title,
        authors: if author_string.is_empty() {
            "Unknown".to_string()
        } else {
            author_string
        },
        year,
        abstract_text,
        doi: None,
        arxiv_id: Some(arxiv_id.to_string()),
        bibtex: Some(bibtex),
    })
}

#[derive(serde::Deserialize)]
struct SemanticScholarAbstractResponse {
    #[serde(rename = "abstract")]
    abstract_text: Option<String>,
}

async fn fetch_abstract_from_semantic_scholar(
    http_client: &Arc<dyn http_client::HttpClient>,
    url: &str,
) -> anyhow::Result<String> {
    let request = http_client::http::Request::builder()
        .method(http_client::Method::GET)
        .uri(url)
        .follow_redirects(RedirectPolicy::FollowAll)
        .body(AsyncBody::empty())?;

    let mut response = http_client.send(request).await?;

    if !response.status().is_success() {
        anyhow::bail!("Semantic Scholar abstract fetch failed");
    }

    let mut body = Vec::new();
    response.body_mut().read_to_end(&mut body).await?;
    let text = String::from_utf8(body)?;

    let parsed: SemanticScholarAbstractResponse = serde_json::from_str(&text)?;
    Ok(parsed.abstract_text.unwrap_or_default())
}

// --- Equation Generation ---

fn truncate_to_char_boundary(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        text
    } else {
        let end = text.floor_char_boundary(max_bytes);
        &text[..end]
    }
}

fn generate_latex_equation(description: &str) -> String {
    let desc = description.to_lowercase();

    let equations: &[(&[&str], &str)] = &[
        (
            &["quadratic formula", "quadratic"],
            r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
        ),
        (&["pythagorean", "pythagoras"], r"a^2 + b^2 = c^2"),
        (
            &["euler", "euler's identity", "euler identity"],
            r"e^{i\pi} + 1 = 0",
        ),
        (
            &["euler's formula", "euler formula", "complex exponential"],
            r"e^{ix} = \cos(x) + i\sin(x)",
        ),
        (
            &["binomial", "binomial theorem"],
            r"(x + y)^n = \sum_{k=0}^{n} \binom{n}{k} x^{n-k} y^k",
        ),
        (
            &["bayes", "bayes theorem", "bayesian"],
            r"P(A|B) = \frac{P(B|A) \cdot P(A)}{P(B)}",
        ),
        (
            &["normal distribution", "gaussian", "bell curve"],
            r"f(x) = \frac{1}{\sigma\sqrt{2\pi}} e^{-\frac{(x-\mu)^2}{2\sigma^2}}",
        ),
        (
            &["standard deviation"],
            r"\sigma = \sqrt{\frac{1}{N}\sum_{i=1}^{N}(x_i - \mu)^2}",
        ),
        (
            &["variance"],
            r"\sigma^2 = \frac{1}{N}\sum_{i=1}^{N}(x_i - \mu)^2",
        ),
        (
            &["mean", "average", "arithmetic mean"],
            r"\bar{x} = \frac{1}{n}\sum_{i=1}^{n} x_i",
        ),
        (
            &["taylor series", "taylor expansion"],
            r"f(x) = \sum_{n=0}^{\infty} \frac{f^{(n)}(a)}{n!}(x-a)^n",
        ),
        (
            &["maclaurin series", "maclaurin"],
            r"f(x) = \sum_{n=0}^{\infty} \frac{f^{(n)}(0)}{n!} x^n",
        ),
        (
            &["fourier transform"],
            r"F(\omega) = \int_{-\infty}^{\infty} f(t) e^{-i\omega t} \, dt",
        ),
        (
            &["inverse fourier"],
            r"f(t) = \frac{1}{2\pi} \int_{-\infty}^{\infty} F(\omega) e^{i\omega t} \, d\omega",
        ),
        (
            &["laplace transform"],
            r"F(s) = \int_{0}^{\infty} f(t) e^{-st} \, dt",
        ),
        (
            &["derivative", "differentiation", "derivative definition"],
            r"f'(x) = \lim_{h \to 0} \frac{f(x+h) - f(x)}{h}",
        ),
        (&["partial derivative"], r"\frac{\partial f}{\partial x}"),
        (
            &["integral", "integration", "definite integral"],
            r"\int_{a}^{b} f(x) \, dx",
        ),
        (&["indefinite integral"], r"\int f(x) \, dx = F(x) + C"),
        (&["double integral"], r"\iint_D f(x,y) \, dA"),
        (&["triple integral"], r"\iiint_V f(x,y,z) \, dV"),
        (
            &["gradient", "grad", "nabla"],
            r"\nabla f = \frac{\partial f}{\partial x}\hat{i} + \frac{\partial f}{\partial y}\hat{j} + \frac{\partial f}{\partial z}\hat{k}",
        ),
        (
            &["divergence", "div"],
            r"\nabla \cdot \mathbf{F} = \frac{\partial F_x}{\partial x} + \frac{\partial F_y}{\partial y} + \frac{\partial F_z}{\partial z}",
        ),
        (
            &["curl"],
            r"\nabla \times \mathbf{F} = \begin{vmatrix} \hat{i} & \hat{j} & \hat{k} \\ \frac{\partial}{\partial x} & \frac{\partial}{\partial y} & \frac{\partial}{\partial z} \\ F_x & F_y & F_z \end{vmatrix}",
        ),
        (
            &["matrix", "2x2 matrix"],
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
        ),
        (
            &["3x3 matrix"],
            r"\begin{pmatrix} a & b & c \\ d & e & f \\ g & h & i \end{pmatrix}",
        ),
        (
            &["determinant", "det"],
            r"\det(A) = \begin{vmatrix} a & b \\ c & d \end{vmatrix} = ad - bc",
        ),
        (&["eigenvalue", "eigen"], r"A\mathbf{v} = \lambda\mathbf{v}"),
        (
            &["cross entropy", "cross-entropy"],
            r"H(p, q) = -\sum_{x} p(x) \log q(x)",
        ),
        (
            &["entropy", "shannon entropy"],
            r"H(X) = -\sum_{i=1}^{n} p(x_i) \log_2 p(x_i)",
        ),
        (
            &["kl divergence", "kullback-leibler"],
            r"D_{KL}(P \| Q) = \sum_{x} P(x) \log \frac{P(x)}{Q(x)}",
        ),
        (
            &["softmax"],
            r"\text{softmax}(x_i) = \frac{e^{x_i}}{\sum_{j=1}^{n} e^{x_j}}",
        ),
        (&["sigmoid"], r"\sigma(x) = \frac{1}{1 + e^{-x}}"),
        (
            &["relu", "rectified linear"],
            r"\text{ReLU}(x) = \max(0, x)",
        ),
        (
            &["mse", "mean squared error"],
            r"\text{MSE} = \frac{1}{n}\sum_{i=1}^{n}(y_i - \hat{y}_i)^2",
        ),
        (
            &["cross product"],
            r"\mathbf{a} \times \mathbf{b} = \|\mathbf{a}\|\|\mathbf{b}\|\sin(\theta)\hat{n}",
        ),
        (
            &["dot product"],
            r"\mathbf{a} \cdot \mathbf{b} = \sum_{i=1}^{n} a_i b_i",
        ),
        (&["sum", "summation"], r"\sum_{i=1}^{n} a_i"),
        (&["product", "product notation"], r"\prod_{i=1}^{n} a_i"),
        (&["limit"], r"\lim_{x \to a} f(x)"),
        (&["infinity", "inf"], r"\infty"),
        (&["fraction"], r"\frac{a}{b}"),
        (&["square root", "sqrt"], r"\sqrt{x}"),
        (&["nth root"], r"\sqrt[n]{x}"),
        (&["absolute value", "abs"], r"|x|"),
        (
            &["binomial coefficient", "choose", "combination"],
            r"\binom{n}{k} = \frac{n!}{k!(n-k)!}",
        ),
        (
            &["stirling", "stirling's approximation"],
            r"n! \approx \sqrt{2\pi n}\left(\frac{n}{e}\right)^n",
        ),
        (
            &["schrodinger", "schrödinger", "schroedinger"],
            r"i\hbar\frac{\partial}{\partial t}\Psi = \hat{H}\Psi",
        ),
        (
            &["maxwell", "maxwell's equations"],
            r"\nabla \cdot \mathbf{E} = \frac{\rho}{\epsilon_0}, \quad \nabla \cdot \mathbf{B} = 0, \quad \nabla \times \mathbf{E} = -\frac{\partial \mathbf{B}}{\partial t}, \quad \nabla \times \mathbf{B} = \mu_0\mathbf{J} + \mu_0\epsilon_0\frac{\partial \mathbf{E}}{\partial t}",
        ),
        (
            &["einstein", "e=mc2", "mass energy", "energy mass"],
            r"E = mc^2",
        ),
        (&["newton's second law", "f=ma", "force"], r"F = ma"),
        (
            &[
                "gravitational force",
                "gravity",
                "newton's law of gravitation",
            ],
            r"F = G\frac{m_1 m_2}{r^2}",
        ),
        (&["ideal gas", "ideal gas law"], r"PV = nRT"),
        (
            &["snr", "signal to noise", "signal-to-noise"],
            r"\text{SNR} = \frac{P_{\text{signal}}}{P_{\text{noise}}} = 10 \log_{10}\left(\frac{P_{\text{signal}}}{P_{\text{noise}}}\right) \text{ dB}",
        ),
        (
            &["shannon capacity", "channel capacity"],
            r"C = B \log_2\left(1 + \frac{S}{N}\right)",
        ),
    ];

    for (keywords, latex) in equations {
        for keyword in *keywords {
            if desc.contains(keyword) {
                return latex.to_string();
            }
        }
    }

    // Fallback: wrap description in a basic equation environment hint
    format!(
        "% Could not find a known equation for: \"{}\"\n% Here is a template to fill in:\n\\[\n  \\text{{TODO: insert equation here}}\n\\]",
        description
    )
}

// --- Helper Functions ---

fn extract_document_keywords(document_text: &str) -> String {
    static TITLE_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\\title\{([^}]+)\}").expect("valid regex"));
    static KEYWORD_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\\keywords?\{([^}]+)\}").expect("valid regex"));

    let mut keywords = Vec::new();

    if let Some(caps) = TITLE_RE.captures(document_text) {
        if let Some(title) = caps.get(1) {
            keywords.push(title.as_str().to_string());
        }
    }

    if let Some(caps) = KEYWORD_RE.captures(document_text) {
        if let Some(kw) = caps.get(1) {
            keywords.push(kw.as_str().to_string());
        }
    }

    keywords.join(" ")
}

fn extract_citation_key(bibtex: &str) -> String {
    static CITE_KEY_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"@\w+\{([^,]+),").expect("valid regex"));

    CITE_KEY_RE
        .captures(bibtex)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

fn extract_bibtex_field(bibtex: &str, field: &str) -> Option<String> {
    let pattern = format!(r"(?i){}\s*=\s*\{{([^}}]+)\}}", regex::escape(field));
    Regex::new(&pattern)
        .ok()
        .and_then(|re| re.captures(bibtex))
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
}

fn generate_citation_key(authors: &str, year: &str, arxiv_id: Option<&str>) -> String {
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
    } else if let Some(id) = arxiv_id {
        format!("arxiv_{}", id.replace('.', "_").replace('/', "_"))
    } else {
        "unknown".to_string()
    }
}

fn generate_bibtex_from_paper(
    title: &str,
    authors: &str,
    year: &str,
    doi: Option<&str>,
    arxiv_id: Option<&str>,
) -> String {
    let bib_authors = authors.replace(", ", " and ");
    let citation_key = generate_citation_key(&bib_authors, year, arxiv_id);

    let mut bibtex = format!("@article{{{},\n", citation_key);
    bibtex.push_str(&format!("  title = {{{}}},\n", title));
    bibtex.push_str(&format!("  author = {{{}}},\n", bib_authors));
    bibtex.push_str(&format!("  year = {{{}}},\n", year));

    if let Some(doi) = doi {
        bibtex.push_str(&format!("  doi = {{{}}},\n", doi));
    }
    if let Some(arxiv) = arxiv_id {
        bibtex.push_str(&format!("  eprint = {{{}}},\n", arxiv));
        bibtex.push_str("  archiveprefix = {arXiv},\n");
    }

    bibtex.push('}');
    bibtex
}

fn extract_xml_element(xml: &str, tag: &str) -> Option<Vec<String>> {
    let open_tag = format!("<{}", tag);
    let close_tag = format!("</{}>", tag);
    let mut results = Vec::new();

    let mut search_from = 0;
    while let Some(start_pos) = xml[search_from..].find(&open_tag) {
        let abs_start = search_from + start_pos;
        let after_tag = &xml[abs_start + open_tag.len()..];
        let Some(content_start) = after_tag.find('>') else {
            break;
        };
        let content_start = content_start + 1;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_latex_equation_quadratic() {
        let result = generate_latex_equation("quadratic formula");
        assert!(result.contains("\\frac{-b"));
    }

    #[test]
    fn test_generate_latex_equation_pythagorean() {
        let result = generate_latex_equation("pythagorean theorem");
        assert!(result.contains("a^2 + b^2 = c^2"));
    }

    #[test]
    fn test_generate_latex_equation_bayes() {
        let result = generate_latex_equation("bayes theorem");
        assert!(result.contains("P(A|B)"));
    }

    #[test]
    fn test_generate_latex_equation_euler() {
        let result = generate_latex_equation("euler's identity");
        assert!(result.contains("e^{i\\pi}"));
    }

    #[test]
    fn test_generate_latex_equation_gaussian() {
        let result = generate_latex_equation("gaussian distribution");
        assert!(result.contains("\\sigma"));
    }

    #[test]
    fn test_generate_latex_equation_fourier() {
        let result = generate_latex_equation("fourier transform");
        assert!(result.contains("\\omega"));
    }

    #[test]
    fn test_generate_latex_equation_unknown() {
        let result = generate_latex_equation("some random thing");
        assert!(result.contains("TODO"));
    }

    #[test]
    fn test_generate_latex_equation_softmax() {
        let result = generate_latex_equation("softmax function");
        assert!(result.contains("softmax"));
    }

    #[test]
    fn test_generate_latex_equation_sigmoid() {
        let result = generate_latex_equation("sigmoid activation");
        assert!(result.contains("\\sigma"));
    }

    #[test]
    fn test_generate_latex_equation_shannon() {
        let result = generate_latex_equation("shannon capacity");
        assert!(result.contains("\\log_2"));
    }

    #[test]
    fn test_extract_citation_key() {
        let bibtex = "@article{smith2023,\n  title = {Test},\n}";
        assert_eq!(extract_citation_key(bibtex), "smith2023");
    }

    #[test]
    fn test_extract_citation_key_inproceedings() {
        let bibtex = "@inproceedings{doe2024, title = {Paper}}";
        assert_eq!(extract_citation_key(bibtex), "doe2024");
    }

    #[test]
    fn test_extract_bibtex_field_title() {
        let bibtex = "@article{key,\n  title = {My Paper Title},\n  year = {2023},\n}";
        assert_eq!(
            extract_bibtex_field(bibtex, "title"),
            Some("My Paper Title".to_string())
        );
    }

    #[test]
    fn test_extract_bibtex_field_year() {
        let bibtex = "@article{key,\n  title = {Test},\n  year = {2023},\n}";
        assert_eq!(
            extract_bibtex_field(bibtex, "year"),
            Some("2023".to_string())
        );
    }

    #[test]
    fn test_generate_citation_key_with_author_year() {
        let key = generate_citation_key("John Smith and Jane Doe", "2023", None);
        assert_eq!(key, "smith2023");
    }

    #[test]
    fn test_generate_citation_key_with_arxiv() {
        let key = generate_citation_key("", "", Some("2301.12345"));
        assert_eq!(key, "arxiv_2301_12345");
    }

    #[test]
    fn test_generate_bibtex_from_paper() {
        let bibtex = generate_bibtex_from_paper(
            "Test Paper",
            "John Smith, Jane Doe",
            "2023",
            Some("10.1234/test"),
            None,
        );
        assert!(bibtex.contains("@article{"));
        assert!(bibtex.contains("Test Paper"));
        assert!(bibtex.contains("10.1234/test"));
    }

    #[test]
    fn test_extract_document_keywords() {
        let doc = r"\title{Deep Learning for NLP}\nSome text here";
        let keywords = extract_document_keywords(doc);
        assert!(keywords.contains("Deep Learning for NLP"));
    }

    #[test]
    fn test_extract_document_keywords_empty() {
        let doc = "No title or keywords here";
        let keywords = extract_document_keywords(doc);
        assert!(keywords.is_empty());
    }

    #[test]
    fn test_doi_pattern_matching() {
        assert!(DOI_PATTERN.is_match("10.1234/test.paper"));
        assert!(DOI_PATTERN.is_match("https://doi.org/10.1234/test"));
        assert!(!DOI_PATTERN.is_match("just some text"));
    }

    #[test]
    fn test_arxiv_pattern_matching() {
        assert!(ARXIV_PATTERN.is_match("2301.12345"));
        assert!(ARXIV_PATTERN.is_match("2301.12345v2"));
        assert!(ARXIV_PATTERN.is_match("https://arxiv.org/abs/2301.12345"));
        assert!(!ARXIV_PATTERN.is_match("just some text"));
    }

    #[test]
    fn test_extract_xml_element() {
        let xml = "<title>Test Title</title>";
        let result = extract_xml_element(xml, "title");
        assert_eq!(result, Some(vec!["Test Title".to_string()]));
    }

    #[test]
    fn test_extract_xml_elements_nested() {
        let xml = "<author><name>John</name></author><author><name>Jane</name></author>";
        let result = extract_xml_elements_nested(xml, "author", "name");
        assert_eq!(result, vec!["John".to_string(), "Jane".to_string()]);
    }

    #[test]
    fn test_truncate_ascii_short() {
        let text = "hello world";
        assert_eq!(truncate_to_char_boundary(text, 2000), "hello world");
    }

    #[test]
    fn test_truncate_ascii_exact() {
        let text = "a".repeat(2000);
        assert_eq!(truncate_to_char_boundary(&text, 2000).len(), 2000);
    }

    #[test]
    fn test_truncate_ascii_long() {
        let text = "a".repeat(3000);
        assert_eq!(truncate_to_char_boundary(&text, 2000).len(), 2000);
    }

    #[test]
    fn test_truncate_cjk_at_boundary() {
        // Each CJK character is 3 bytes in UTF-8
        let text = "a".repeat(1999) + "\u{4f60}"; // 1999 + 3 = 2002 bytes
        let result = truncate_to_char_boundary(&text, 2000);
        assert_eq!(result.len(), 1999);
        assert!(result.is_char_boundary(result.len()));
    }

    #[test]
    fn test_truncate_emoji_at_boundary() {
        // Graduation cap emoji is 4 bytes
        let text = "a".repeat(1998) + "\u{1F393}"; // 1998 + 4 = 2002 bytes
        let result = truncate_to_char_boundary(&text, 2000);
        assert_eq!(result.len(), 1998);
        assert!(result.is_char_boundary(result.len()));
    }

    #[test]
    fn test_truncate_accented_at_boundary() {
        // 'e' with acute accent (U+00E9) is 2 bytes in UTF-8
        let text = "a".repeat(1999) + "\u{00E9}"; // 1999 + 2 = 2001 bytes
        let result = truncate_to_char_boundary(&text, 2000);
        assert_eq!(result.len(), 1999);
        assert!(result.is_char_boundary(result.len()));
    }

    #[test]
    fn test_truncate_multibyte_fits_exactly() {
        // 2 bytes char at boundary that fits exactly
        let text = "a".repeat(1998) + "\u{00E9}"; // 1998 + 2 = 2000 bytes
        let result = truncate_to_char_boundary(&text, 2000);
        assert_eq!(result.len(), 2000);
        assert!(result.ends_with('\u{00E9}'));
    }

    #[test]
    fn test_truncate_empty_string() {
        assert_eq!(truncate_to_char_boundary("", 2000), "");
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
