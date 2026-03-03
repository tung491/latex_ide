use crate::bib_parser::{self, BibEntry};
use collections::HashMap;
use gpui::{AppContext as _, Context, Entity, EventEmitter, Task};
use language::BufferEvent;
use project::{buffer_store::BufferStoreEvent, Project};
use std::path::PathBuf;
use util::ResultExt as _;

pub struct BibIndex {
    project: Entity<Project>,
    entries: Vec<BibEntry>,
    file_entries: HashMap<PathBuf, Vec<BibEntry>>,
    _subscriptions: Vec<gpui::Subscription>,
    _scan_task: Option<Task<()>>,
}

pub enum BibIndexEvent {
    Updated,
}

impl EventEmitter<BibIndexEvent> for BibIndex {}

impl BibIndex {
    pub fn new(project: Entity<Project>, cx: &mut Context<Self>) -> Self {
        let buffer_store = project.read(cx).buffer_store().clone();

        let mut subscriptions = Vec::new();

        subscriptions.push(cx.subscribe(&buffer_store, |this, _, event, cx| {
            if let BufferStoreEvent::BufferAdded(buffer) = event {
                let is_bib_file = buffer.read(cx).file().is_some_and(|file| {
                    file.path().extension() == Some("bib")
                });
                if is_bib_file {
                    this.subscribe_to_buffer(buffer, cx);
                    this.rescan(cx);
                }
            }
        }));

        let mut index = Self {
            project,
            entries: Vec::new(),
            file_entries: HashMap::default(),
            _subscriptions: subscriptions,
            _scan_task: None,
        };

        index.rescan(cx);
        index
    }

    fn subscribe_to_buffer(
        &mut self,
        buffer: &Entity<language::Buffer>,
        cx: &mut Context<Self>,
    ) {
        let subscription = cx.subscribe(buffer, |this, _buffer, event, cx| {
            if matches!(event, BufferEvent::Saved) {
                this.rescan(cx);
            }
        });
        self._subscriptions.push(subscription);
    }

    fn rescan(&mut self, cx: &mut Context<Self>) {
        let mut bib_file_paths = Vec::new();

        for worktree in self.project.read(cx).worktrees(cx) {
            let worktree_read = worktree.read(cx);
            let abs_path = worktree_read.abs_path();

            for entry in worktree_read.files(false, 0) {
                if entry.path.extension() == Some("bib") {
                    bib_file_paths.push(abs_path.join(entry.path.as_std_path()));
                }
            }
        }

        self._scan_task = Some(cx.spawn(async move |this, cx| {
            let bib_files: Vec<(PathBuf, Vec<BibEntry>)> = cx
                .background_spawn(async move {
                    bib_file_paths
                        .into_iter()
                        .filter_map(|path| {
                            let contents = std::fs::read_to_string(&path).ok()?;
                            let parsed = bib_parser::parse_bib_file(&contents);
                            Some((path, parsed))
                        })
                        .collect()
                })
                .await;

            this.update(cx, |this, cx| {
                this.file_entries.clear();
                this.entries.clear();

                for (path, parsed_entries) in bib_files {
                    this.entries.extend(parsed_entries.iter().cloned());
                    this.file_entries.insert(path, parsed_entries);
                }

                cx.emit(BibIndexEvent::Updated);
                cx.notify();
            })
            .log_err();
        }));
    }

    pub fn entries(&self) -> &[BibEntry] {
        &self.entries
    }

    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    pub fn has_citation_key(&self, key: &str) -> bool {
        self.entries.iter().any(|e| e.citation_key == key)
    }

    pub fn has_doi(&self, doi: &str) -> bool {
        let doi_lower = doi.to_lowercase();
        self.entries.iter().any(|e| {
            e.fields
                .get("doi")
                .is_some_and(|d| d.to_lowercase() == doi_lower)
        })
    }

    pub fn first_bib_file_path(&self) -> Option<PathBuf> {
        self.file_entries.keys().next().cloned()
    }

    pub fn bib_file_paths(&self) -> Vec<PathBuf> {
        self.file_entries.keys().cloned().collect()
    }

    pub fn project(&self) -> &Entity<Project> {
        &self.project
    }
}
