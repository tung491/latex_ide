use collections::HashMap;
use gpui::{AppContext as _, Context, Entity, EventEmitter, Task};
use language::BufferEvent;
use project::{Project, buffer_store::BufferStoreEvent};
use regex::Regex;
use std::path::PathBuf;
use std::sync::LazyLock;
use util::ResultExt as _;

static LABEL_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\label\{([^}]+)\}").expect("label regex should compile"));

#[derive(Clone, Debug)]
pub struct LabelEntry {
    pub name: String,
    pub file: PathBuf,
    pub line: usize,
}

pub struct LabelIndex {
    project: Entity<Project>,
    labels: Vec<LabelEntry>,
    file_labels: HashMap<PathBuf, Vec<LabelEntry>>,
    _subscriptions: Vec<gpui::Subscription>,
    _scan_task: Option<Task<()>>,
}

pub enum LabelIndexEvent {
    Updated,
}

impl EventEmitter<LabelIndexEvent> for LabelIndex {}

impl LabelIndex {
    pub fn new(project: Entity<Project>, cx: &mut Context<Self>) -> Self {
        let buffer_store = project.read(cx).buffer_store().clone();

        let mut subscriptions = Vec::new();

        subscriptions.push(cx.subscribe(&buffer_store, |this, _, event, cx| {
            if let BufferStoreEvent::BufferAdded(buffer) = event {
                let is_tex_file = buffer
                    .read(cx)
                    .file()
                    .is_some_and(|file| file.path().extension() == Some("tex"));
                if is_tex_file {
                    this.subscribe_to_buffer(buffer, cx);
                    this.rescan(cx);
                }
            }
        }));

        let mut index = Self {
            project,
            labels: Vec::new(),
            file_labels: HashMap::default(),
            _subscriptions: subscriptions,
            _scan_task: None,
        };

        index.rescan(cx);
        index
    }

    fn subscribe_to_buffer(&mut self, buffer: &Entity<language::Buffer>, cx: &mut Context<Self>) {
        let subscription = cx.subscribe(buffer, |this, _buffer, event, cx| {
            if matches!(event, BufferEvent::Saved) {
                this.rescan(cx);
            }
        });
        self._subscriptions.push(subscription);
    }

    fn rescan(&mut self, cx: &mut Context<Self>) {
        let mut tex_file_paths = Vec::new();

        for worktree in self.project.read(cx).worktrees(cx) {
            let worktree_read = worktree.read(cx);
            let abs_path = worktree_read.abs_path();

            for entry in worktree_read.files(false, 0) {
                if entry.path.extension() == Some("tex") {
                    tex_file_paths.push(abs_path.join(entry.path.as_std_path()));
                }
            }
        }

        self._scan_task = Some(cx.spawn(async move |this, cx| {
            let scanned_labels: Vec<(PathBuf, Vec<LabelEntry>)> = cx
                .background_spawn(async move {
                    tex_file_paths
                        .into_iter()
                        .filter_map(|path| {
                            let contents = std::fs::read_to_string(&path).ok()?;
                            let labels = extract_labels(&contents, &path);
                            Some((path, labels))
                        })
                        .collect()
                })
                .await;

            this.update(cx, |this, cx| {
                this.file_labels.clear();
                this.labels.clear();

                for (path, entries) in scanned_labels {
                    this.labels.extend(entries.iter().cloned());
                    this.file_labels.insert(path, entries);
                }

                cx.emit(LabelIndexEvent::Updated);
                cx.notify();
            })
            .log_err();
        }));
    }

    pub fn labels(&self) -> &[LabelEntry] {
        &self.labels
    }

    pub fn label_names(&self) -> Vec<&str> {
        self.labels
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }
}

fn extract_labels(content: &str, file_path: &PathBuf) -> Vec<LabelEntry> {
    let mut labels = Vec::new();

    for (line_number, line) in content.lines().enumerate() {
        for capture in LABEL_REGEX.captures_iter(line) {
            if let Some(name_match) = capture.get(1) {
                labels.push(LabelEntry {
                    name: name_match.as_str().to_string(),
                    file: file_path.clone(),
                    line: line_number + 1,
                });
            }
        }
    }

    labels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_labels_basic() {
        let content = r#"
\section{Introduction}
\label{sec:intro}
Some text here.
\begin{equation}
  E = mc^2
  \label{eq:einstein}
\end{equation}
"#;
        let path = PathBuf::from("/test/file.tex");
        let labels = extract_labels(content, &path);

        assert_eq!(labels.len(), 2);
        assert_eq!(labels[0].name, "sec:intro");
        assert_eq!(labels[0].line, 3);
        assert_eq!(labels[1].name, "eq:einstein");
        assert_eq!(labels[1].line, 7);
    }

    #[test]
    fn test_extract_labels_multiple_per_line() {
        let content = r#"\label{a} some text \label{b}"#;
        let path = PathBuf::from("/test/file.tex");
        let labels = extract_labels(content, &path);

        assert_eq!(labels.len(), 2);
        assert_eq!(labels[0].name, "a");
        assert_eq!(labels[1].name, "b");
    }

    #[test]
    fn test_extract_labels_empty() {
        let content = "No labels here\njust text\n";
        let path = PathBuf::from("/test/file.tex");
        let labels = extract_labels(content, &path);

        assert!(labels.is_empty());
    }

    #[test]
    fn test_extract_labels_with_special_chars() {
        let content = r#"\label{fig:my-figure_1}"#;
        let path = PathBuf::from("/test/file.tex");
        let labels = extract_labels(content, &path);

        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].name, "fig:my-figure_1");
    }
}
