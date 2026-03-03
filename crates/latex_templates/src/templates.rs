use anyhow::{Context as _, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use util::ResultExt as _;

#[derive(Clone, Debug)]
pub struct LatexTemplate {
    pub name: String,
    pub description: String,
    pub category: TemplateCategory,
    pub files: Vec<TemplateFile>,
    pub is_custom: bool,
}

#[derive(Clone, Debug)]
pub struct TemplateFile {
    pub relative_path: PathBuf,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateCategory {
    Document,
    Academic,
    Presentation,
    Correspondence,
}

impl std::fmt::Display for TemplateCategory {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TemplateCategory::Document => write!(formatter, "Document"),
            TemplateCategory::Academic => write!(formatter, "Academic"),
            TemplateCategory::Presentation => write!(formatter, "Presentation"),
            TemplateCategory::Correspondence => write!(formatter, "Correspondence"),
        }
    }
}

impl LatexTemplate {
    pub fn search_text(&self) -> String {
        format!("{} {} {}", self.name, self.description, self.category)
    }
}

#[derive(Deserialize)]
struct CustomTemplateConfig {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    category: Option<String>,
}

pub fn builtin_templates() -> Vec<LatexTemplate> {
    vec![
        article_template(),
        report_template(),
        thesis_template(),
        beamer_template(),
        letter_template(),
        ieee_paper_template(),
    ]
}

pub fn load_custom_templates() -> Vec<LatexTemplate> {
    let Some(config_dir) = dirs::config_dir() else {
        return Vec::new();
    };
    let templates_dir = config_dir.join("zed").join("latex-templates");
    if !templates_dir.is_dir() {
        return Vec::new();
    }

    let entries = match std::fs::read_dir(&templates_dir) {
        Ok(entries) => entries,
        Err(error) => {
            log::warn!(
                "Failed to read custom templates directory {}: {}",
                templates_dir.display(),
                error
            );
            return Vec::new();
        }
    };

    let mut templates = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if let Some(template) = load_single_custom_template(&path).log_err() {
            templates.push(template);
        }
    }
    templates
}

fn load_single_custom_template(template_dir: &Path) -> Result<LatexTemplate> {
    let config_path = template_dir.join("template.toml");
    let config_content = std::fs::read_to_string(&config_path)
        .with_context(|| format!("Failed to read {}", config_path.display()))?;
    let config: CustomTemplateConfig = toml::from_str(&config_content)
        .with_context(|| format!("Failed to parse {}", config_path.display()))?;

    let category = match config.category.as_deref() {
        Some(value) => parse_category(value),
        None => TemplateCategory::Document,
    };

    let mut files = Vec::new();
    collect_template_files(template_dir, template_dir, &mut files)?;

    Ok(LatexTemplate {
        name: config.name,
        description: config
            .description
            .unwrap_or_else(|| "Custom template".to_string()),
        category,
        files,
        is_custom: true,
    })
}

