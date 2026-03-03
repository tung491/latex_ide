use collections::HashSet;

#[derive(Clone, Debug)]
pub struct LatexSnippet {
    pub trigger: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub snippet_text: &'static str,
    pub required_packages: &'static [&'static str],
}

impl LatexSnippet {
    const fn new(
        trigger: &'static str,
        label: &'static str,
        description: &'static str,
        snippet_text: &'static str,
        required_packages: &'static [&'static str],
    ) -> Self {
        Self {
            trigger,
            label,
            description,
            snippet_text,
            required_packages,
        }
    }

    pub fn is_available(&self, loaded_packages: &HashSet<String>) -> bool {
        self.required_packages
            .iter()
            .all(|package| loaded_packages.contains(*package))
    }
}

pub const COMMAND_SNIPPETS: &[LatexSnippet] = &[
    // Document structure
    LatexSnippet::new(
        "\\documentclass",
        "\\documentclass{}",
        "Document class declaration",
        "\\documentclass{$1}",
        &[],
    ),
    LatexSnippet::new(
        "\\usepackage",
        "\\usepackage{}",
        "Import a package",
        "\\usepackage{$1}",
        &[],
    ),
    LatexSnippet::new(
        "\\begin",
        "\\begin{}...\\end{}",
        "Begin/end environment block",
        "\\begin{$1}\n\t$0\n\\end{$1}",
        &[],
    ),
    // Sectioning
    LatexSnippet::new("\\part", "\\part{}", "Part heading", "\\part{$1}", &[]),
    LatexSnippet::new(
        "\\chapter",
        "\\chapter{}",
        "Chapter heading",
        "\\chapter{$1}",
        &[],
    ),
    LatexSnippet::new(
        "\\section",
        "\\section{}",
        "Section heading",
        "\\section{$1}",
        &[],
    ),
    LatexSnippet::new(
        "\\subsection",
        "\\subsection{}",
        "Subsection heading",
        "\\subsection{$1}",
        &[],
    ),
    LatexSnippet::new(
        "\\subsubsection",
        "\\subsubsection{}",
        "Subsubsection heading",
        "\\subsubsection{$1}",
        &[],
    ),
    LatexSnippet::new(
        "\\paragraph",
        "\\paragraph{}",
        "Paragraph heading",
        "\\paragraph{$1}",
        &[],
    ),
    // Text formatting
    LatexSnippet::new("\\textbf", "\\textbf{}", "Bold text", "\\textbf{$1}", &[]),
    LatexSnippet::new("\\textit", "\\textit{}", "Italic text", "\\textit{$1}", &[]),
    LatexSnippet::new("\\emph", "\\emph{}", "Emphasized text", "\\emph{$1}", &[]),
    LatexSnippet::new(
        "\\underline",
        "\\underline{}",
        "Underlined text",
        "\\underline{$1}",
        &[],
    ),
    LatexSnippet::new(
        "\\texttt",
        "\\texttt{}",
        "Typewriter text",
        "\\texttt{$1}",
        &[],
    ),
    LatexSnippet::new(
        "\\textsc",
        "\\textsc{}",
        "Small caps text",
        "\\textsc{$1}",
        &[],
    ),
    // References and labels
    LatexSnippet::new("\\label", "\\label{}", "Define a label", "\\label{$1}", &[]),
    LatexSnippet::new("\\ref", "\\ref{}", "Reference a label", "\\ref{$1}", &[]),
    LatexSnippet::new(
        "\\pageref",
        "\\pageref{}",
        "Reference page of a label",
        "\\pageref{$1}",
        &[],
    ),
    LatexSnippet::new("\\cite", "\\cite{}", "Cite a reference", "\\cite{$1}", &[]),
    LatexSnippet::new(
        "\\footnote",
        "\\footnote{}",
        "Insert a footnote",
        "\\footnote{$1}",
        &[],
    ),
    // Math (base LaTeX)
    LatexSnippet::new("\\frac", "\\frac{}{}", "Fraction", "\\frac{$1}{$2}", &[]),
    LatexSnippet::new("\\sqrt", "\\sqrt{}", "Square root", "\\sqrt{$1}", &[]),
    LatexSnippet::new("\\sum", "\\sum_{}^{}", "Summation", "\\sum_{$1}^{$2}", &[]),
    LatexSnippet::new("\\prod", "\\prod_{}^{}", "Product", "\\prod_{$1}^{$2}", &[]),
    LatexSnippet::new("\\int", "\\int_{}^{}", "Integral", "\\int_{$1}^{$2}", &[]),
    LatexSnippet::new("\\lim", "\\lim_{}", "Limit", "\\lim_{$1}", &[]),
    LatexSnippet::new("\\infty", "\\infty", "Infinity symbol", "\\infty", &[]),
    LatexSnippet::new(
        "\\partial",
        "\\partial",
        "Partial derivative symbol",
        "\\partial",
        &[],
    ),
    LatexSnippet::new(
        "\\nabla",
        "\\nabla",
        "Nabla/gradient symbol",
        "\\nabla",
        &[],
    ),
    // Greek letters
    LatexSnippet::new("\\alpha", "\\alpha", "Greek letter alpha", "\\alpha", &[]),
    LatexSnippet::new("\\beta", "\\beta", "Greek letter beta", "\\beta", &[]),
    LatexSnippet::new("\\gamma", "\\gamma", "Greek letter gamma", "\\gamma", &[]),
    LatexSnippet::new("\\delta", "\\delta", "Greek letter delta", "\\delta", &[]),
    LatexSnippet::new(
        "\\epsilon",
        "\\epsilon",
        "Greek letter epsilon",
        "\\epsilon",
        &[],
    ),
    LatexSnippet::new("\\zeta", "\\zeta", "Greek letter zeta", "\\zeta", &[]),
    LatexSnippet::new("\\eta", "\\eta", "Greek letter eta", "\\eta", &[]),
    LatexSnippet::new("\\theta", "\\theta", "Greek letter theta", "\\theta", &[]),
    LatexSnippet::new("\\iota", "\\iota", "Greek letter iota", "\\iota", &[]),
    LatexSnippet::new("\\kappa", "\\kappa", "Greek letter kappa", "\\kappa", &[]),
    LatexSnippet::new(
        "\\lambda",
        "\\lambda",
        "Greek letter lambda",
        "\\lambda",
        &[],
    ),
    LatexSnippet::new("\\mu", "\\mu", "Greek letter mu", "\\mu", &[]),
    LatexSnippet::new("\\nu", "\\nu", "Greek letter nu", "\\nu", &[]),
    LatexSnippet::new("\\xi", "\\xi", "Greek letter xi", "\\xi", &[]),
    LatexSnippet::new("\\pi", "\\pi", "Greek letter pi", "\\pi", &[]),
    LatexSnippet::new("\\rho", "\\rho", "Greek letter rho", "\\rho", &[]),
    LatexSnippet::new("\\sigma", "\\sigma", "Greek letter sigma", "\\sigma", &[]),
    LatexSnippet::new("\\tau", "\\tau", "Greek letter tau", "\\tau", &[]),
    LatexSnippet::new(
        "\\upsilon",
        "\\upsilon",
        "Greek letter upsilon",
        "\\upsilon",
        &[],
    ),
    LatexSnippet::new("\\phi", "\\phi", "Greek letter phi", "\\phi", &[]),
    LatexSnippet::new("\\chi", "\\chi", "Greek letter chi", "\\chi", &[]),
    LatexSnippet::new("\\psi", "\\psi", "Greek letter psi", "\\psi", &[]),
    LatexSnippet::new("\\omega", "\\omega", "Greek letter omega", "\\omega", &[]),
    // Uppercase Greek
    LatexSnippet::new("\\Gamma", "\\Gamma", "Greek letter Gamma", "\\Gamma", &[]),
    LatexSnippet::new("\\Delta", "\\Delta", "Greek letter Delta", "\\Delta", &[]),
    LatexSnippet::new("\\Theta", "\\Theta", "Greek letter Theta", "\\Theta", &[]),
    LatexSnippet::new(
        "\\Lambda",
        "\\Lambda",
        "Greek letter Lambda",
        "\\Lambda",
        &[],
    ),
    LatexSnippet::new("\\Xi", "\\Xi", "Greek letter Xi", "\\Xi", &[]),
    LatexSnippet::new("\\Pi", "\\Pi", "Greek letter Pi", "\\Pi", &[]),
    LatexSnippet::new("\\Sigma", "\\Sigma", "Greek letter Sigma", "\\Sigma", &[]),
    LatexSnippet::new("\\Phi", "\\Phi", "Greek letter Phi", "\\Phi", &[]),
    LatexSnippet::new("\\Psi", "\\Psi", "Greek letter Psi", "\\Psi", &[]),
    LatexSnippet::new("\\Omega", "\\Omega", "Greek letter Omega", "\\Omega", &[]),
    // Math operators and symbols
    LatexSnippet::new("\\cdot", "\\cdot", "Centered dot", "\\cdot", &[]),
    LatexSnippet::new("\\times", "\\times", "Multiplication sign", "\\times", &[]),
    LatexSnippet::new("\\div", "\\div", "Division sign", "\\div", &[]),
    LatexSnippet::new("\\leq", "\\leq", "Less than or equal", "\\leq", &[]),
    LatexSnippet::new("\\geq", "\\geq", "Greater than or equal", "\\geq", &[]),
    LatexSnippet::new("\\neq", "\\neq", "Not equal", "\\neq", &[]),
    LatexSnippet::new(
        "\\approx",
        "\\approx",
        "Approximately equal",
        "\\approx",
        &[],
    ),
    LatexSnippet::new("\\equiv", "\\equiv", "Equivalent to", "\\equiv", &[]),
    LatexSnippet::new("\\subset", "\\subset", "Subset", "\\subset", &[]),
    LatexSnippet::new("\\supset", "\\supset", "Superset", "\\supset", &[]),
    LatexSnippet::new("\\in", "\\in", "Element of", "\\in", &[]),
    LatexSnippet::new("\\notin", "\\notin", "Not element of", "\\notin", &[]),
    LatexSnippet::new("\\cup", "\\cup", "Union", "\\cup", &[]),
    LatexSnippet::new("\\cap", "\\cap", "Intersection", "\\cap", &[]),
    LatexSnippet::new("\\forall", "\\forall", "For all", "\\forall", &[]),
    LatexSnippet::new("\\exists", "\\exists", "Exists", "\\exists", &[]),
    LatexSnippet::new(
        "\\rightarrow",
        "\\rightarrow",
        "Right arrow",
        "\\rightarrow",
        &[],
    ),
    LatexSnippet::new(
        "\\leftarrow",
        "\\leftarrow",
        "Left arrow",
        "\\leftarrow",
        &[],
    ),
    LatexSnippet::new(
        "\\Rightarrow",
        "\\Rightarrow",
        "Double right arrow",
        "\\Rightarrow",
        &[],
    ),
    LatexSnippet::new(
        "\\Leftarrow",
        "\\Leftarrow",
        "Double left arrow",
        "\\Leftarrow",
        &[],
    ),
    LatexSnippet::new("\\ldots", "\\ldots", "Ellipsis (low)", "\\ldots", &[]),
    LatexSnippet::new("\\cdots", "\\cdots", "Ellipsis (centered)", "\\cdots", &[]),
    // Misc
    LatexSnippet::new("\\input", "\\input{}", "Include a file", "\\input{$1}", &[]),
    LatexSnippet::new(
        "\\include",
        "\\include{}",
        "Include a file (with \\clearpage)",
        "\\include{$1}",
        &[],
    ),
    LatexSnippet::new(
        "\\bibliography",
        "\\bibliography{}",
        "Bibliography database",
        "\\bibliography{$1}",
        &[],
    ),
    LatexSnippet::new(
        "\\bibliographystyle",
        "\\bibliographystyle{}",
        "Bibliography style",
        "\\bibliographystyle{$1}",
        &[],
    ),
    LatexSnippet::new(
        "\\caption",
        "\\caption{}",
        "Figure or table caption",
        "\\caption{$1}",
        &[],
    ),
    LatexSnippet::new("\\item", "\\item", "List item", "\\item $1", &[]),
    // Package-dependent: amsmath
    LatexSnippet::new(
        "\\mathbb",
        "\\mathbb{}",
        "Blackboard bold (amsmath)",
        "\\mathbb{$1}",
        &["amsmath"],
    ),
    LatexSnippet::new(
        "\\mathcal",
        "\\mathcal{}",
        "Calligraphic font (amsmath)",
        "\\mathcal{$1}",
        &["amsmath"],
    ),
    LatexSnippet::new(
        "\\mathfrak",
        "\\mathfrak{}",
        "Fraktur font (amsmath)",
        "\\mathfrak{$1}",
        &["amsmath"],
    ),
    LatexSnippet::new(
        "\\text",
        "\\text{}",
        "Text in math mode (amsmath)",
        "\\text{$1}",
        &["amsmath"],
    ),
    // Package-dependent: hyperref
    LatexSnippet::new(
        "\\href",
        "\\href{}{}",
        "Hyperlink (hyperref)",
        "\\href{$1}{$2}",
        &["hyperref"],
    ),
    LatexSnippet::new(
        "\\url",
        "\\url{}",
        "URL (hyperref)",
        "\\url{$1}",
        &["hyperref"],
    ),
    LatexSnippet::new(
        "\\autoref",
        "\\autoref{}",
        "Auto-named reference (hyperref)",
        "\\autoref{$1}",
        &["hyperref"],
    ),
    // Package-dependent: graphicx
    LatexSnippet::new(
        "\\includegraphics",
        "\\includegraphics[]{}",
        "Include image (graphicx)",
        "\\includegraphics[$1]{$2}",
        &["graphicx"],
    ),
    // Package-dependent: cleveref
    LatexSnippet::new(
        "\\cref",
        "\\cref{}",
        "Clever reference (cleveref)",
        "\\cref{$1}",
        &["cleveref"],
    ),
    LatexSnippet::new(
        "\\Cref",
        "\\Cref{}",
        "Clever reference capitalized (cleveref)",
        "\\Cref{$1}",
        &["cleveref"],
    ),
    // Package-dependent: amsmath (eqref)
    LatexSnippet::new(
        "\\eqref",
        "\\eqref{}",
        "Equation reference (amsmath)",
        "\\eqref{$1}",
        &["amsmath"],
    ),
];

