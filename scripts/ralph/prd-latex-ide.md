# PRD: Zed LaTeX IDE — Lightweight Overleaf Alternative

## Introduction

Transform Zed into a fast, minimalist LaTeX IDE that brings the core experience of Overleaf to the desktop. The IDE provides a native PDF viewer with SyncTeX-powered forward/inverse search, agentic compilation with auto-error-fixing, a built-in reference manager, and AI-powered research assistance — all rendered natively in GPUI for maximum speed. The core values are **minimalism**, **speed**, and **agentic vibe-oriented workflows** where AI handles the tedium so researchers can focus on writing.

## Goals

- Provide a native, GPU-accelerated PDF viewer inside Zed with search, copy, and zoom
- Enable instant forward search (click .tex → jump to PDF location) and inverse search (click PDF → jump to .tex source) via SyncTeX
- Agentic compilation that auto-compiles on save, parses errors, and uses AI to suggest/apply fixes
- Full BibTeX reference management with DOI/arXiv import and duplicate detection
- AI research assistant for citation lookup, paper summarization, and equation generation
- Side-by-side .tex editor + PDF viewer layout matching Overleaf's workflow
- Auto-detect multi-file LaTeX projects with config override support
- Target all LaTeX users: students, academics, professionals

## User Stories

### US-001: Native PDF viewer panel
**Description:** As a LaTeX user, I want to view my compiled PDF inside Zed so that I don't need to switch to an external viewer.

**Acceptance Criteria:**
- [ ] PDF rendered natively via a Rust PDF library (mupdf-rs or pdfium) in a GPUI element
- [ ] Supports page navigation (scroll, page up/down, go-to-page)
- [ ] Supports zoom in/out and fit-to-width/fit-to-page
- [ ] Renders at native display DPI (Retina-aware)
- [ ] Opens automatically when a .tex file is compiled
- [ ] PDF reloads automatically when the output file changes on disk

### US-002: PDF text search
**Description:** As a user, I want to search for text within the PDF viewer so that I can quickly find content in my compiled document.

**Acceptance Criteria:**
- [ ] Search bar activated via Cmd+F when PDF viewer is focused
- [ ] Highlights all matches in the visible viewport
- [ ] Navigate between matches with Enter/Shift+Enter
- [ ] Shows match count (e.g., "3 of 17")
- [ ] Search is case-insensitive by default with case-sensitive toggle

### US-003: PDF text copy
**Description:** As a user, I want to select and copy text from the PDF viewer so that I can reference compiled output without switching apps.

**Acceptance Criteria:**
- [ ] Click-and-drag to select text regions in the PDF
- [ ] Selected text highlighted visually
- [ ] Cmd+C copies selected text to clipboard
- [ ] Selection works across page boundaries
- [ ] Right-click context menu with "Copy" option

### US-004: SyncTeX forward search (.tex → PDF)
**Description:** As a user, I want to click a location in my .tex source and jump to the corresponding position in the PDF so that I can see what my source produces.

**Acceptance Criteria:**
- [ ] Keybinding (Cmd+Shift+J or similar) triggers forward search from cursor position
- [ ] PDF viewer scrolls to and highlights the corresponding region
- [ ] Works with multi-file projects (resolves \input/\include paths)
- [ ] Uses SyncTeX data from compilation output
- [ ] Highlight fades after 2 seconds

### US-005: SyncTeX inverse search (PDF → .tex)
**Description:** As a user, I want to click a location in the PDF and jump to the corresponding source line so that I can edit what I see.

**Acceptance Criteria:**
- [ ] Cmd+Click (or double-click) on PDF text triggers inverse search
- [ ] Editor opens the correct .tex file and scrolls to the corresponding line
- [ ] Cursor placed at the matched position
- [ ] Works with multi-file projects
- [ ] Visual indicator in the editor gutter for the matched line

### US-006: Agentic auto-compile on save
**Description:** As a user, I want my LaTeX project to compile automatically when I save so that I always see up-to-date output.

**Acceptance Criteria:**
- [ ] Compilation triggers automatically on file save (.tex, .bib, .cls, .sty)
- [ ] Uses latexmk (or configurable toolchain) under the hood
- [ ] Compilation runs in the background without blocking the editor
- [ ] Status bar shows compilation state: idle / compiling / success / error
- [ ] Debounces rapid saves (waits 500ms after last save before compiling)
- [ ] Compilation output log accessible via a panel

### US-007: AI error diagnosis and auto-fix
**Description:** As a user, I want the IDE to automatically diagnose LaTeX compilation errors and suggest fixes so that I spend less time debugging.

**Acceptance Criteria:**
- [ ] On compilation failure, AI agent reads the .log file
- [ ] Errors displayed in a diagnostics panel with file, line, and message
- [ ] AI generates a suggested fix for each error with explanation
- [ ] "Apply Fix" button applies the suggestion directly to the source
- [ ] Errors shown as inline diagnostics (red squiggles) in the editor
- [ ] Agent can auto-fix common errors (missing packages, brace mismatches, undefined commands) without user intervention when enabled

