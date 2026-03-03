use crate::templates::{LatexTemplate, all_templates};
use fuzzy::{StringMatch, StringMatchCandidate};
use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    PathPromptOptions, Render, Task, WeakEntity, Window, prelude::*,
};
use picker::{Picker, PickerDelegate};
use std::sync::{
    Arc,
    atomic::{self, AtomicBool},
};
use ui::{ListItem, ListItemSpacing, prelude::*};
use util::ResultExt as _;
use workspace::{ModalView, Workspace};

pub struct TemplatePicker {
    picker: Entity<Picker<TemplatePickerDelegate>>,
}

impl ModalView for TemplatePicker {}

impl EventEmitter<DismissEvent> for TemplatePicker {}

impl Focusable for TemplatePicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl Render for TemplatePicker {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().w(rems(34.)).child(self.picker.clone())
    }
}

impl TemplatePicker {
    pub fn new(
        delegate: TemplatePickerDelegate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let picker = cx.new(|cx| Picker::uniform_list(delegate, window, cx));
        Self { picker }
    }
}

pub struct TemplatePickerDelegate {
    picker: WeakEntity<TemplatePicker>,
    workspace: WeakEntity<Workspace>,
    all_templates: Vec<LatexTemplate>,
    matches: Vec<StringMatch>,
    selected_index: usize,
    cancel_flag: Arc<AtomicBool>,
}

impl TemplatePickerDelegate {
    pub fn new(
        picker: WeakEntity<TemplatePicker>,
        workspace: WeakEntity<Workspace>,
    ) -> Self {
        let all_templates = all_templates();
        let matches = all_templates
            .iter()
            .enumerate()
            .map(|(index, template)| StringMatch {
                candidate_id: index,
                score: 0.,
                positions: Vec::new(),
                string: template.search_text(),
            })
            .collect();

        Self {
            picker,
            workspace,
            all_templates,
            matches,
            selected_index: 0,
            cancel_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    fn template_for_match(&self, string_match: &StringMatch) -> Option<&LatexTemplate> {
        self.all_templates.get(string_match.candidate_id)
    }
}

impl PickerDelegate for TemplatePickerDelegate {
    type ListItem = ListItem;

    fn placeholder_text(&self, _window: &mut Window, _cx: &mut App) -> Arc<str> {
        "Select a LaTeX template...".into()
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
        let candidates: Vec<StringMatchCandidate> = self
            .all_templates
            .iter()
            .enumerate()
            .map(|(index, template)| {
                StringMatchCandidate::new(index, &template.search_text())
            })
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
        let Some(string_match) = self.matches.get(self.selected_index) else {
            return;
        };
        let Some(template) = self.template_for_match(string_match).cloned() else {
            return;
        };

        let workspace = self.workspace.clone();

        self.picker
            .update(cx, |_, cx| cx.emit(DismissEvent))
            .log_err();

        cx.spawn_in(window, async move |_, cx| {
            let paths_receiver = cx.update(|_window, cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some("Choose project location".into()),
                })
            })?;

            let Ok(Ok(Some(paths))) = paths_receiver.await else {
                return anyhow::Ok(());
            };
            let Some(parent_dir) = paths.into_iter().next() else {
                return anyhow::Ok(());
            };

            let project_dir = parent_dir.join(template.name.to_lowercase().replace(' ', "-"));

            {
                let template = template.clone();
                let project_dir = project_dir.clone();
                cx.background_spawn(async move {
                    create_project_from_template(&project_dir, &template)
                })
                .await?;
            }

            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.open_workspace_for_paths(
                        false,
                        vec![project_dir],
                        window,
                        cx,
                    )
                })?
                .await
                .log_err();

            Ok(())
        })
        .detach_and_log_err(cx);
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
        let template = self.template_for_match(string_match)?;

        let name = &template.name;
        let description = &template.description;
        let category_label = if template.is_custom {
            format!("{} (Custom)", template.category)
        } else {
            template.category.to_string()
        };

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
                                    ui::Label::new(name.clone())
                                        .weight(gpui::FontWeight::BOLD),
                                )
                                .child(
                                    ui::Label::new(category_label)
                                        .color(ui::Color::Muted)
                                        .size(ui::LabelSize::Small),
                                ),
                        )
                        .child(
                            ui::Label::new(description.clone())
                                .color(ui::Color::Muted)
                                .size(ui::LabelSize::Small),
                        ),
                ),
        )
    }
}

fn create_project_from_template(
    project_dir: &std::path::Path,
    template: &LatexTemplate,
) -> anyhow::Result<()> {
    std::fs::create_dir_all(project_dir)
        .with_context(|| format!("Failed to create project directory {}", project_dir.display()))?;

    for file in &template.files {
        let file_path = project_dir.join(&file.relative_path);
        if let Some(parent) = file_path.parent() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("Failed to create directory {}", parent.display())
            })?;
        }
        std::fs::write(&file_path, &file.content).with_context(|| {
            format!("Failed to write file {}", file_path.display())
        })?;
    }

    Ok(())
}

use anyhow::Context as _;