#[derive(Clone, Debug)]
pub struct EnvironmentSnippet {
    pub name: &'static str,
    pub description: &'static str,
    pub body: &'static str,
    pub required_packages: &'static [&'static str],
}

impl EnvironmentSnippet {
    const fn new(
        name: &'static str,
        description: &'static str,
        body: &'static str,
        required_packages: &'static [&'static str],
    ) -> Self {
        Self {
            name,
            description,
            body,
            required_packages,
        }
    }

    pub fn is_available(&self, loaded_packages: &HashSet<String>) -> bool {
        self.required_packages
            .iter()
            .all(|package| loaded_packages.contains(*package))
    }
}

pub const ENVIRONMENT_SNIPPETS: &[EnvironmentSnippet] = &[
    // Base LaTeX environments
    EnvironmentSnippet::new(
        "document",
        "Document body",
        "\\begin{document}\n\t$0\n\\end{document}",
        &[],
    ),
    EnvironmentSnippet::new(
        "equation",
        "Numbered equation",
        "\\begin{equation}\n\t$0\n\\end{equation}",
        &[],
    ),
    EnvironmentSnippet::new(
        "equation*",
        "Unnumbered equation",
        "\\begin{equation*}\n\t$0\n\\end{equation*}",
        &[],
    ),
    EnvironmentSnippet::new(
        "figure",
        "Figure float",
        "\\begin{figure}[$1]\n\t\\centering\n\t$0\n\t\\caption{$2}\n\t\\label{fig:$3}\n\\end{figure}",
        &[],
    ),
    EnvironmentSnippet::new(
        "table",
        "Table float",
        "\\begin{table}[$1]\n\t\\centering\n\t\\caption{$2}\n\t\\label{tab:$3}\n\t\\begin{tabular}{$4}\n\t\t$0\n\t\\end{tabular}\n\\end{table}",
        &[],
    ),
    EnvironmentSnippet::new(
        "tabular",
        "Tabular data",
        "\\begin{tabular}{$1}\n\t$0\n\\end{tabular}",
        &[],
    ),
    EnvironmentSnippet::new(
        "itemize",
        "Bulleted list",
        "\\begin{itemize}\n\t\\item $0\n\\end{itemize}",
        &[],
    ),
    EnvironmentSnippet::new(
        "enumerate",
        "Numbered list",
        "\\begin{enumerate}\n\t\\item $0\n\\end{enumerate}",
        &[],
    ),
    EnvironmentSnippet::new(
        "description",
        "Description list",
        "\\begin{description}\n\t\\item[$1] $0\n\\end{description}",
        &[],
    ),
    EnvironmentSnippet::new(
        "abstract",
        "Abstract",
        "\\begin{abstract}\n\t$0\n\\end{abstract}",
        &[],
    ),
    EnvironmentSnippet::new(
        "center",
        "Centered content",
        "\\begin{center}\n\t$0\n\\end{center}",
        &[],
    ),
    EnvironmentSnippet::new(
        "verbatim",
        "Verbatim text",
        "\\begin{verbatim}\n$0\n\\end{verbatim}",
        &[],
    ),
    EnvironmentSnippet::new(
        "minipage",
        "Mini page",
        "\\begin{minipage}{$1}\n\t$0\n\\end{minipage}",
        &[],
    ),
    EnvironmentSnippet::new(
        "array",
        "Math array",
        "\\begin{array}{$1}\n\t$0\n\\end{array}",
        &[],
    ),
    EnvironmentSnippet::new(
        "matrix",
        "Matrix (no delimiters)",
        "\\begin{matrix}\n\t$0\n\\end{matrix}",
        &[],
    ),
    EnvironmentSnippet::new(
        "cases",
        "Piecewise function",
        "\\begin{cases}\n\t$1 & $2 \\\\\\\\\n\t$0\n\\end{cases}",
        &[],
    ),
    // amsmath environments
    EnvironmentSnippet::new(
        "align",
        "Aligned equations (amsmath)",
        "\\begin{align}\n\t$0\n\\end{align}",
        &["amsmath"],
    ),
    EnvironmentSnippet::new(
        "align*",
        "Aligned equations unnumbered (amsmath)",
        "\\begin{align*}\n\t$0\n\\end{align*}",
        &["amsmath"],
    ),
    EnvironmentSnippet::new(
        "gather",
        "Gathered equations (amsmath)",
        "\\begin{gather}\n\t$0\n\\end{gather}",
        &["amsmath"],
    ),
    EnvironmentSnippet::new(
        "gather*",
        "Gathered equations unnumbered (amsmath)",
        "\\begin{gather*}\n\t$0\n\\end{gather*}",
        &["amsmath"],
    ),
    EnvironmentSnippet::new(
        "multline",
        "Multi-line equation (amsmath)",
        "\\begin{multline}\n\t$0\n\\end{multline}",
        &["amsmath"],
    ),
    EnvironmentSnippet::new(
        "multline*",
        "Multi-line equation unnumbered (amsmath)",
        "\\begin{multline*}\n\t$0\n\\end{multline*}",
        &["amsmath"],
    ),
    EnvironmentSnippet::new(
        "pmatrix",
        "Parenthesized matrix (amsmath)",
        "\\begin{pmatrix}\n\t$0\n\\end{pmatrix}",
        &["amsmath"],
    ),
    EnvironmentSnippet::new(
        "bmatrix",
        "Bracketed matrix (amsmath)",
        "\\begin{bmatrix}\n\t$0\n\\end{bmatrix}",
        &["amsmath"],
    ),
    EnvironmentSnippet::new(
        "vmatrix",
        "Determinant matrix (amsmath)",
        "\\begin{vmatrix}\n\t$0\n\\end{vmatrix}",
        &["amsmath"],
    ),
    // amsthm environments
    EnvironmentSnippet::new(
        "theorem",
        "Theorem",
        "\\begin{theorem}\n\t$0\n\\end{theorem}",
        &["amsthm"],
    ),
    EnvironmentSnippet::new(
        "lemma",
        "Lemma",
        "\\begin{lemma}\n\t$0\n\\end{lemma}",
        &["amsthm"],
    ),
    EnvironmentSnippet::new(
        "proof",
        "Proof",
        "\\begin{proof}\n\t$0\n\\end{proof}",
        &["amsthm"],
    ),
    EnvironmentSnippet::new(
        "corollary",
        "Corollary",
        "\\begin{corollary}\n\t$0\n\\end{corollary}",
        &["amsthm"],
    ),
    EnvironmentSnippet::new(
        "definition",
        "Definition",
        "\\begin{definition}\n\t$0\n\\end{definition}",
        &["amsthm"],
    ),
    // listings package
    EnvironmentSnippet::new(
        "lstlisting",
        "Code listing (listings)",
        "\\begin{lstlisting}[$1]\n$0\n\\end{lstlisting}",
        &["listings"],
    ),
    // tikz package
    EnvironmentSnippet::new(
        "tikzpicture",
        "TikZ picture (tikz)",
        "\\begin{tikzpicture}\n\t$0\n\\end{tikzpicture}",
        &["tikz"],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_snippet_availability_no_packages() {
        let empty_packages = HashSet::default();
        let section = COMMAND_SNIPPETS
            .iter()
            .find(|s| s.trigger == "\\section")
            .expect("section snippet should exist");
        assert!(section.is_available(&empty_packages));

        let mathbb = COMMAND_SNIPPETS
            .iter()
            .find(|s| s.trigger == "\\mathbb")
            .expect("mathbb snippet should exist");
        assert!(!mathbb.is_available(&empty_packages));
    }

    #[test]
    fn test_snippet_availability_with_packages() {
        let mut packages = HashSet::default();
        packages.insert("amsmath".to_string());

        let mathbb = COMMAND_SNIPPETS
            .iter()
            .find(|s| s.trigger == "\\mathbb")
            .expect("mathbb snippet should exist");
        assert!(mathbb.is_available(&packages));

        let href = COMMAND_SNIPPETS
            .iter()
            .find(|s| s.trigger == "\\href")
            .expect("href snippet should exist");
        assert!(!href.is_available(&packages));
    }

    #[test]
    fn test_environment_availability() {
        let empty_packages = HashSet::default();

        let itemize = ENVIRONMENT_SNIPPETS
            .iter()
            .find(|e| e.name == "itemize")
            .expect("itemize environment should exist");
        assert!(itemize.is_available(&empty_packages));

        let align = ENVIRONMENT_SNIPPETS
            .iter()
            .find(|e| e.name == "align")
            .expect("align environment should exist");
        assert!(!align.is_available(&empty_packages));

        let mut packages = HashSet::default();
        packages.insert("amsmath".to_string());
        assert!(align.is_available(&packages));
    }

    #[test]
    fn test_all_snippets_have_required_fields() {
        for snippet in COMMAND_SNIPPETS {
            assert!(
                !snippet.trigger.is_empty(),
                "Snippet trigger should not be empty"
            );
            assert!(
                !snippet.label.is_empty(),
                "Snippet label should not be empty for {}",
                snippet.trigger
            );
            assert!(
                !snippet.snippet_text.is_empty(),
                "Snippet text should not be empty for {}",
                snippet.trigger
            );
            assert!(
                snippet.trigger.starts_with('\\'),
                "Command snippet trigger should start with backslash: {}",
                snippet.trigger
            );
        }

        for env in ENVIRONMENT_SNIPPETS {
            assert!(!env.name.is_empty(), "Environment name should not be empty");
            assert!(
                env.body.contains("\\begin{"),
                "Environment body should contain \\begin for {}",
                env.name
            );
            assert!(
                env.body.contains("\\end{"),
                "Environment body should contain \\end for {}",
                env.name
            );
        }
    }
}