### US-008: Multi-file project detection
**Description:** As a user, I want the IDE to automatically detect my main .tex file and resolve all \input/\include references so that compilation just works.

**Acceptance Criteria:**
- [ ] Scans workspace for files containing \documentclass to identify root file(s)
- [ ] Resolves \input{}, \include{}, \bibliography{} to actual file paths
- [ ] If multiple root files found, prompts user to select or uses config
- [ ] Supports override via `.latexide.toml` config: `main = "thesis.tex"`
- [ ] File tree shows LaTeX project structure with includes indented

### US-009: BibTeX autocomplete
**Description:** As a user, I want autocomplete suggestions when typing \cite{} commands so that I can quickly reference my bibliography.

**Acceptance Criteria:**
- [ ] Parses all .bib files in the project
- [ ] Autocomplete triggers inside \cite{}, \citep{}, \citet{}, \autocite{}, etc.
- [ ] Each suggestion shows: citation key, author(s), title, year
- [ ] Fuzzy matching on key, author, and title
- [ ] Updates when .bib files change

### US-010: Built-in reference manager
**Description:** As a user, I want to manage my bibliography entries within the IDE so that I don't need a separate reference manager.

**Acceptance Criteria:**
- [ ] Dedicated panel listing all entries from project .bib files
- [ ] Add entry by DOI: paste DOI, fetch metadata, generate BibTeX
- [ ] Add entry by arXiv ID: paste arXiv ID, fetch metadata, generate BibTeX
- [ ] Add entry by title search (CrossRef / Semantic Scholar API)
- [ ] Duplicate detection: warn when importing an entry that matches an existing key or DOI
- [ ] Edit entries inline with field validation
- [ ] Delete entries with confirmation

### US-011: Side-by-side editor + PDF layout
**Description:** As a user, I want the PDF viewer to open alongside my editor in a split pane so that I can see source and output simultaneously.

**Acceptance Criteria:**
- [ ] When compilation succeeds, PDF viewer opens in a right split pane by default
- [ ] User can drag the PDF viewer to any pane position (tab, dock, different split)
- [ ] Layout preference persists across sessions
- [ ] Keybinding to toggle PDF viewer visibility
- [ ] PDF viewer resizes fluidly with the pane

### US-012: AI research assistant
**Description:** As a researcher, I want AI assistance for citation lookup, paper summarization, and equation generation so that I can accelerate my writing workflow.

**Acceptance Criteria:**
- [ ] Command palette action: "LaTeX: Ask Research Assistant"
- [ ] Natural language query → finds relevant papers (Semantic Scholar API)
- [ ] Summarize a paper given its DOI or arXiv ID
- [ ] Generate LaTeX equations from natural language description
- [ ] Insert generated BibTeX entries directly into .bib file
- [ ] Conversation context aware of the current document content

### US-013: LaTeX snippet and environment completions
**Description:** As a user, I want intelligent completions for LaTeX commands and environments so that I can write faster.

**Acceptance Criteria:**
- [ ] Completions for common commands: \begin{}, \section{}, \frac{}{}, \ref{}, etc.
- [ ] Environment completions: typing \begin{eq triggers equation, align, etc.
- [ ] Label/reference completions: \ref{} and \label{} aware of all labels in project
- [ ] Package-aware completions (e.g., amsmath commands only suggested when package is loaded)
- [ ] Bracket/brace auto-pairing for LaTeX delimiters

### US-014: Error gutter markers and diagnostics
**Description:** As a user, I want to see compilation errors and warnings directly in the editor gutter so that I can spot issues at a glance.

**Acceptance Criteria:**
- [ ] Red markers in gutter for errors, yellow for warnings
- [ ] Hover over marker shows error/warning message
- [ ] Click marker jumps to the diagnostics panel
- [ ] Markers update after each compilation
- [ ] Supports errors from LaTeX log, BibTeX log, and linter

### US-015: Project templates
**Description:** As a user, I want to start new LaTeX projects from templates so that I can begin writing immediately.

**Acceptance Criteria:**
- [ ] Command palette action: "LaTeX: New Project from Template"
- [ ] Built-in templates: Article, Report, Thesis, Beamer Presentation, Letter, IEEE/ACM paper
- [ ] Each template includes appropriate preamble, structure, and sample content
- [ ] Template creates a project directory with main.tex, references.bib, and .latexide.toml
- [ ] User can add custom templates to a templates directory

## Functional Requirements

- FR-1: The PDF viewer must render PDF pages as rasterized images in a GPUI element using a native Rust PDF library (mupdf-rs or pdfium bindings)
- FR-2: The PDF viewer must support text extraction for search and copy operations
- FR-3: SyncTeX integration must parse .synctex.gz files to map between source positions and PDF coordinates
- FR-4: The compilation system must invoke latexmk (or user-configured toolchain) as a background process and parse its stdout/stderr for errors
- FR-5: The compilation system must debounce file-save events (500ms) to avoid redundant builds
- FR-6: The AI error fixer must parse LaTeX .log files, extract error messages with file/line info, and send them to an LLM for diagnosis
- FR-7: The AI error fixer must be able to apply suggested fixes directly to source files via the editor's edit API
- FR-8: The reference manager must fetch BibTeX metadata from CrossRef API (DOI), arXiv API, and Semantic Scholar API
- FR-9: The BibTeX parser must handle standard .bib format including string concatenation and cross-references
- FR-10: Multi-file project resolution must follow \input{}, \include{}, \bibliography{}, \addbibresource{} directives recursively
- FR-11: Root file detection must scan for \documentclass in .tex files, with override via `.latexide.toml`
- FR-12: The PDF viewer must watch the output PDF file for changes and reload automatically (via filesystem events)
- FR-13: The AI research assistant must integrate with Semantic Scholar API for paper search and metadata retrieval
- FR-14: LaTeX completions must be driven by a language-aware completion provider that understands LaTeX syntax (Tree-sitter grammar for LaTeX)
- FR-15: All AI features must work with the user's configured LLM provider (Claude, GPT, local models via Zed's existing AI infrastructure)

