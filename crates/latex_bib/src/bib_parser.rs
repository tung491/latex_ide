use collections::HashMap;

#[derive(Debug, Clone)]
pub struct BibEntry {
    pub entry_type: String,
    pub citation_key: String,
    pub fields: HashMap<String, String>,
}

impl BibEntry {
    pub fn author(&self) -> Option<&str> {
        self.fields.get("author").map(|s| s.as_str())
    }

    pub fn title(&self) -> Option<&str> {
        self.fields.get("title").map(|s| s.as_str())
    }

    pub fn year(&self) -> Option<&str> {
        self.fields.get("year").map(|s| s.as_str())
    }

    pub fn journal(&self) -> Option<&str> {
        self.fields.get("journal").map(|s| s.as_str())
    }

    pub fn doi(&self) -> Option<&str> {
        self.fields.get("doi").map(|s| s.as_str())
    }

    pub fn to_bibtex(&self) -> String {
        let mut result = format!("@{}{{{},\n", self.entry_type, self.citation_key);
        for (key, value) in &self.fields {
            result.push_str(&format!("  {} = {{{}}},\n", key, value));
        }
        result.push('}');
        result
    }

    pub fn display_summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(author) = self.author() {
            parts.push(shorten_authors(author));
        }
        if let Some(year) = self.year() {
            parts.push(format!("({})", year));
        }
        if let Some(title) = self.title() {
            parts.push(format!("\"{}\"", title));
        }
        if parts.is_empty() {
            self.citation_key.clone()
        } else {
            parts.join(" ")
        }
    }

    pub fn search_text(&self) -> String {
        let mut text = self.citation_key.clone();
        if let Some(author) = self.author() {
            text.push(' ');
            text.push_str(author);
        }
        if let Some(title) = self.title() {
            text.push(' ');
            text.push_str(title);
        }
        if let Some(year) = self.year() {
            text.push(' ');
            text.push_str(year);
        }
        text
    }
}

fn shorten_authors(authors: &str) -> String {
    let author_list: Vec<&str> = authors.split(" and ").collect();
    match author_list.len() {
        0 => String::new(),
        1 => author_list[0].trim().to_string(),
        2 => format!(
            "{} and {}",
            author_list[0].trim(),
            author_list[1].trim()
        ),
        _ => format!("{} et al.", author_list[0].trim()),
    }
}

pub fn parse_bib_file(content: &str) -> Vec<BibEntry> {
    let mut entries = Vec::new();
    let mut chars = content.chars().peekable();

    while let Some(&character) = chars.peek() {
        if character == '@' {
            chars.next();
            if let Some(entry) = parse_entry(&mut chars) {
                entries.push(entry);
            }
        } else {
            chars.next();
        }
    }

    entries
}

fn parse_entry(chars: &mut std::iter::Peekable<std::str::Chars>) -> Option<BibEntry> {
    let entry_type = parse_identifier(chars).to_lowercase();

    if entry_type == "comment" || entry_type == "preamble" || entry_type == "string" {
        skip_braced_block(chars);
        return None;
    }

    skip_whitespace(chars);
    if chars.peek() != Some(&'{') {
        return None;
    }
    chars.next();

    skip_whitespace(chars);
    let citation_key = parse_citation_key(chars);
    if citation_key.is_empty() {
        skip_until_matching_brace(chars);
        return None;
    }

    skip_whitespace(chars);
    if chars.peek() == Some(&',') {
        chars.next();
    }

    let fields = parse_fields(chars);

    Some(BibEntry {
        entry_type,
        citation_key,
        fields,
    })
}

fn parse_identifier(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut identifier = String::new();
    while let Some(&character) = chars.peek() {
        if character.is_alphanumeric() || character == '_' || character == '-' {
            identifier.push(character);
            chars.next();
        } else {
            break;
        }
    }
    identifier
}

fn parse_citation_key(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut key = String::new();
    while let Some(&character) = chars.peek() {
        if character == ',' || character == '}' {
            break;
        }
        if !character.is_whitespace() {
            key.push(character);
        }
        chars.next();
    }
    key
}

fn skip_whitespace(chars: &mut std::iter::Peekable<std::str::Chars>) {
    while let Some(&character) = chars.peek() {
        if character.is_whitespace() {
            chars.next();
        } else {
            break;
        }
    }
}

fn skip_braced_block(chars: &mut std::iter::Peekable<std::str::Chars>) {
    skip_whitespace(chars);
    if chars.peek() == Some(&'{') {
        chars.next();
        skip_until_matching_brace(chars);
    }
}

