use crate::label_index::LabelIndex;
use crate::package_detector::PackageDetector;
use crate::snippet_database::{COMMAND_SNIPPETS, ENVIRONMENT_SNIPPETS};
use editor::{CompletionProvider, Editor};
use gpui::{Context, Entity, Task, Window};
use language::{Anchor, Buffer, CodeLabel, ToOffset as _};
use project::{
    Completion, CompletionDisplayOptions, CompletionResponse, CompletionSource, Project,
};
use std::cell::RefCell;
use std::rc::Rc;

const REFERENCE_COMMANDS: &[&str] = &[
    "\\ref{",
    "\\eqref{",
    "\\pageref{",
    "\\autoref{",
    "\\cref{",
    "\\Cref{",
    "\\nameref{",
];

pub struct LatexCompletionProvider {
    project: Entity<Project>,
    label_index: Entity<LabelIndex>,
    package_detector: Entity<PackageDetector>,
}

impl LatexCompletionProvider {
    pub fn new(
        project: Entity<Project>,
        label_index: Entity<LabelIndex>,
        package_detector: Entity<PackageDetector>,
    ) -> Self {
        Self {
            project,
            label_index,
            package_detector,
        }
    }
}

impl CompletionProvider for LatexCompletionProvider {
    fn completions(
        &self,
        excerpt_id: editor::ExcerptId,
        buffer: &Entity<Buffer>,
        buffer_position: Anchor,
        trigger: editor::CompletionContext,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Task<anyhow::Result<Vec<CompletionResponse>>> {
        let buffer_read = buffer.read(cx);
        let position_offset = buffer_position.to_offset(&*buffer_read);

        let prefix = collect_prefix(&*buffer_read, position_offset);

        let loaded_packages = self.package_detector.read(cx).loaded_packages().clone();

        let latex_completions = if let Some(env_query) = prefix.strip_prefix("\\begin{") {
            build_environment_completions(
                env_query,
                &loaded_packages,
                &*buffer_read,
                position_offset,
                &prefix,
            )
        } else if is_reference_context(&prefix) {
            let ref_query = extract_reference_query(&prefix);
            let labels = self.label_index.read(cx).labels().to_vec();
            build_label_completions(&ref_query, &labels, &*buffer_read, position_offset, &prefix)
        } else if prefix.starts_with('\\') {
            let command_query = &prefix[1..];
            build_command_completions(
                command_query,
                &loaded_packages,
                &*buffer_read,
                position_offset,
                &prefix,
            )
        } else {
            Vec::new()
        };

        let lsp_task: Task<anyhow::Result<Vec<CompletionResponse>>> =
            CompletionProvider::completions(
                &self.project,
                excerpt_id,
                buffer,
                buffer_position,
                trigger,
                window,
                cx,
            );

        cx.spawn(async move |_this, _cx| {
            let mut all_responses = Vec::new();

            if !latex_completions.is_empty() {
                all_responses.push(CompletionResponse {
                    completions: latex_completions,
                    display_options: CompletionDisplayOptions {
                        dynamic_width: true,
                    },
                    is_incomplete: false,
                });
            }

            match lsp_task.await {
                Ok(lsp_responses) => {
                    all_responses.extend(lsp_responses);
                }
                Err(error) => {
                    log::warn!("LSP completions failed for LaTeX file: {error}");
                }
            }

            Ok(all_responses)
        })
    }

    fn resolve_completions(
        &self,
        buffer: Entity<Buffer>,
        completion_indices: Vec<usize>,
        completions: Rc<RefCell<Box<[Completion]>>>,
        cx: &mut Context<Editor>,
    ) -> Task<anyhow::Result<bool>> {
        CompletionProvider::resolve_completions(
            &self.project,
            buffer,
            completion_indices,
            completions,
            cx,
        )
    }

    fn apply_additional_edits_for_completion(
        &self,
        buffer: Entity<Buffer>,
        completions: Rc<RefCell<Box<[Completion]>>>,
        completion_index: usize,
        push_to_history: bool,
        cx: &mut Context<Editor>,
    ) -> Task<anyhow::Result<Option<language::Transaction>>> {
        CompletionProvider::apply_additional_edits_for_completion(
            &self.project,
            buffer,
            completions,
            completion_index,
            push_to_history,
            cx,
        )
    }

    fn is_completion_trigger(
        &self,
        buffer: &Entity<Buffer>,
        position: Anchor,
        text: &str,
        trigger_in_words: bool,
        cx: &mut Context<Editor>,
    ) -> bool {
        let is_latex_trigger = text.chars().last().is_some_and(|c| c == '\\' || c == '{');

        if is_latex_trigger {
            return true;
        }

        CompletionProvider::is_completion_trigger(
            &self.project,
            buffer,
            position,
            text,
            trigger_in_words,
            cx,
        )
    }

    fn sort_completions(&self) -> bool {
        true
    }

    fn filter_completions(&self) -> bool {
        true
    }

    fn show_snippets(&self) -> bool {
        true
    }
}

fn collect_prefix(buffer: &Buffer, position_offset: usize) -> String {
    let mut chars_collected = Vec::new();
    let mut found_backslash = false;

    for character in buffer.reversed_chars_at(position_offset) {
        if character == '\\' {
            chars_collected.push(character);
            found_backslash = true;
            break;
        } else if character.is_alphanumeric()
            || character == '_'
            || character == ':'
            || character == '{'
            || character == '*'
            || character == '-'
        {
            chars_collected.push(character);
        } else {
            break;
        }
    }

    if !found_backslash {
        return String::new();
    }

    chars_collected.reverse();
    chars_collected.into_iter().collect()
}

fn is_reference_context(prefix: &str) -> bool {
    REFERENCE_COMMANDS.iter().any(|cmd| prefix.starts_with(cmd))
}

fn extract_reference_query(prefix: &str) -> String {
    for command in REFERENCE_COMMANDS {
        if let Some(query) = prefix.strip_prefix(command) {
            return query.to_string();
        }
    }
    String::new()
}

fn build_command_completions(
    query: &str,
    loaded_packages: &collections::HashSet<String>,
    buffer: &Buffer,
    position_offset: usize,
    prefix: &str,
) -> Vec<Completion> {
    let prefix_len = prefix.len();
    let start_offset = position_offset.saturating_sub(prefix_len);
    let start_anchor = buffer.anchor_before(start_offset);
    let end_anchor = buffer.anchor_after(position_offset);
    let replace_range = start_anchor..end_anchor;

    let query_lower = query.to_lowercase();

    COMMAND_SNIPPETS
        .iter()
        .filter(|snippet| {
            if !snippet.is_available(loaded_packages) {
                return false;
            }
            let trigger_name = snippet
                .trigger
                .strip_prefix('\\')
                .unwrap_or(snippet.trigger);
            trigger_name.to_lowercase().contains(&query_lower)
        })
        .map(|snippet| {
            let label_text = format!("{} - {}", snippet.label, snippet.description);
            Completion {
                replace_range: replace_range.clone(),
                new_text: snippet.snippet_text.to_string(),
                label: CodeLabel::plain(label_text, Some(snippet.label)),
                documentation: None,
                source: CompletionSource::Custom,
                icon_path: None,
                match_start: Some(start_anchor),
                snippet_deduplication_key: None,
                insert_text_mode: None,
                confirm: None,
            }
        })
        .collect()
}

fn build_environment_completions(
    query: &str,
    loaded_packages: &collections::HashSet<String>,
    buffer: &Buffer,
    position_offset: usize,
    prefix: &str,
) -> Vec<Completion> {
    let prefix_len = prefix.len();
    let start_offset = position_offset.saturating_sub(prefix_len);
    let start_anchor = buffer.anchor_before(start_offset);
    let end_anchor = buffer.anchor_after(position_offset);
    let replace_range = start_anchor..end_anchor;

    let query_lower = query.to_lowercase();

    ENVIRONMENT_SNIPPETS
        .iter()
        .filter(|env| {
            if !env.is_available(loaded_packages) {
                return false;
            }
            env.name.to_lowercase().contains(&query_lower)
        })
        .map(|env| {
            let label_text = format!("{} - {}", env.name, env.description);
            Completion {
                replace_range: replace_range.clone(),
                new_text: env.body.to_string(),
                label: CodeLabel::plain(label_text, Some(env.name)),
                documentation: None,
                source: CompletionSource::Custom,
                icon_path: None,
                match_start: Some(start_anchor),
                snippet_deduplication_key: None,
                insert_text_mode: None,
                confirm: None,
            }
        })
        .collect()
}

fn build_label_completions(
    query: &str,
    labels: &[crate::label_index::LabelEntry],
    buffer: &Buffer,
    position_offset: usize,
    prefix: &str,
) -> Vec<Completion> {
    let prefix_len = prefix.len();
    let start_offset = position_offset.saturating_sub(prefix_len);

    // For label completions, the replace range covers only the label text
    // (after the opening brace of the reference command).
    let brace_offset = prefix.find('{').map(|idx| idx + 1).unwrap_or(0);
    let label_start_offset = start_offset + brace_offset;
    let label_start_anchor = buffer.anchor_before(label_start_offset);
    let end_anchor = buffer.anchor_after(position_offset);
    let replace_range = label_start_anchor..end_anchor;

    let query_lower = query.to_lowercase();

    labels
        .iter()
        .filter(|label| query_lower.is_empty() || label.name.to_lowercase().contains(&query_lower))
        .map(|label| {
            let file_name = label
                .file
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("unknown");
            let label_text = format!("{} ({}:{})", label.name, file_name, label.line);
            Completion {
                replace_range: replace_range.clone(),
                new_text: label.name.clone(),
                label: CodeLabel::plain(label_text, Some(&label.name)),
                documentation: None,
                source: CompletionSource::Custom,
                icon_path: None,
                match_start: Some(label_start_anchor),
                snippet_deduplication_key: None,
                insert_text_mode: None,
                confirm: None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_reference_context() {
        assert!(is_reference_context("\\ref{"));
        assert!(is_reference_context("\\ref{sec"));
        assert!(is_reference_context("\\eqref{"));
        assert!(is_reference_context("\\autoref{fig"));
        assert!(is_reference_context("\\cref{"));
        assert!(!is_reference_context("\\section{"));
        assert!(!is_reference_context("\\textbf{"));
        assert!(!is_reference_context(""));
    }

    #[test]
    fn test_extract_reference_query() {
        assert_eq!(extract_reference_query("\\ref{sec"), "sec");
        assert_eq!(extract_reference_query("\\ref{"), "");
        assert_eq!(extract_reference_query("\\eqref{eq:"), "eq:");
        assert_eq!(extract_reference_query("\\autoref{fig:my"), "fig:my");
    }
}