## Non-Goals

- No real-time collaborative editing (Overleaf's collab features are out of scope for initial release)
- No cloud storage or project hosting — this is a local-first IDE
- No WYSIWYG LaTeX editing — source-based editing only
- No built-in LaTeX distribution installer — users must have TeX Live, MiKTeX, or similar installed
- No Git integration beyond what Zed already provides
- No support for non-PDF output formats (DVI, PS)
- No math formula preview on hover (may be added later)
- No spell checking beyond what Zed already provides

## Design Considerations

- **PDF viewer** should feel native, not like an embedded web page. Smooth scrolling, sharp rendering, fast page transitions.
- **Side-by-side layout** should be the default first experience — user opens a .tex file, hits compile, PDF appears to the right.
- **Status bar** should show compilation state with a minimal indicator (spinner while compiling, checkmark on success, X on error).
- **Diagnostics panel** should reuse Zed's existing diagnostics infrastructure where possible.
- **Reference manager panel** should be accessible from the left dock, similar to the project panel.
- **AI interactions** should use Zed's existing assistant/AI infrastructure rather than building a parallel system.
- **Theming** must respect Zed's current theme — PDF viewer background, search highlights, and gutter markers should use theme colors.

## Technical Considerations

- **PDF rendering**: mupdf-rs provides high-quality rendering and text extraction. Pages should be rasterized to textures and rendered as GPUI image elements. Consider a tile-based approach for large documents to avoid memory spikes.
- **SyncTeX**: The `synctex` crate or manual parsing of .synctex.gz files. SyncTeX data is generated by pdflatex/xelatex when run with `-synctex=1` flag.
- **Tree-sitter**: A LaTeX Tree-sitter grammar exists (`tree-sitter-latex`) and should be integrated for syntax highlighting, code folding, and completion context.
- **BibTeX parsing**: Use or build a BibTeX parser that handles the full .bib spec including @string, @preamble, and cross-references.
- **File watching**: Leverage Zed's existing filesystem watcher for PDF reload and .bib file change detection.
- **Compilation**: Shell out to `latexmk -pdf -synctex=1 -interaction=nonstopmode` as the default. Parse the .log file for errors using regex patterns for common TeX error formats.
- **AI integration**: Use Zed's existing LLM infrastructure (`assistant` crate) for error fixing and research assistant features. The error fixer should send structured prompts with the error context and surrounding source.
- **Performance targets**: PDF page render < 50ms, forward/inverse search < 100ms, compilation start < 200ms after save.
- **New crates** to create:
  - `crates/latex` — LaTeX project model (root detection, multi-file resolution, BibTeX parsing)
  - `crates/pdf_viewer` — GPUI-based PDF renderer (rendering, text extraction, search, selection)
  - `crates/synctex` — SyncTeX parser and position mapping
  - `crates/latex_compiler` — Compilation orchestration, log parsing, error extraction
  - `crates/reference_manager` — BibTeX management, DOI/arXiv/Semantic Scholar API clients

## Success Metrics

- Forward/inverse search works accurately in 95%+ of SyncTeX-supported documents
- PDF viewer renders pages at 60fps scrolling with < 200MB memory for a 100-page document
- Compilation auto-triggers within 500ms of save and completes notification reaches UI within 100ms of process exit
- AI error fixer correctly diagnoses and suggests valid fixes for 80%+ of common LaTeX errors (missing packages, brace errors, undefined commands)
- Reference manager can import a citation by DOI in under 3 seconds
- Users can go from opening a .tex file to seeing compiled PDF in under 5 seconds (excluding first compilation)

## Open Questions

- Should we bundle a minimal TeX distribution (TinyTeX) for users who don't have one installed, or strictly require an external installation?
- What is the licensing situation for mupdf (AGPL) vs pdfium (BSD) for PDF rendering? This may affect distribution.
- Should the AI research assistant have access to the full document context or just the current section for performance?
- How should we handle very large PDFs (500+ pages, e.g., textbooks)? Virtualized page rendering?
- Should `.latexide.toml` support per-file compilation recipes (e.g., XeLaTeX for one file, pdfLaTeX for another)?
- Should we integrate with Zotero or Mendeley for reference import in addition to DOI/arXiv?
