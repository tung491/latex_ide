use futures::AsyncReadExt as _;
use http_client::{AsyncBody, HttpRequestExt as _, RedirectPolicy};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use regex::Regex;
use std::sync::{Arc, LazyLock};

/// Information about a paper fetched from an external API (DOI, arXiv, Semantic Scholar).
#[derive(Debug, Clone)]
pub struct PaperInfo {
    pub title: String,
    pub authors: String,
    pub year: String,
    pub abstract_text: String,
    pub doi: Option<String>,
    pub arxiv_id: Option<String>,
    pub bibtex: Option<String>,
}

// --- URL Encoding ---

/// RFC 3986 unreserved characters encode set: preserves alphanumerics, '-', '_', '.', '~'.
const QUERY_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Percent-encodes a query string for use in URL query parameters,
/// converting spaces to '+' for application/x-www-form-urlencoded compatibility.
pub fn url_encode_query(query: &str) -> String {
    utf8_percent_encode(query, QUERY_ENCODE_SET)
        .to_string()
        .replace("%20", "+")
}

// --- XML Parsing ---

/// Extracts all text content matching `<tag ...>content</tag>` from XML.
/// Returns `None` if no matches are found.
pub fn extract_xml_element(xml: &str, tag: &str) -> Option<Vec<String>> {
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

/// Extracts inner tag content from within each outer tag element.
/// For example, with `outer_tag="author"` and `inner_tag="name"`, extracts
/// all `<name>` values nested inside each `<author>` block.
pub fn extract_xml_elements_nested(xml: &str, outer_tag: &str, inner_tag: &str) -> Vec<String> {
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

// --- Citation Key & BibTeX Utilities ---

/// Generates a citation key from BibTeX-format authors ("Last1 and Last2"), year,
/// and optionally an arXiv ID. Falls back to `"arxiv_{id}"` or `"unknown"`.
pub fn generate_citation_key(authors: &str, year: &str, arxiv_id: Option<&str>) -> String {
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

/// Generates a BibTeX `@article` entry from individual field values.
/// Authors should be comma-separated display format; they will be converted
/// to BibTeX "and"-separated format internally.
pub fn generate_bibtex_from_paper(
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

/// Extracts a field value from a BibTeX entry using regex.
/// Matches patterns like `field = {value}` (case-insensitive).
pub fn extract_bibtex_field(bibtex: &str, field: &str) -> Option<String> {
    let pattern = format!(r"(?i){}\s*=\s*\{{([^}}]+)\}}", regex::escape(field));
    Regex::new(&pattern)
        .ok()
        .and_then(|re| re.captures(bibtex))
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
}

/// Extracts the citation key from a BibTeX entry string (e.g., `@article{smith2023, ...}`).
pub fn extract_citation_key(bibtex: &str) -> String {
    static CITE_KEY_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"@\w+\{([^,]+),").expect("valid regex"));

    CITE_KEY_RE
        .captures(bibtex)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

/// Parses arXiv Atom XML into a BibTeX `@article` entry string.
pub fn parse_arxiv_atom_to_bibtex(xml: &str, arxiv_id: &str) -> anyhow::Result<String> {
    let title = extract_xml_element(xml, "title")
        .map(|titles| titles.into_iter().last().unwrap_or_default())
        .unwrap_or_default();

    let authors = extract_xml_elements_nested(xml, "author", "name");
    let author_string = authors.join(" and ");

    let year = extract_xml_element(xml, "published")
        .and_then(|dates| dates.into_iter().next())
        .and_then(|date| date.get(..4).map(|s| s.to_string()))
        .unwrap_or_default();

    let summary = extract_xml_element(xml, "summary")
        .and_then(|summaries| summaries.into_iter().next())
        .unwrap_or_default()
        .trim()
        .to_string();

    if title.is_empty() && author_string.is_empty() {
        anyhow::bail!("Could not parse arXiv response for ID: {}", arxiv_id);
    }

    let citation_key = generate_citation_key(&author_string, &year, Some(arxiv_id));

    let mut bibtex = format!("@article{{{},\n", citation_key);
    bibtex.push_str(&format!("  title = {{{}}},\n", title));
    if !author_string.is_empty() {
        bibtex.push_str(&format!("  author = {{{}}},\n", author_string));
    }
    if !year.is_empty() {
        bibtex.push_str(&format!("  year = {{{}}},\n", year));
    }
    bibtex.push_str(&format!("  eprint = {{{}}},\n", arxiv_id));
    bibtex.push_str("  archiveprefix = {arXiv},\n");
    if !summary.is_empty() {
        bibtex.push_str(&format!(
            "  abstract = {{{}}},\n",
            summary.replace('{', "\\{").replace('}', "\\}")
        ));
    }
    bibtex.push('}');

    Ok(bibtex)
}

// --- Semantic Scholar Serde Types ---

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

#[derive(serde::Deserialize)]
struct SemanticScholarAbstractResponse {
    #[serde(rename = "abstract")]
    abstract_text: Option<String>,
}

// --- Async API Functions ---

/// Fetches raw BibTeX for a DOI by requesting `application/x-bibtex` from doi.org.
pub async fn fetch_bibtex_from_doi(
    http_client: &Arc<dyn http_client::HttpClient>,
    doi: &str,
) -> anyhow::Result<String> {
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
    let text = String::from_utf8(body)?;
    Ok(text)
}

/// Fetches rich paper info for a DOI: BibTeX from doi.org + abstract from Semantic Scholar.
pub async fn fetch_paper_info_by_doi(
    http_client: &Arc<dyn http_client::HttpClient>,
    doi: &str,
) -> anyhow::Result<PaperInfo> {
    let bibtex = fetch_bibtex_from_doi(http_client, doi).await?;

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

/// Fetches raw BibTeX for an arXiv paper via the arXiv Atom API.
pub async fn fetch_bibtex_from_arxiv(
    http_client: &Arc<dyn http_client::HttpClient>,
    arxiv_id: &str,
) -> anyhow::Result<String> {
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

    parse_arxiv_atom_to_bibtex(&xml, arxiv_id)
}

/// Fetches rich paper info for an arXiv paper via the arXiv Atom API.
pub async fn fetch_paper_info_by_arxiv(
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

/// Searches Semantic Scholar for papers matching the query.
/// Returns results with title, authors, year, external IDs, abstract, and generated BibTeX.
pub async fn search_semantic_scholar(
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

/// Fetches paper abstract from Semantic Scholar by URL.
pub async fn fetch_abstract_from_semantic_scholar(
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

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn test_extract_xml_element() {
        let xml = "<title>Hello World</title>";
        let result = extract_xml_element(xml, "title");
        assert_eq!(result, Some(vec!["Hello World".to_string()]));
    }

    #[test]
    fn test_extract_xml_element_multiple() {
        let xml = "<tag>first</tag><tag>second</tag>";
        let result = extract_xml_element(xml, "tag");
        assert_eq!(
            result,
            Some(vec!["first".to_string(), "second".to_string()])
        );
    }

    #[test]
    fn test_extract_xml_element_empty() {
        let xml = "<other>value</other>";
        let result = extract_xml_element(xml, "title");
        assert_eq!(result, None);
    }

    #[test]
    fn test_extract_xml_element_with_attributes() {
        let xml = r#"<title type="main">Content</title>"#;
        let result = extract_xml_element(xml, "title");
        assert_eq!(result, Some(vec!["Content".to_string()]));
    }

    #[test]
    fn test_extract_xml_elements_nested() {
        let xml = r#"<author><name>Alice</name></author><author><name>Bob</name></author>"#;
        let result = extract_xml_elements_nested(xml, "author", "name");
        assert_eq!(result, vec!["Alice".to_string(), "Bob".to_string()]);
    }

    #[test]
    fn test_extract_xml_elements_nested_empty() {
        let xml = "<parent><child>value</child></parent>";
        let result = extract_xml_elements_nested(xml, "author", "name");
        assert!(result.is_empty());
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
    fn test_generate_citation_key_unknown() {
        let key = generate_citation_key("", "", None);
        assert_eq!(key, "unknown");
    }

    #[test]
    fn test_generate_citation_key_single_author() {
        let key = generate_citation_key("Einstein", "1905", None);
        assert_eq!(key, "einstein1905");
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
        assert!(bibtex.contains("John Smith and Jane Doe"));
        assert!(bibtex.contains("10.1234/test"));
    }

    #[test]
    fn test_generate_bibtex_from_paper_with_arxiv() {
        let bibtex = generate_bibtex_from_paper(
            "ML Paper",
            "Alice Smith",
            "2024",
            None,
            Some("2401.12345"),
        );
        assert!(bibtex.contains("eprint = {2401.12345}"));
        assert!(bibtex.contains("archiveprefix = {arXiv}"));
        assert!(!bibtex.contains("doi"));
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
    fn test_extract_bibtex_field_missing() {
        let bibtex = "@article{key,\n  title = {Test},\n}";
        assert_eq!(extract_bibtex_field(bibtex, "year"), None);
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
    fn test_extract_citation_key_missing() {
        let bibtex = "not a bibtex entry";
        assert_eq!(extract_citation_key(bibtex), "unknown");
    }

    #[test]
    fn test_parse_arxiv_atom_to_bibtex() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <title>Attention Is All You Need</title>
    <author><name>Ashish Vaswani</name></author>
    <author><name>Noam Shazeer</name></author>
    <published>2017-06-12T00:00:00Z</published>
    <summary>The dominant sequence transduction models...</summary>
  </entry>
</feed>"#;

        let result = parse_arxiv_atom_to_bibtex(xml, "1706.03762").expect("should parse");
        assert!(result.contains("@article{"));
        assert!(result.contains("Attention Is All You Need"));
        assert!(result.contains("Ashish Vaswani"));
        assert!(result.contains("2017"));
        assert!(result.contains("1706.03762"));
    }

    #[test]
    fn test_parse_arxiv_atom_to_bibtex_empty() {
        let xml = r#"<feed><entry></entry></feed>"#;
        let result = parse_arxiv_atom_to_bibtex(xml, "0000.00000");
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_arxiv_atom_to_bibtex_with_abstract() {
        let xml = r#"<feed><entry>
    <title>Test Paper</title>
    <author><name>Test Author</name></author>
    <published>2024-01-01</published>
    <summary>This is the {abstract} with braces.</summary>
  </entry></feed>"#;

        let result = parse_arxiv_atom_to_bibtex(xml, "2401.00001").expect("should parse");
        assert!(result.contains("abstract = {"));
        assert!(result.contains("\\{abstract\\}"));
    }
}