fn skip_until_matching_brace(chars: &mut std::iter::Peekable<std::str::Chars>) {
    let mut depth = 1;
    for character in chars.by_ref() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return;
                }
            }
            _ => {}
        }
    }
}

fn parse_fields(chars: &mut std::iter::Peekable<std::str::Chars>) -> HashMap<String, String> {
    let mut fields = HashMap::default();

    loop {
        skip_whitespace(chars);
        match chars.peek() {
            Some(&'}') => {
                chars.next();
                break;
            }
            None => break,
            _ => {}
        }

        let field_name = parse_identifier(chars).to_lowercase();
        if field_name.is_empty() {
            if chars.peek().is_some() {
                chars.next();
            }
            continue;
        }

        skip_whitespace(chars);
        if chars.peek() != Some(&'=') {
            continue;
        }
        chars.next();

        skip_whitespace(chars);
        let value = parse_field_value(chars);

        fields.insert(field_name, value);

        skip_whitespace(chars);
        if chars.peek() == Some(&',') {
            chars.next();
        }
    }

    fields
}

fn parse_field_value(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut value = String::new();
    let mut first = true;

    loop {
        skip_whitespace(chars);
        let part = match chars.peek() {
            Some(&'{') => {
                chars.next();
                parse_braced_value(chars)
            }
            Some(&'"') => {
                chars.next();
                parse_quoted_value(chars)
            }
            Some(&character) if character.is_alphanumeric() => parse_bare_value(chars),
            _ => break,
        };

        if first {
            value = part;
            first = false;
        } else {
            value.push_str(&part);
        }

        skip_whitespace(chars);
        if chars.peek() == Some(&'#') {
            chars.next();
        } else {
            break;
        }
    }

    value
}

fn parse_braced_value(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut value = String::new();
    let mut depth = 1;

    for character in chars.by_ref() {
        match character {
            '{' => {
                depth += 1;
                value.push(character);
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                value.push(character);
            }
            _ => value.push(character),
        }
    }

    value
}

fn parse_quoted_value(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut value = String::new();
    let mut depth = 0;

    for character in chars.by_ref() {
        match character {
            '"' if depth == 0 => break,
            '{' => {
                depth += 1;
                value.push(character);
            }
            '}' => {
                if depth > 0 {
                    depth -= 1;
                }
                value.push(character);
            }
            _ => value.push(character),
        }
    }

    value
}

