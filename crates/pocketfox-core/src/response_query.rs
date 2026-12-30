use crate::{HttpHeader, decode_response_text};
use serde_json::Value as JsonValue;
use sxd_document::parser as xml_parser;
use sxd_xpath::{Context, Factory, Value as XPathValue, nodeset::Node as XPathNode};

const MAX_QUERY_RESULTS: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseQueryLanguage {
    JsonPath,
    XPath,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseQueryMatch {
    pub kind: String,
    pub path: String,
    pub value: String,
    pub json_pointer: Option<String>,
    pub json_value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseQueryResult {
    pub matches: Vec<ResponseQueryMatch>,
    pub truncated: bool,
}

pub fn query_response(
    body: &str,
    language: ResponseQueryLanguage,
    expression: &str,
) -> Result<ResponseQueryResult, String> {
    if expression.trim().is_empty() {
        return Err("query expression cannot be empty".into());
    }

    match language {
        ResponseQueryLanguage::JsonPath => query_json(body, expression),
        ResponseQueryLanguage::XPath => query_xml(body, expression),
    }
}

pub fn query_response_bytes(
    body: &[u8],
    headers: &[HttpHeader],
    charset_override: Option<&str>,
    language: ResponseQueryLanguage,
    expression: &str,
) -> Result<ResponseQueryResult, String> {
    let decoded = decode_response_text(body, headers, charset_override)?;
    query_response(&decoded.text, language, expression)
}

fn query_json(body: &str, expression: &str) -> Result<ResponseQueryResult, String> {
    let value: JsonValue = serde_json::from_str(body)
        .map_err(|error| format!("response body is not valid JSON: {error}"))?;
    let path = serde_json_path::JsonPath::parse(expression)
        .map_err(|error| format!("invalid JSONPath expression: {error}"))?;
    let located = path.query_located(&value).all();
    let truncated = located.len() > MAX_QUERY_RESULTS;
    let matches = located
        .into_iter()
        .take(MAX_QUERY_RESULTS)
        .map(|located| {
            let node = located.node();
            ResponseQueryMatch {
                kind: json_kind(node).into(),
                path: located.location().to_string(),
                json_pointer: Some(located.location().to_json_pointer()),
                json_value: Some(node.to_string()),
                value: match node {
                    JsonValue::String(value) => value.clone(),
                    _ => serde_json::to_string_pretty(node).unwrap_or_else(|_| node.to_string()),
                },
            }
        })
        .collect();
    Ok(ResponseQueryResult { matches, truncated })
}

fn json_kind(value: &JsonValue) -> &'static str {
    match value {
        JsonValue::Null => "null",
        JsonValue::Bool(_) => "boolean",
        JsonValue::Number(_) => "number",
        JsonValue::String(_) => "string",
        JsonValue::Array(_) => "array",
        JsonValue::Object(_) => "object",
    }
}

fn query_xml(body: &str, expression: &str) -> Result<ResponseQueryResult, String> {
    let package = xml_parser::parse(body)
        .map_err(|error| format!("response body is not valid XML: {error}"))?;
    let document = package.as_document();
    let xpath = Factory::new()
        .build(expression)
        .map_err(|error| format!("invalid XPath expression: {error}"))?
        .ok_or_else(|| "XPath expression produced no query".to_owned())?;
    let value = xpath
        .evaluate(&Context::new(), document.root())
        .map_err(|error| format!("XPath evaluation failed: {error}"))?;
    let mut matches = match value {
        XPathValue::Nodeset(nodes) => nodes
            .document_order()
            .into_iter()
            .map(|node| ResponseQueryMatch {
                kind: xml_kind(node).into(),
                path: xml_node_path(node),
                value: node.string_value(),
                json_pointer: None,
                json_value: None,
            })
            .collect::<Vec<_>>(),
        XPathValue::Boolean(value) => vec![scalar_match("boolean", expression, value.to_string())],
        XPathValue::Number(value) => vec![scalar_match("number", expression, value.to_string())],
        XPathValue::String(value) => vec![scalar_match("string", expression, value)],
    };
    let truncated = matches.len() > MAX_QUERY_RESULTS;
    matches.truncate(MAX_QUERY_RESULTS);
    Ok(ResponseQueryResult { matches, truncated })
}

fn scalar_match(kind: &str, expression: &str, value: String) -> ResponseQueryMatch {
    ResponseQueryMatch {
        kind: kind.into(),
        path: expression.into(),
        value,
        json_pointer: None,
        json_value: None,
    }
}

fn xml_kind(node: XPathNode<'_>) -> &'static str {
    match node {
        XPathNode::Root(_) => "document",
        XPathNode::Element(_) => "element",
        XPathNode::Attribute(_) => "attribute",
        XPathNode::Text(_) => "text",
        XPathNode::Comment(_) => "comment",
        XPathNode::Namespace(_) => "namespace",
        XPathNode::ProcessingInstruction(_) => "processing-instruction",
    }
}

fn xml_node_path(node: XPathNode<'_>) -> String {
    let mut segments = Vec::new();
    let mut current = Some(node);
    while let Some(item) = current {
        match item {
            XPathNode::Root(_) => break,
            XPathNode::Element(_) => {
                let name = item.prefixed_name().unwrap_or_else(|| "*".into());
                let index = item
                    .preceding_siblings()
                    .into_iter()
                    .filter(|sibling| {
                        matches!(sibling, XPathNode::Element(_))
                            && sibling.prefixed_name().as_deref() == Some(name.as_str())
                    })
                    .count()
                    + 1;
                segments.push(format!("{name}[{index}]"));
            }
            XPathNode::Attribute(_) => {
                segments.push(format!("@{}", item.prefixed_name().unwrap_or_default()));
            }
            XPathNode::Text(_) => {
                let index = item
                    .preceding_siblings()
                    .into_iter()
                    .filter(|sibling| matches!(sibling, XPathNode::Text(_)))
                    .count()
                    + 1;
                segments.push(format!("text()[{index}]"));
            }
            XPathNode::Comment(_) => {
                let index = item
                    .preceding_siblings()
                    .into_iter()
                    .filter(|sibling| matches!(sibling, XPathNode::Comment(_)))
                    .count()
                    + 1;
                segments.push(format!("comment()[{index}]"));
            }
            XPathNode::ProcessingInstruction(_) => {
                let name = item.prefixed_name().unwrap_or_default();
                let index = item
                    .preceding_siblings()
                    .into_iter()
                    .filter(|sibling| {
                        matches!(sibling, XPathNode::ProcessingInstruction(_))
                            && sibling.prefixed_name().as_deref() == Some(name.as_str())
                    })
                    .count()
                    + 1;
                segments.push(format!("processing-instruction('{name}')[{index}]"));
            }
            XPathNode::Namespace(namespace) => {
                segments.push(format!("namespace::{}", namespace.prefix()))
            }
        }
        current = item.parent();
    }
    segments.reverse();
    format!("/{}", segments.join("/"))
}

#[cfg(test)]
mod tests {
    use super::{ResponseQueryLanguage, query_response};

    #[test]
    fn jsonpath_returns_values_and_normalized_paths() {
        let result = query_response(
            r#"{"users":[{"name":"Ada"},{"name":"Lin"}]}"#,
            ResponseQueryLanguage::JsonPath,
            "$.users[*].name",
        )
        .unwrap();

        assert_eq!(result.matches.len(), 2);
        assert_eq!(result.matches[0].kind, "string");
        assert_eq!(result.matches[0].path, "$['users'][0]['name']");
        assert_eq!(
            result.matches[0].json_pointer.as_deref(),
            Some("/users/0/name")
        );
        assert_eq!(result.matches[0].json_value.as_deref(), Some("\"Ada\""));
        assert_eq!(result.matches[0].value, "Ada");
        assert!(!result.truncated);
    }

    #[test]
    fn jsonpath_pointer_escapes_object_keys_and_preserves_array_indexes() {
        let result = query_response(
            r#"{"a/b":{"~key":["fox"]}}"#,
            ResponseQueryLanguage::JsonPath,
            "$['a/b']['~key'][0]",
        )
        .unwrap();

        assert_eq!(result.matches[0].path, "$['a/b']['~key'][0]");
        assert_eq!(
            result.matches[0].json_pointer.as_deref(),
            Some("/a~1b/~0key/0")
        );
        assert_eq!(result.matches[0].json_value.as_deref(), Some("\"fox\""));
    }

    #[test]
    fn xpath_returns_nodes_in_document_order_with_paths() {
        let result = query_response(
            "<root><user>Ada</user><user>Lin</user></root>",
            ResponseQueryLanguage::XPath,
            "/root/user",
        )
        .unwrap();

        assert_eq!(result.matches.len(), 2);
        assert_eq!(result.matches[0].kind, "element");
        assert_eq!(result.matches[0].path, "/root[1]/user[1]");
        assert_eq!(result.matches[1].value, "Lin");
    }

    #[test]
    fn xpath_scalar_result_preserves_its_type() {
        let result = query_response(
            "<root><user/><user/></root>",
            ResponseQueryLanguage::XPath,
            "count(/root/user)",
        )
        .unwrap();

        assert_eq!(result.matches[0].kind, "number");
        assert_eq!(result.matches[0].value, "2");
    }

    #[test]
    fn xpath_text_paths_distinguish_sibling_text_nodes() {
        let result = query_response(
            "<root><user>A<i>B</i>C</user></root>",
            ResponseQueryLanguage::XPath,
            "/root/user/text()",
        )
        .unwrap();

        assert_eq!(result.matches.len(), 2);
        assert_eq!(result.matches[0].path, "/root[1]/user[1]/text()[1]");
        assert_eq!(result.matches[1].path, "/root[1]/user[1]/text()[2]");
    }

    #[test]
    fn byte_query_uses_content_type_charset_and_override() {
        use crate::HttpHeader;

        let headers = [HttpHeader::new(
            "Content-Type",
            b"application/json; charset=windows-1252".to_vec(),
        )];
        let body = b"{\"name\":\"caf\xe9\"}";
        let result = super::query_response_bytes(
            body,
            &headers,
            None,
            ResponseQueryLanguage::JsonPath,
            "$.name",
        )
        .unwrap();
        assert_eq!(result.matches[0].value, "caf\u{e9}");

        let invalid_override = super::query_response_bytes(
            body,
            &headers,
            Some("not-a-real-charset"),
            ResponseQueryLanguage::JsonPath,
            "$.name",
        );
        assert!(
            invalid_override
                .unwrap_err()
                .contains("unsupported response charset")
        );
    }

    #[test]
    fn malformed_documents_and_expressions_return_local_errors() {
        assert!(query_response("{", ResponseQueryLanguage::JsonPath, "$").is_err());
        assert!(query_response("{}", ResponseQueryLanguage::JsonPath, "$[").is_err());
        assert!(query_response("<root/>", ResponseQueryLanguage::XPath, "//*[ ").is_err());
    }
}