fn collect_template_files(
    base_dir: &Path,
    current_dir: &Path,
    files: &mut Vec<TemplateFile>,
) -> Result<()> {
    for entry in std::fs::read_dir(current_dir)
        .with_context(|| format!("Failed to read directory {}", current_dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        let relative = path
            .strip_prefix(base_dir)
            .with_context(|| "Failed to compute relative path")?;

        if relative.as_os_str() == "template.toml" {
            continue;
        }

        if path.is_dir() {
            collect_template_files(base_dir, &path, files)?;
        } else {
            let content = std::fs::read_to_string(&path)
                .with_context(|| format!("Failed to read {}", path.display()))?;
            files.push(TemplateFile {
                relative_path: relative.to_path_buf(),
                content,
            });
        }
    }
    Ok(())
}

pub fn all_templates() -> Vec<LatexTemplate> {
    let mut templates = builtin_templates();
    templates.extend(load_custom_templates());
    templates
}

fn empty_bib_content() -> String {
    "% Bibliography entries for this project\n% Add your BibTeX entries here\n".to_string()
}

fn latexide_config(main_file: &str) -> String {
    format!("main = \"{}\"\n", main_file)
}

fn article_template() -> LatexTemplate {
    LatexTemplate {
        name: "Article".to_string(),
        description: "Standard LaTeX article for papers and short documents".to_string(),
        category: TemplateCategory::Document,
        is_custom: false,
        files: vec![
            TemplateFile {
                relative_path: PathBuf::from("main.tex"),
                content: r#"\documentclass[12pt]{article}

\usepackage[utf8]{inputenc}
\usepackage[T1]{fontenc}
\usepackage{amsmath}
\usepackage{amssymb}
\usepackage{graphicx}
\usepackage{hyperref}
\usepackage[margin=1in]{geometry}

\title{Your Article Title}
\author{Your Name}
\date{\today}

\begin{document}

\maketitle

\begin{abstract}
Your abstract goes here. Provide a brief summary of your article.
\end{abstract}

\section{Introduction}
Start writing your introduction here.

\section{Methods}
Describe your methods here.

\section{Results}
Present your results here.

\section{Discussion}
Discuss your findings here.

\section{Conclusion}
Summarize your conclusions here.

\bibliographystyle{plain}
\bibliography{references}

\end{document}
"#
                .to_string(),
            },
            TemplateFile {
                relative_path: PathBuf::from("references.bib"),
                content: empty_bib_content(),
            },
            TemplateFile {
                relative_path: PathBuf::from(".latexide.toml"),
                content: latexide_config("main.tex"),
            },
        ],
    }
}

fn report_template() -> LatexTemplate {
    LatexTemplate {
        name: "Report".to_string(),
        description: "Longer document with chapters, table of contents, and appendices"
            .to_string(),
        category: TemplateCategory::Document,
        is_custom: false,
        files: vec![
            TemplateFile {
                relative_path: PathBuf::from("main.tex"),
                content: r#"\documentclass[12pt]{report}

\usepackage[utf8]{inputenc}
\usepackage[T1]{fontenc}
\usepackage{amsmath}
\usepackage{amssymb}
\usepackage{graphicx}
\usepackage{hyperref}
\usepackage[margin=1in]{geometry}

\title{Your Report Title}
\author{Your Name}
\date{\today}

\begin{document}

\maketitle

\tableofcontents
\newpage

\chapter{Introduction}
Start writing your introduction here.

\chapter{Background}
Provide background information here.

\chapter{Main Content}
Present your main content here.

\chapter{Analysis}
Provide your analysis here.

\chapter{Conclusion}
Summarize your conclusions here.

\appendix

\chapter{Additional Data}
Include supplementary material here.

\bibliographystyle{plain}
\bibliography{references}

\end{document}
"#
                .to_string(),
            },
            TemplateFile {
                relative_path: PathBuf::from("references.bib"),
                content: empty_bib_content(),
            },
            TemplateFile {
                relative_path: PathBuf::from(".latexide.toml"),
                content: latexide_config("main.tex"),
            },
        ],
    }
}

fn thesis_template() -> LatexTemplate {
    LatexTemplate {
        name: "Thesis".to_string(),
        description: "Academic thesis with chapters, abstract, dedication, and bibliography"
            .to_string(),
        category: TemplateCategory::Academic,
        is_custom: false,
        files: vec![
            TemplateFile {
                relative_path: PathBuf::from("main.tex"),
                content: r#"\documentclass[12pt]{report}

\usepackage[utf8]{inputenc}
\usepackage[T1]{fontenc}
\usepackage{amsmath}
\usepackage{amssymb}
\usepackage{graphicx}
\usepackage{hyperref}
\usepackage[margin=1in]{geometry}
\usepackage{setspace}

\doublespacing

\title{Your Thesis Title}
\author{Your Name}
\date{\today}

\begin{document}

\maketitle

\begin{abstract}
Your thesis abstract goes here. Provide a comprehensive summary of your research.
\end{abstract}

\chapter*{Dedication}
To my family and mentors.

\chapter*{Acknowledgments}
I would like to thank...

\tableofcontents
\listoffigures
\listoftables
\newpage

\input{chapters/introduction}
\input{chapters/background}
\input{chapters/methodology}
\input{chapters/results}
\input{chapters/conclusion}

\bibliographystyle{plain}
\bibliography{references}

\end{document}
"#
                .to_string(),
            },
            TemplateFile {
                relative_path: PathBuf::from("chapters/introduction.tex"),
                content: r#"\chapter{Introduction}

\section{Motivation}
Describe the motivation for your research here.

\section{Problem Statement}
State the problem you are addressing.

\section{Research Questions}
List your research questions here.

\section{Thesis Outline}
Describe the structure of this thesis.
"#
                .to_string(),
            },
            TemplateFile {
                relative_path: PathBuf::from("chapters/background.tex"),
                content: r#"\chapter{Background}

\section{Literature Review}
Review the relevant literature here.

\section{Theoretical Framework}
Describe the theoretical framework for your research.
"#
                .to_string(),
            },
            TemplateFile {
                relative_path: PathBuf::from("chapters/methodology.tex"),
                content: r#"\chapter{Methodology}

\section{Research Design}
Describe your research design here.

\section{Data Collection}
Explain your data collection methods.

\section{Data Analysis}
Describe your analysis approach.
"#
                .to_string(),
            },
            TemplateFile {
                relative_path: PathBuf::from("chapters/results.tex"),
                content: r#"\chapter{Results}

\section{Overview}
Present an overview of your results here.

\section{Detailed Findings}
Provide detailed findings here.
"#
                .to_string(),
            },
            TemplateFile {
                relative_path: PathBuf::from("chapters/conclusion.tex"),
                content: r#"\chapter{Conclusion}

\section{Summary}
Summarize your findings here.

\section{Contributions}
List the contributions of your research.

\section{Future Work}
Suggest directions for future research.
"#
                .to_string(),
            },
            TemplateFile {
                relative_path: PathBuf::from("references.bib"),
                content: empty_bib_content(),
            },
            TemplateFile {
                relative_path: PathBuf::from(".latexide.toml"),
                content: latexide_config("main.tex"),
            },
        ],
    }
}

fn beamer_template() -> LatexTemplate {
    LatexTemplate {
        name: "Beamer Presentation".to_string(),
        description: "Slideshow presentation with frames and themes".to_string(),
        category: TemplateCategory::Presentation,
        is_custom: false,
        files: vec![
            TemplateFile {
                relative_path: PathBuf::from("main.tex"),
                content: r#"\documentclass{beamer}

\usetheme{Madrid}
\usecolortheme{default}

\usepackage[utf8]{inputenc}
\usepackage{graphicx}
\usepackage{amsmath}

\title{Your Presentation Title}
\subtitle{A Brief Subtitle}
\author{Your Name}
\institute{Your Institution}
\date{\today}

\begin{document}

\begin{frame}
\titlepage
\end{frame}

\begin{frame}{Outline}
\tableofcontents
\end{frame}

\section{Introduction}

\begin{frame}{Introduction}
\begin{itemize}
    \item First point
    \item Second point
    \item Third point
\end{itemize}
\end{frame}

\section{Main Content}

\begin{frame}{Key Concepts}
\begin{block}{Definition}
A key concept is defined here.
\end{block}

\begin{alertblock}{Important}
This is an important note.
\end{alertblock}

\begin{exampleblock}{Example}
Here is an example.
\end{exampleblock}
\end{frame}

\begin{frame}{Data and Results}
\begin{columns}
\column{0.5\textwidth}
Left column content goes here.

\column{0.5\textwidth}
Right column content goes here.
\end{columns}
\end{frame}

\section{Conclusion}

\begin{frame}{Conclusion}
\begin{itemize}
    \item Summary point one
    \item Summary point two
    \item Future directions
\end{itemize}
\end{frame}

\begin{frame}{Questions}
\centering
\Large Thank you! \\[1em]
\normalsize Questions?
\end{frame}

\end{document}
"#
                .to_string(),
            },
            TemplateFile {
                relative_path: PathBuf::from("references.bib"),
                content: empty_bib_content(),
            },
            TemplateFile {
                relative_path: PathBuf::from(".latexide.toml"),
                content: latexide_config("main.tex"),
            },
        ],
    }
}

fn letter_template() -> LatexTemplate {
    LatexTemplate {
        name: "Letter".to_string(),
        description: "Formal letter with signature, address, and letter body".to_string(),
        category: TemplateCategory::Correspondence,
        is_custom: false,
        files: vec![
            TemplateFile {
                relative_path: PathBuf::from("main.tex"),
                content: r#"\documentclass{letter}

\usepackage[utf8]{inputenc}
\usepackage[T1]{fontenc}
\usepackage[margin=1in]{geometry}

\signature{Your Name}
\address{Your Street Address \\ Your City, State ZIP \\ Your Country}

\begin{document}

\begin{letter}{Recipient Name \\ Recipient Street Address \\ Recipient City, State ZIP \\ Recipient Country}

\opening{Dear Sir or Madam,}

I am writing to inform you about...

This is the body of the letter. You can write multiple paragraphs here to convey your message clearly and professionally.

Please do not hesitate to contact me if you have any questions or require further information.

\closing{Sincerely,}

\encl{Enclosed documents list}
\cc{Carbon copy recipients}

\end{letter}

\end{document}
"#
                .to_string(),
            },
            TemplateFile {
                relative_path: PathBuf::from(".latexide.toml"),
                content: latexide_config("main.tex"),
            },
        ],
    }
}

fn parse_category(value: &str) -> TemplateCategory {
    match value.to_lowercase().as_str() {
        "academic" => TemplateCategory::Academic,
        "presentation" => TemplateCategory::Presentation,
        "correspondence" => TemplateCategory::Correspondence,
        _ => TemplateCategory::Document,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    #[test]
    fn test_builtin_templates_count() {
        let templates = builtin_templates();
        assert_eq!(templates.len(), 6, "expected exactly 6 builtin templates");
    }

    #[test]
    fn test_builtin_templates_all_have_non_empty_content() {
        for template in builtin_templates() {
            assert!(
                !template.files.is_empty(),
                "template '{}' should have at least one file",
                template.name
            );
            let has_non_empty = template.files.iter().any(|file| !file.content.is_empty());
            assert!(
                has_non_empty,
                "template '{}' should have at least one file with non-empty content",
                template.name
            );
        }
    }

    #[test]
    fn test_builtin_templates_all_have_names() {
        for template in builtin_templates() {
            assert!(
                !template.name.is_empty(),
                "every builtin template must have a non-empty name"
            );
        }
    }

    #[test]
    fn test_builtin_templates_have_main_tex() {
        for template in builtin_templates() {
            let has_main_tex = template
                .files
                .iter()
                .any(|file| file.relative_path == PathBuf::from("main.tex"));
            assert!(
                has_main_tex,
                "template '{}' should have a main.tex file",
                template.name
            );
        }
    }

    #[test]
    fn test_builtin_templates_have_latexide_config() {
        for template in builtin_templates() {
            let has_config = template
                .files
                .iter()
                .any(|file| file.relative_path == PathBuf::from(".latexide.toml"));
            assert!(
                has_config,
                "template '{}' should have a .latexide.toml file",
                template.name
            );
        }
    }

    #[test]
    fn test_latexide_config_generates_valid_toml() {
        let config = latexide_config("main.tex");
        let parsed: toml::Table =
            toml::from_str(&config).expect("latexide_config should produce valid TOML");
        let main_value = parsed
            .get("main")
            .expect("TOML should contain a 'main' key");
        assert_eq!(
            main_value.as_str(),
            Some("main.tex"),
            "main field should be 'main.tex'"
        );
    }

    #[test]
    fn test_latexide_config_preserves_filename() {
        let config = latexide_config("thesis.tex");
        let parsed: toml::Table =
            toml::from_str(&config).expect("latexide_config should produce valid TOML");
        let main_value = parsed
            .get("main")
            .expect("TOML should contain a 'main' key");
        assert_eq!(
            main_value.as_str(),
            Some("thesis.tex"),
            "main field should be 'thesis.tex'"
        );
    }

    #[test]
    fn test_search_text_contains_name_description_category() {
        let template = LatexTemplate {
            name: "TestName".to_string(),
            description: "TestDescription".to_string(),
            category: TemplateCategory::Academic,
            files: Vec::new(),
            is_custom: false,
        };
        let text = template.search_text();
        assert!(text.contains("TestName"), "search_text should contain name");
        assert!(
            text.contains("TestDescription"),
            "search_text should contain description"
        );
        assert!(
            text.contains("Academic"),
            "search_text should contain category"
        );
    }

    #[test]
    fn test_search_text_for_each_builtin_template() {
        for template in builtin_templates() {
            let text = template.search_text();
            assert!(
                !text.is_empty(),
                "search_text for '{}' should be non-empty",
                template.name
            );
            assert!(
                text.contains(&template.name),
                "search_text for '{}' should contain the template name",
                template.name
            );
        }
    }

    #[test]
    fn test_template_categories_are_correct() {
        let templates = builtin_templates();
        let find = |name: &str| {
            templates
                .iter()
                .find(|t| t.name == name)
                .unwrap_or_else(|| panic!("template '{}' not found", name))
        };

        assert_eq!(find("Article").category, TemplateCategory::Document);
        assert_eq!(find("Report").category, TemplateCategory::Document);
        assert_eq!(find("Thesis").category, TemplateCategory::Academic);
        assert_eq!(find("IEEE Paper").category, TemplateCategory::Academic);
        assert_eq!(
            find("Beamer Presentation").category,
            TemplateCategory::Presentation
        );
        assert_eq!(find("Letter").category, TemplateCategory::Correspondence);
    }

    #[test]
    fn test_empty_bib_content_is_non_empty() {
        let content = empty_bib_content();
        assert!(
            !content.is_empty(),
            "empty_bib_content should return a non-empty string"
        );
    }

    #[test]
    fn test_builtin_templates_are_not_custom() {
        for template in builtin_templates() {
            assert!(
                !template.is_custom,
                "builtin template '{}' should not be marked as custom",
                template.name
            );
        }
    }

    #[test]
    fn test_case_insensitive_category_matching() {
        assert_eq!(parse_category("academic"), TemplateCategory::Academic);
        assert_eq!(parse_category("Academic"), TemplateCategory::Academic);
        assert_eq!(parse_category("ACADEMIC"), TemplateCategory::Academic);

        assert_eq!(
            parse_category("presentation"),
            TemplateCategory::Presentation
        );
        assert_eq!(
            parse_category("Presentation"),
            TemplateCategory::Presentation
        );
        assert_eq!(
            parse_category("PRESENTATION"),
            TemplateCategory::Presentation
        );

        assert_eq!(
            parse_category("correspondence"),
            TemplateCategory::Correspondence
        );
        assert_eq!(
            parse_category("Correspondence"),
            TemplateCategory::Correspondence
        );

        assert_eq!(parse_category("unknown"), TemplateCategory::Document);
        assert_eq!(parse_category(""), TemplateCategory::Document);
    }

    #[test]
    fn test_custom_template_loading_with_case_insensitive_category() {
        let dir = tempfile::tempdir().expect("failed to create tempdir");
        let template_dir = dir.path().join("my-template");
        std::fs::create_dir_all(&template_dir).expect("failed to create template dir");

        let config_content = "name = \"My Template\"\ndescription = \"A test\"\ncategory = \"Academic\"\n";
        let config_path = template_dir.join("template.toml");
        let mut file =
            std::fs::File::create(&config_path).expect("failed to create template.toml");
        file.write_all(config_content.as_bytes())
            .expect("failed to write template.toml");

        let main_tex_path = template_dir.join("main.tex");
        std::fs::write(&main_tex_path, "\\documentclass{article}")
            .expect("failed to write main.tex");

        let template =
            load_single_custom_template(&template_dir).expect("failed to load custom template");
        assert_eq!(template.name, "My Template");
        assert_eq!(template.category, TemplateCategory::Academic);
        assert!(template.is_custom);
    }

    #[test]
    fn test_builtin_templates_descriptions_are_non_empty() {
        for template in builtin_templates() {
            assert!(
                !template.description.is_empty(),
                "template '{}' should have a non-empty description",
                template.name
            );
        }
    }
}

fn ieee_paper_template() -> LatexTemplate {
    LatexTemplate {
        name: "IEEE Paper".to_string(),
        description: "IEEE conference or journal paper with proper formatting".to_string(),
        category: TemplateCategory::Academic,
        is_custom: false,
        files: vec![
            TemplateFile {
                relative_path: PathBuf::from("main.tex"),
                content: r#"\documentclass[conference]{IEEEtran}

\usepackage[utf8]{inputenc}
\usepackage[T1]{fontenc}
\usepackage{amsmath}
\usepackage{amssymb}
\usepackage{graphicx}
\usepackage{cite}
\usepackage{hyperref}

\begin{document}

\title{Your IEEE Paper Title}

\author{
    \IEEEauthorblockN{First Author}
    \IEEEauthorblockA{
        Department of Computer Science \\
        University Name \\
        City, Country \\
        email@example.com
    }
    \and
    \IEEEauthorblockN{Second Author}
    \IEEEauthorblockA{
        Department of Electrical Engineering \\
        University Name \\
        City, Country \\
        email2@example.com
    }
}

\maketitle

\begin{abstract}
This paper presents... Provide a concise summary of your paper in 150--250 words.
\end{abstract}

\begin{IEEEkeywords}
keyword one, keyword two, keyword three, keyword four
\end{IEEEkeywords}

\section{Introduction}
\IEEEPARstart{T}{his} paper addresses the problem of...

The remainder of this paper is organized as follows. Section~\ref{sec:related} reviews related work. Section~\ref{sec:method} describes our proposed method. Section~\ref{sec:results} presents experimental results. Finally, Section~\ref{sec:conclusion} concludes the paper.

\section{Related Work}
\label{sec:related}
Previous work in this area includes~\cite{sample_article, sample_inproceedings}.

\section{Proposed Method}
\label{sec:method}
We propose a method that...

\section{Experimental Results}
\label{sec:results}
We evaluate our approach on...

\section{Conclusion}
\label{sec:conclusion}
In this paper, we presented...

\bibliographystyle{IEEEtran}
\bibliography{references}

\end{document}
"#
                .to_string(),
            },
            TemplateFile {
                relative_path: PathBuf::from("references.bib"),
                content: r#"@article{sample_article,
    author  = {John Doe and Jane Smith},
    title   = {A Sample Article Title},
    journal = {IEEE Transactions on Example},
    year    = {2024},
    volume  = {1},
    number  = {1},
    pages   = {1--10},
}

@inproceedings{sample_inproceedings,
    author    = {Alice Johnson and Bob Williams},
    title     = {A Sample Conference Paper},
    booktitle = {Proceedings of the IEEE International Conference on Example},
    year      = {2024},
    pages     = {100--105},
}
"#
                .to_string(),
            },
            TemplateFile {
                relative_path: PathBuf::from(".latexide.toml"),
                content: latexide_config("main.tex"),
            },
        ],
    }
}