fn parse_bare_value(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut value = String::new();
    while let Some(&character) = chars.peek() {
        if character.is_alphanumeric() || character == '_' || character == '-' {
            value.push(character);
            chars.next();
        } else {
            break;
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_basic_article() {
        let bib = r#"@article{knuth1984,
            author = {Donald E. Knuth},
            title = {Literate Programming},
            journal = {The Computer Journal},
            year = {1984},
            volume = {27},
            number = {2},
            pages = {97--111}
        }"#;

        let entries = parse_bib_file(bib);
        assert_eq!(entries.len(), 1);

        let entry = &entries[0];
        assert_eq!(entry.entry_type, "article");
        assert_eq!(entry.citation_key, "knuth1984");
        assert_eq!(entry.author(), Some("Donald E. Knuth"));
        assert_eq!(entry.title(), Some("Literate Programming"));
        assert_eq!(entry.year(), Some("1984"));
        assert_eq!(entry.journal(), Some("The Computer Journal"));
    }

    #[test]
    fn test_parse_book() {
        let bib = r#"@book{lamport1994,
            author = {Leslie Lamport},
            title = {LaTeX: A Document Preparation System},
            publisher = {Addison-Wesley},
            year = {1994},
            edition = {2nd}
        }"#;

        let entries = parse_bib_file(bib);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].entry_type, "book");
        assert_eq!(entries[0].citation_key, "lamport1994");
        assert_eq!(entries[0].author(), Some("Leslie Lamport"));
    }

    #[test]
    fn test_parse_quoted_values() {
        let bib = r#"@article{key1,
            author = "John Smith",
            title = "A Great Paper",
            year = "2023"
        }"#;

        let entries = parse_bib_file(bib);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].author(), Some("John Smith"));
        assert_eq!(entries[0].title(), Some("A Great Paper"));
        assert_eq!(entries[0].year(), Some("2023"));
    }

    #[test]
    fn test_parse_nested_braces() {
        let bib = r#"@article{key2,
            title = {A {LaTeX} Tutorial for {Beginners}},
            author = {Jane Doe},
            year = {2020}
        }"#;

        let entries = parse_bib_file(bib);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].title(),
            Some("A {LaTeX} Tutorial for {Beginners}")
        );
    }

    #[test]
    fn test_parse_multiple_entries() {
        let bib = r#"
        @article{entry1,
            author = {Author One},
            title = {Paper One},
            year = {2020}
        }

        @inproceedings{entry2,
            author = {Author Two},
            title = {Paper Two},
            year = {2021},
            booktitle = {Conference Proceedings}
        }

        @misc{entry3,
            author = {Author Three},
            title = {A Misc Entry},
            year = {2022}
        }
        "#;

        let entries = parse_bib_file(bib);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].citation_key, "entry1");
        assert_eq!(entries[1].citation_key, "entry2");
        assert_eq!(entries[2].citation_key, "entry3");
        assert_eq!(entries[1].entry_type, "inproceedings");
    }

    #[test]
    fn test_parse_comment_and_preamble() {
        let bib = r#"
        @comment{This is a comment}

        @preamble{"Some preamble text"}

        @string{mykey = {Some String}}

        @article{actual_entry,
            author = {Real Author},
            title = {Real Paper},
            year = {2023}
        }
        "#;

        let entries = parse_bib_file(bib);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].citation_key, "actual_entry");
    }

    #[test]
    fn test_parse_field_concatenation() {
        let bib = r#"@article{concat_test,
            author = {First} # { and } # {Second},
            title = {Title},
            year = {2023}
        }"#;

        let entries = parse_bib_file(bib);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].author(), Some("First and Second"));
    }

    #[test]
    fn test_parse_empty_content() {
        let entries = parse_bib_file("");
        assert!(entries.is_empty());
    }

    #[test]
    fn test_parse_entry_types() {
        let bib = r#"
        @phdthesis{phd1,
            author = {Student Name},
            title = {My Thesis},
            school = {University},
            year = {2023}
        }
        "#;

        let entries = parse_bib_file(bib);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].entry_type, "phdthesis");
    }

    #[test]
    fn test_display_summary() {
        let entry = BibEntry {
            entry_type: "article".to_string(),
            citation_key: "smith2023".to_string(),
            fields: HashMap::from_iter([
                ("author".to_string(), "John Smith".to_string()),
                ("title".to_string(), "A Great Paper".to_string()),
                ("year".to_string(), "2023".to_string()),
            ]),
        };

        let summary = entry.display_summary();
        assert!(summary.contains("John Smith"));
        assert!(summary.contains("2023"));
        assert!(summary.contains("A Great Paper"));
    }

    #[test]
    fn test_display_summary_multiple_authors() {
        let entry = BibEntry {
            entry_type: "article".to_string(),
            citation_key: "multi2023".to_string(),
            fields: HashMap::from_iter([
                (
                    "author".to_string(),
                    "Alice Jones and Bob Smith and Carol Davis".to_string(),
                ),
                ("title".to_string(), "Collaborative Work".to_string()),
                ("year".to_string(), "2023".to_string()),
            ]),
        };

        let summary = entry.display_summary();
        assert!(summary.contains("Alice Jones et al."));
    }

    #[test]
    fn test_search_text() {
        let entry = BibEntry {
            entry_type: "article".to_string(),
            citation_key: "test2023".to_string(),
            fields: HashMap::from_iter([
                ("author".to_string(), "John Doe".to_string()),
                ("title".to_string(), "Test Paper".to_string()),
                ("year".to_string(), "2023".to_string()),
            ]),
        };

        let text = entry.search_text();
        assert!(text.contains("test2023"));
        assert!(text.contains("John Doe"));
        assert!(text.contains("Test Paper"));
        assert!(text.contains("2023"));
    }

    #[test]
    fn test_parse_bare_numeric_year() {
        let bib = r#"@article{bare_year,
            author = {Author},
            title = {Title},
            year = 2023
        }"#;

        let entries = parse_bib_file(bib);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].year(), Some("2023"));
    }

    #[test]
    fn test_parse_case_insensitive_entry_type() {
        let bib = r#"@Article{upper_case,
            Author = {Case Test},
            Title = {Case Sensitivity},
            Year = {2023}
        }"#;

        let entries = parse_bib_file(bib);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].entry_type, "article");
        assert_eq!(entries[0].author(), Some("Case Test"));
        assert_eq!(entries[0].title(), Some("Case Sensitivity"));
    }

    #[test]
    fn test_shorten_authors_single() {
        assert_eq!(shorten_authors("John Smith"), "John Smith");
    }

    #[test]
    fn test_shorten_authors_two() {
        assert_eq!(
            shorten_authors("John Smith and Jane Doe"),
            "John Smith and Jane Doe"
        );
    }

    #[test]
    fn test_shorten_authors_many() {
        assert_eq!(
            shorten_authors("John Smith and Jane Doe and Bob Jones"),
            "John Smith et al."
        );
    }
}
