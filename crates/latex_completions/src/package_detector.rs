use collections::HashSet;
use gpui::{AppContext as _, Context, Entity, EventEmitter, Task};
use language::BufferEvent;
use project::{Project, buffer_store::BufferStoreEvent};
use regex::Regex;
use std::sync::LazyLock;
use util::ResultExt as _;

static USEPACKAGE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\usepackage(?:\[[^\]]*\])?\{([^}]+)\}").expect("usepackage regex should compile")
});

static DOCUMENTCLASS_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\documentclass(?:\[[^\]]*\])?\{([^}]+)\}")
        .expect("documentclass regex should compile")
});

pub struct PackageDetector {
    project: Entity<Project>,
    loaded_packages: HashSet<String>,
    document_class: Option<String>,
    _subscriptions: Vec<gpui::Subscription>,
    _scan_task: Option<Task<()>>,
}

pub enum PackageDetectorEvent {
    Updated,
}

impl EventEmitter<PackageDetectorEvent> for PackageDetector {}

impl PackageDetector {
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

        let mut detector = Self {
            project,
            loaded_packages: HashSet::default(),
            document_class: None,
            _subscriptions: subscriptions,
            _scan_task: None,
        };

        detector.rescan(cx);
        detector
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
            let scan_result: (HashSet<String>, Option<String>) = cx
                .background_spawn(async move {
                    let mut all_packages = HashSet::default();
                    let mut document_class = None;

                    for path in &tex_file_paths {
                        if let Ok(contents) = std::fs::read_to_string(path) {
                            let (packages, doc_class) = extract_packages_and_class(&contents);
                            all_packages.extend(packages);
                            if document_class.is_none() {
                                document_class = doc_class;
                            }
                        }
                    }

                    add_implied_packages(&mut all_packages);

                    (all_packages, document_class)
                })
                .await;

            this.update(cx, |this, cx| {
                this.loaded_packages = scan_result.0;
                this.document_class = scan_result.1;

                cx.emit(PackageDetectorEvent::Updated);
                cx.notify();
            })
            .log_err();
        }));
    }

    pub fn loaded_packages(&self) -> &HashSet<String> {
        &self.loaded_packages
    }

    pub fn document_class(&self) -> Option<&str> {
        self.document_class.as_deref()
    }
}

fn extract_packages_and_class(content: &str) -> (HashSet<String>, Option<String>) {
    let mut packages = HashSet::default();
    let mut document_class = None;

    for line in content.lines() {
        let trimmed = line.trim();

        // Skip comments
        if trimmed.starts_with('%') {
            continue;
        }

        // Stop scanning after \begin{document} since packages must be in the preamble
        if trimmed.contains("\\begin{document}") {
            break;
        }

        for capture in USEPACKAGE_REGEX.captures_iter(trimmed) {
            if let Some(package_list) = capture.get(1) {
                for package in package_list.as_str().split(',') {
                    let package = package.trim();
                    if !package.is_empty() {
                        packages.insert(package.to_string());
                    }
                }
            }
        }

        if let Some(capture) = DOCUMENTCLASS_REGEX.captures(trimmed) {
            if let Some(class_match) = capture.get(1) {
                document_class = Some(class_match.as_str().to_string());
            }
        }
    }

    (packages, document_class)
}

fn add_implied_packages(packages: &mut HashSet<String>) {
    // amsmath is implied by mathtools
    if packages.contains("mathtools") {
        packages.insert("amsmath".to_string());
    }

    // amsthm-like functionality comes with some document classes
    // but we keep this conservative

    // hyperref implies url
    if packages.contains("hyperref") {
        packages.insert("url".to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_single_package() {
        let content = "\\usepackage{amsmath}\n\\begin{document}\n";
        let (packages, _) = extract_packages_and_class(content);
        assert!(packages.contains("amsmath"));
        assert_eq!(packages.len(), 1);
    }

    #[test]
    fn test_extract_multiple_packages_in_one_usepackage() {
        let content = "\\usepackage{amsmath,amssymb,amsthm}\n\\begin{document}\n";
        let (packages, _) = extract_packages_and_class(content);
        assert!(packages.contains("amsmath"));
        assert!(packages.contains("amssymb"));
        assert!(packages.contains("amsthm"));
        assert_eq!(packages.len(), 3);
    }

    #[test]
    fn test_extract_package_with_options() {
        let content = "\\usepackage[utf8]{inputenc}\n\\begin{document}\n";
        let (packages, _) = extract_packages_and_class(content);
        assert!(packages.contains("inputenc"));
    }

    #[test]
    fn test_ignore_packages_after_begin_document() {
        let content = "\\usepackage{amsmath}\n\\begin{document}\n\\usepackage{graphicx}\n";
        let (packages, _) = extract_packages_and_class(content);
        assert!(packages.contains("amsmath"));
        assert!(!packages.contains("graphicx"));
    }

    #[test]
    fn test_ignore_commented_packages() {
        let content = "% \\usepackage{amsmath}\n\\usepackage{graphicx}\n\\begin{document}\n";
        let (packages, _) = extract_packages_and_class(content);
        assert!(!packages.contains("amsmath"));
        assert!(packages.contains("graphicx"));
    }

    #[test]
    fn test_extract_document_class() {
        let content = "\\documentclass[12pt]{article}\n\\begin{document}\n";
        let (_, document_class) = extract_packages_and_class(content);
        assert_eq!(document_class.as_deref(), Some("article"));
    }

    #[test]
    fn test_implied_packages() {
        let mut packages = HashSet::default();
        packages.insert("mathtools".to_string());
        add_implied_packages(&mut packages);
        assert!(packages.contains("amsmath"));
    }

    #[test]
    fn test_implied_packages_hyperref() {
        let mut packages = HashSet::default();
        packages.insert("hyperref".to_string());
        add_implied_packages(&mut packages);
        assert!(packages.contains("url"));
    }
}
