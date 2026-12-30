const INDENT: &str = "  ";

const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

const RAW_TEXT_ELEMENTS: &[&str] = &[
    "iframe",
    "noembed",
    "noframes",
    "plaintext",
    "script",
    "style",
    "textarea",
    "title",
    "xmp",
];

/// Formats HTML as inert source text. This is a display transformation, not an HTML renderer.
pub fn format_html(input: &str) -> String {
    let mut output = String::with_capacity(input.len().saturating_add(input.len() / 8));
    let mut cursor = 0;
    let mut depth = 0usize;
    let mut raw_text_element: Option<String> = None;

    while cursor < input.len() {
        if let Some(element) = raw_text_element.as_deref() {
            let close = format!("</{element}");
            let Some(relative) = find_ascii_case_insensitive(&input[cursor..], &close) else {
                append_source_line(&mut output, &input[cursor..], depth);
                break;
            };
            let close_at = cursor + relative;
            if close_at > cursor {
                append_source_line(&mut output, &input[cursor..close_at], depth);
            }
            cursor = close_at;
            raw_text_element = None;
            continue;
        }

        let Some(relative_tag_start) = input[cursor..].find('<') else {
            append_source_line(&mut output, &input[cursor..], depth);
            break;
        };
        let tag_start = cursor + relative_tag_start;
        if tag_start > cursor {
            append_source_line(&mut output, &input[cursor..tag_start], depth);
        }

        if input[tag_start..].starts_with("<!--") {
            let end = input[tag_start + 4..]
                .find("-->")
                .map(|relative| tag_start + 4 + relative + 3)
                .unwrap_or(input.len());
            append_source_line(&mut output, &input[tag_start..end], depth);
            cursor = end;
            continue;
        }

        let Some(tag_end) = find_tag_end(input, tag_start) else {
            append_source_line(&mut output, &input[tag_start..], depth);
            break;
        };
        let token = &input[tag_start..tag_end];
        let Some((name, closing, self_closing, declaration)) = tag_info(token) else {
            append_source_line(&mut output, token, depth);
            cursor = tag_end;
            continue;
        };

        if closing {
            depth = depth.saturating_sub(1);
        }
        append_source_line(&mut output, token, depth);
        if !closing && !self_closing && !declaration && !VOID_ELEMENTS.contains(&name.as_str()) {
            depth = depth.saturating_add(1);
            if RAW_TEXT_ELEMENTS.contains(&name.as_str()) {
                raw_text_element = Some(name);
            }
        }
        cursor = tag_end;
    }

    while output.ends_with('\n') {
        output.pop();
    }
    output
}

fn append_source_line(output: &mut String, source: &str, depth: usize) {
    if source.is_empty() {
        return;
    }
    if !output.is_empty() {
        output.push('\n');
    }
    for _ in 0..depth {
        output.push_str(INDENT);
    }
    output.push_str(source);
}

fn find_tag_end(input: &str, start: usize) -> Option<usize> {
    let mut quote = None;
    for (offset, character) in input[start..].char_indices().skip(1) {
        match (quote, character) {
            (Some(active), current) if active == current => quote = None,
            (None, '\'' | '"') => quote = Some(character),
            (None, '>') => return Some(start + offset + 1),
            _ => {}
        }
    }
    None
}

fn tag_info(token: &str) -> Option<(String, bool, bool, bool)> {
    let body = token.strip_prefix('<')?.strip_suffix('>')?.trim();
    if body.starts_with('!') || body.starts_with('?') {
        return Some((String::new(), false, true, true));
    }
    let closing = body.starts_with('/');
    let body = body.trim_start_matches('/').trim_start();
    let name_end = body
        .find(|character: char| character.is_ascii_whitespace() || character == '/')
        .unwrap_or(body.len());
    if name_end == 0 {
        return None;
    }
    let name = body[..name_end].to_ascii_lowercase();
    let self_closing = !closing && body.trim_end().ends_with('/');
    Some((name, closing, self_closing, false))
}

fn find_ascii_case_insensitive(input: &str, needle: &str) -> Option<usize> {
    input
        .as_bytes()
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::format_html;

    #[test]
    fn formats_nested_html_and_keeps_void_elements_unindented() {
        let formatted =
            format_html("<!doctype html><main><p>Hello<br>world</p><img src='x'></main>");

        assert_eq!(
            formatted,
            "<!doctype html>\n<main>\n  <p>\n    Hello\n    <br>\n    world\n  </p>\n  <img src='x'>\n</main>"
        );
    }

    #[test]
    fn quoted_angle_brackets_and_comments_do_not_split_tags() {
        let formatted = format_html("<div title=\"a > b\"><!-- x > y --><span>ok</span></div>");

        assert_eq!(
            formatted,
            "<div title=\"a > b\">\n  <!-- x > y -->\n  <span>\n    ok\n  </span>\n</div>"
        );
    }

    #[test]
    fn script_and_style_contents_are_kept_as_raw_text() {
        let formatted =
            format_html("<script>if (a < b) { x(); }</script><style>a>b{color:red}</style>");

        assert_eq!(
            formatted,
            "<script>\n  if (a < b) { x(); }\n</script>\n<style>\n  a>b{color:red}\n</style>"
        );
    }

    #[test]
    fn text_node_spacing_is_preserved() {
        let source = "<p> alpha <b> beta </b> gamma </p>";
        let formatted = format_html(source);

        assert!(formatted.contains(" alpha "));
        assert!(formatted.contains(" beta "));
        assert!(formatted.contains(" gamma "));
    }

    #[test]
    fn unterminated_markup_is_returned_as_inert_text() {
        assert_eq!(
            format_html("<div title='unfinished"),
            "<div title='unfinished"
        );
    }
}
