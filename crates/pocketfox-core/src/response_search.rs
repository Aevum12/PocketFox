use regex::RegexBuilder;

use crate::{HttpHeader, ResponseBody, charset::response_encoding, decode_response_text};

const MAX_MATCHES: usize = 10_000;
const PREVIEW_CONTEXT_CHARS: usize = 80;
const PREVIEW_MAX_CHARS: usize = 240;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseSearchOptions {
    pub query: String,
    pub case_sensitive: bool,
    pub regular_expression: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseSearchMatch {
    pub start: usize,
    pub end: usize,
    pub preview: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseSearchResult {
    pub matches: Vec<ResponseSearchMatch>,
    pub truncated: bool,
}

/// Searches decoded response text with literal or regular-expression matching.
pub fn search_response_text(
    text: &str,
    options: &ResponseSearchOptions,
) -> Result<ResponseSearchResult, String> {
    if options.query.is_empty() {
        return Ok(ResponseSearchResult {
            matches: Vec::new(),
            truncated: false,
        });
    }
    let pattern = if options.regular_expression {
        options.query.clone()
    } else {
        regex::escape(&options.query)
    };
    let regex = RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .build()
        .map_err(|error| error.to_string())?;
    let mut matches = Vec::new();
    let mut truncated = false;
    for found in regex.find_iter(text) {
        if matches.len() == MAX_MATCHES {
            truncated = true;
            break;
        }
        matches.push(ResponseSearchMatch {
            start: found.start(),
            end: found.end(),
            preview: match_preview(text, found.start()),
        });
    }
    Ok(ResponseSearchResult { matches, truncated })
}

fn match_preview(text: &str, start: usize) -> String {
    let context = text[..start]
        .chars()
        .rev()
        .take(PREVIEW_CONTEXT_CHARS)
        .take_while(|c| *c != '\n')
        .map(char::len_utf8)
        .sum::<usize>();
    text[start - context..]
        .chars()
        .take(PREVIEW_MAX_CHARS)
        .take_while(|c| *c != '\n')
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Searches a response body without copying file-backed UTF-8 bodies into the heap.
pub fn search_response_body(
    body: &ResponseBody,
    headers: &[HttpHeader],
    override_charset: Option<&str>,
    options: &ResponseSearchOptions,
) -> Result<ResponseSearchResult, String> {
    body.with_bytes(|bytes| {
        let (encoding, bom_length, _) = response_encoding(bytes, headers, override_charset)?;
        if std::ptr::eq(encoding, encoding_rs::UTF_8)
            && let Ok(text) = std::str::from_utf8(&bytes[bom_length..])
        {
            return search_response_text(text, options);
        }
        let decoded = decode_response_text(bytes, headers, override_charset)?;
        search_response_text(&decoded.text, options)
    })
    .map_err(|error| format!("could not read response body: {error}"))?
}

#[cfg(test)]
mod tests {
    use super::{ResponseSearchOptions, search_response_body, search_response_text};
    use crate::{HttpHeader, ResponseBody, response_body::ResponseBodyWriter};
    use std::io::Write;

    fn options(query: &str) -> ResponseSearchOptions {
        ResponseSearchOptions {
            query: query.into(),
            case_sensitive: false,
            regular_expression: false,
        }
    }

    #[test]
    fn literal_search_is_case_insensitive_by_default() {
        assert_eq!(
            search_response_text("Fox fox", &options("FOX"))
                .unwrap()
                .matches
                .len(),
            2
        );
    }

    #[test]
    fn literal_search_escapes_regex_characters() {
        assert_eq!(
            search_response_text("a.b axb", &options("a.b"))
                .unwrap()
                .matches
                .len(),
            1
        );
    }

    #[test]
    fn case_sensitive_search_respects_case() {
        let mut options = options("Fox");
        options.case_sensitive = true;
        assert_eq!(
            search_response_text("Fox fox", &options)
                .unwrap()
                .matches
                .len(),
            1
        );
    }

    #[test]
    fn regular_expression_search_finds_multiple_patterns() {
        let mut options = options("fox[0-9]+");
        options.regular_expression = true;
        assert_eq!(
            search_response_text("fox1 fox22 cat", &options)
                .unwrap()
                .matches
                .len(),
            2
        );
    }

    #[test]
    fn invalid_regex_returns_a_local_error() {
        let mut options = options("[");
        options.regular_expression = true;
        assert!(search_response_text("body", &options).is_err());
    }

    #[test]
    fn empty_query_has_no_matches() {
        let result = search_response_text("response", &options("")).unwrap();
        assert!(result.matches.is_empty());
        assert!(!result.truncated);
    }

    #[test]
    fn match_offsets_are_utf8_bytes_and_preview_uses_the_short_line() {
        let result = search_response_text("狐 fox\nline two fox", &options("fox")).unwrap();
        assert_eq!((result.matches[0].start, result.matches[0].end), (4, 7));
        assert_eq!(result.matches[0].preview, "狐 fox");
        assert_eq!((result.matches[1].start, result.matches[1].end), (17, 20));
    }

    #[test]
    fn previews_are_bounded_on_long_utf8_lines() {
        let source = "狐".repeat(20_000);
        let result = search_response_text(&source, &options("狐")).unwrap();
        assert!(result.truncated);
        assert!(
            result
                .matches
                .iter()
                .all(|found| found.preview.chars().count() <= 240)
        );
        assert_eq!(result.matches[100].start, 300);
    }

    #[test]
    fn large_result_sets_are_bounded() {
        let result = search_response_text(&"x".repeat(10_001), &options("x")).unwrap();
        assert_eq!(result.matches.len(), 10_000);
        assert!(result.truncated);
    }

    #[test]
    fn body_search_handles_file_backed_utf8_without_read_all() {
        let mut writer = ResponseBodyWriter::new(0);
        writer.write_all(b"before fox after").unwrap();
        let body = writer.finish().unwrap();
        assert!(body.is_file_backed());
        let result = search_response_body(&body, &[], None, &options("fox")).unwrap();
        assert_eq!(result.matches.len(), 1);
        assert_eq!(result.matches[0].preview, "before fox after");
    }

    #[test]
    fn body_search_respects_non_utf8_response_charset() {
        let body = ResponseBody::from_bytes(b"caf\xe9".to_vec());
        let headers = [HttpHeader::new(
            "Content-Type",
            b"text/plain; charset=windows-1252".to_vec(),
        )];
        let result = search_response_body(&body, &headers, None, &options("café")).unwrap();
        assert_eq!(result.matches.len(), 1);
    }
}
