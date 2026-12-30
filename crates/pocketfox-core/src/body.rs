use crate::{
    charset::encode_text,
    model::{
        MultipartRequest, MultipartRequestPart, MultipartRequestPartValue, NameValue, RequestBody,
    },
    request_files::{MultipartField, MultipartFieldValue, resolve_request_file},
};
use std::path::Path;
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RequestBodyMode {
    None,
    Raw,
    Json,
    Xml,
    Html,
    Text,
    Graphql,
    FormUrlEncoded,
    Multipart,
    Binary,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JsonFormat {
    Pretty,
    Compact,
}

pub fn format_json(input: &str, format: JsonFormat) -> Result<String, String> {
    serde_json::from_str::<serde_json::Value>(input).map_err(|error| error.to_string())?;
    let pretty = format == JsonFormat::Pretty;
    let mut output = String::new();
    let mut chars = input.chars().peekable();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    while let Some(character) = chars.next() {
        if in_string {
            output.push(character);
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
            continue;
        }
        match character {
            '"' => {
                in_string = true;
                output.push(character);
            }
            '{' | '[' => {
                output.push(character);
                depth += 1;
                let next = chars.clone().find(|c| !c.is_whitespace());
                if pretty && !matches!(next, Some('}' | ']')) {
                    output.push('\n');
                    output.push_str(&"  ".repeat(depth));
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                if pretty && !matches!(output.chars().last(), Some('{' | '[')) {
                    output.push('\n');
                    output.push_str(&"  ".repeat(depth));
                }
                output.push(character);
            }
            ',' => {
                output.push(character);
                if pretty {
                    output.push('\n');
                    output.push_str(&"  ".repeat(depth));
                }
            }
            ':' => {
                output.push(character);
                if pretty {
                    output.push(' ');
                }
            }
            c if c.is_whitespace() => {}
            _ => output.push(character),
        }
    }
    Ok(output)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RequestBodyDraft {
    None,
    Raw {
        bytes: Vec<u8>,
        content_type: Option<String>,
    },
    RawText {
        text: String,
        content_type: Option<String>,
    },
    Json(String),
    Xml(String),
    Html(String),
    Text(String),
    Graphql {
        document: String,
        variables: String,
        operation_name: Option<String>,
    },
    FormUrlEncoded(Vec<NameValue>),
    Multipart(Vec<MultipartField>),
    BinaryFile {
        reference: Option<crate::RequestFileReference>,
        content_type: String,
    },
}

impl RequestBodyDraft {
    pub fn mode(&self) -> RequestBodyMode {
        match self {
            Self::None => RequestBodyMode::None,
            Self::Raw { .. } => RequestBodyMode::Raw,
            Self::RawText { .. } => RequestBodyMode::Raw,
            Self::Json(_) => RequestBodyMode::Json,
            Self::Xml(_) => RequestBodyMode::Xml,
            Self::Html(_) => RequestBodyMode::Html,
            Self::Text(_) => RequestBodyMode::Text,
            Self::Graphql { .. } => RequestBodyMode::Graphql,
            Self::FormUrlEncoded(_) => RequestBodyMode::FormUrlEncoded,
            Self::Multipart(_) => RequestBodyMode::Multipart,
            Self::BinaryFile { .. } => RequestBodyMode::Binary,
        }
    }
}

pub(crate) fn resolve_multipart_request(
    fields: &[MultipartField],
    workspace_root: &Path,
    collection_path: &Path,
) -> Result<MultipartRequest, String> {
    let mut parts = Vec::new();
    for field in fields
        .iter()
        .filter(|field| field.enabled && !field.name.is_empty())
    {
        let value = match &field.value {
            MultipartFieldValue::Text(value) => MultipartRequestPartValue::Text(value.clone()),
            MultipartFieldValue::File {
                reference,
                content_type,
            } => {
                let file = resolve_request_file(workspace_root, collection_path, reference)?;
                MultipartRequestPartValue::File {
                    path: file.path,
                    file_name: file.file_name,
                    content_type: content_type.clone(),
                }
            }
        };
        parts.push(MultipartRequestPart {
            name: field.name.clone(),
            value,
            headers: field.headers.clone(),
        });
    }
    Ok(MultipartRequest { parts })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedRequestBody {
    pub body: Option<RequestBody>,
    pub recommended_content_type: Option<String>,
    pub validation_warning: Option<String>,
}

pub fn prepare_request_body(draft: RequestBodyDraft) -> PreparedRequestBody {
    prepare_request_body_with_charset(draft, None)
        .expect("UTF-8 text bodies and UTF-8 form data are always encodable")
}

pub(crate) fn prepare_request_body_with_charset(
    draft: RequestBodyDraft,
    charset: Option<&str>,
) -> Result<PreparedRequestBody, String> {
    let validation_warning = match &draft {
        RequestBodyDraft::Json(text) if text.trim().is_empty() => None,
        RequestBodyDraft::Json(text) => serde_json::from_str::<serde_json::Value>(text)
            .err()
            .map(|error| error.to_string()),
        RequestBodyDraft::Graphql { .. } => None,
        RequestBodyDraft::Xml(text) if text.trim().is_empty() => None,
        RequestBodyDraft::Xml(text) => roxmltree::Document::parse(text)
            .err()
            .map(|error| error.to_string()),
        _ => None,
    };
    let (bytes, recommended_content_type) = match draft {
        RequestBodyDraft::None => (None, None),
        RequestBodyDraft::Raw {
            bytes,
            content_type,
        } => (
            Some(bytes),
            content_type.filter(|value| !value.trim().is_empty()),
        ),
        RequestBodyDraft::RawText { text, content_type } => (
            Some(encode_text(&text, charset)?),
            content_type.filter(|value| !value.trim().is_empty()),
        ),
        RequestBodyDraft::Json(text) => (
            Some(encode_text(&text, charset)?),
            Some("application/json".into()),
        ),
        RequestBodyDraft::Graphql {
            document,
            variables,
            operation_name,
        } => (
            Some(crate::prepare_graphql_body(
                &document,
                &variables,
                operation_name.as_deref(),
            )?),
            Some("application/json".into()),
        ),
        RequestBodyDraft::Xml(text) => (
            Some(encode_text(&text, charset)?),
            Some("application/xml".into()),
        ),
        RequestBodyDraft::Html(text) => {
            (Some(encode_text(&text, charset)?), Some("text/html".into()))
        }
        RequestBodyDraft::Text(text) => (
            Some(encode_text(&text, charset)?),
            Some("text/plain".into()),
        ),
        RequestBodyDraft::FormUrlEncoded(fields) => {
            let mut encoded = Vec::new();
            let mut first = true;
            for field in fields
                .iter()
                .filter(|field| field.enabled && !(field.name.is_empty() && field.value.is_empty()))
            {
                if !first {
                    encoded.push(b'&');
                }
                first = false;
                append_form_component(&mut encoded, &encode_text(&field.name, charset)?);
                encoded.push(b'=');
                append_form_component(&mut encoded, &encode_text(&field.value, charset)?);
            }
            (
                Some(encoded),
                Some("application/x-www-form-urlencoded".into()),
            )
        }
        RequestBodyDraft::Multipart(_) => {
            return Err("multipart body requires workspace file context".into());
        }
        RequestBodyDraft::BinaryFile { .. } => {
            return Err("binary file body requires workspace file context".into());
        }
    };

    Ok(PreparedRequestBody {
        body: bytes.map(RequestBody),
        recommended_content_type,
        validation_warning,
    })
}

fn append_form_component(output: &mut Vec<u8>, bytes: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for byte in bytes {
        match byte {
            b' ' => output.push(b'+'),
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                output.push(*byte);
            }
            byte => {
                output.push(b'%');
                output.push(HEX[(byte >> 4) as usize]);
                output.push(HEX[(byte & 0x0f) as usize]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RequestBodyDraft, prepare_request_body, prepare_request_body_with_charset,
        resolve_multipart_request,
    };
    use crate::model::NameValue;

    #[test]
    fn multipart_file_references_resolve_to_paths_without_reading_file_bytes() {
        use crate::{MultipartField, MultipartFieldValue, register_local_request_file};
        use std::fs;
        let root =
            std::env::temp_dir().join(format!("pocketfox-multipart-{}", uuid::Uuid::new_v4()));
        let collection = root.join("collection");
        fs::create_dir_all(&collection).unwrap();
        let source = root.join("payload.bin");
        fs::write(&source, b"binary\0data").unwrap();
        let file_ref = register_local_request_file(&root, &source).unwrap();
        let fields = vec![
            MultipartField {
                name: "note".into(),
                enabled: true,
                value: MultipartFieldValue::Text("hello".into()),
                headers: vec![],
            },
            MultipartField {
                name: "upload".into(),
                enabled: true,
                value: MultipartFieldValue::File {
                    reference: file_ref,
                    content_type: Some("application/octet-stream".into()),
                },
                headers: vec![],
            },
            MultipartField {
                name: "ignored".into(),
                enabled: false,
                value: MultipartFieldValue::Text("off".into()),
                headers: vec![],
            },
        ];
        let prepared = resolve_multipart_request(&fields, &root, &collection).unwrap();
        assert_eq!(prepared.parts.len(), 2);
        assert_eq!(prepared.parts[0].name, "note");
        let canonical_source = std::fs::canonicalize(&source).unwrap();
        assert!(
            matches!(&prepared.parts[1].value, crate::MultipartRequestPartValue::File { path, file_name, .. } if path == &canonical_source && file_name == "payload.bin")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn json_keeps_text_bytes_and_reports_invalid_json() {
        let prepared = prepare_request_body(RequestBodyDraft::Json("{invalid".to_owned()));
        assert_eq!(prepared.body.unwrap().0, b"{invalid");
        assert_eq!(
            prepared.recommended_content_type.as_deref(),
            Some("application/json")
        );
        assert!(prepared.validation_warning.is_some());
    }

    #[test]
    fn empty_json_editor_has_no_syntax_warning() {
        let prepared = prepare_request_body(RequestBodyDraft::Json(String::new()));
        assert_eq!(prepared.body.unwrap().0, b"");
        assert_eq!(prepared.validation_warning, None);
    }

    #[test]
    fn graphql_body_prepares_query_variables_and_selected_operation() {
        let prepared = prepare_request_body(RequestBodyDraft::Graphql {
            document: "query One { one } query Two($id: ID!) { two(id: $id) }".into(),
            variables: r#"{"id":"42"}"#.into(),
            operation_name: Some("Two".into()),
        });
        let bytes = prepared.body.unwrap().0;
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            payload["query"],
            "query One { one } query Two($id: ID!) { two(id: $id) }"
        );
        assert_eq!(payload["variables"]["id"], "42");
        assert_eq!(payload["operationName"], "Two");
        assert_eq!(
            prepared.recommended_content_type.as_deref(),
            Some("application/json")
        );
        assert_eq!(prepared.validation_warning, None);
    }

    #[test]
    fn xml_keeps_text_bytes_and_reports_malformed_documents() {
        let prepared = prepare_request_body(RequestBodyDraft::Xml("<root>".to_owned()));
        assert_eq!(prepared.body.unwrap().0, b"<root>");
        assert_eq!(
            prepared.recommended_content_type.as_deref(),
            Some("application/xml")
        );
        assert!(prepared.validation_warning.is_some());
    }

    #[test]
    fn valid_and_empty_xml_have_no_syntax_warning() {
        for text in ["<root><item /></root>", "", "  \n"] {
            let prepared = prepare_request_body(RequestBodyDraft::Xml(text.to_owned()));
            assert_eq!(prepared.body.unwrap().0, text.as_bytes());
            assert_eq!(prepared.validation_warning, None);
        }
    }

    #[test]
    fn form_urlencoded_preserves_order_duplicates_and_omits_disabled_fields() {
        let mut disabled = NameValue::new("skip", "x");
        disabled.enabled = false;
        let prepared = prepare_request_body(RequestBodyDraft::FormUrlEncoded(vec![
            NameValue::new("tag", "a b"),
            NameValue::new("tag", "c"),
            disabled,
        ]));

        assert_eq!(prepared.body.unwrap().0, b"tag=a+b&tag=c");
        assert_eq!(
            prepared.recommended_content_type.as_deref(),
            Some("application/x-www-form-urlencoded")
        );
    }

    #[test]
    fn form_urlencoded_uses_the_selected_charset_before_percent_encoding() {
        let prepared = prepare_request_body_with_charset(
            RequestBodyDraft::FormUrlEncoded(vec![NameValue::new("café", "é &")]),
            Some("windows-1252"),
        )
        .unwrap();

        assert_eq!(prepared.body.unwrap().0, b"caf%E9=%E9+%26");
    }

    #[test]
    fn raw_text_uses_selected_charset_but_raw_bytes_remain_unchanged() {
        let prepared = prepare_request_body_with_charset(
            RequestBodyDraft::RawText {
                text: "café".into(),
                content_type: Some("text/plain".into()),
            },
            Some("windows-1252"),
        )
        .unwrap();
        assert_eq!(prepared.body.unwrap().0, b"caf\xe9");

        let prepared = prepare_request_body_with_charset(
            RequestBodyDraft::Raw {
                bytes: vec![0, 255, 1],
                content_type: Some("application/octet-stream".into()),
            },
            Some("windows-1252"),
        )
        .unwrap();
        assert_eq!(prepared.body.unwrap().0, [0, 255, 1]);
    }

    #[test]
    fn none_has_no_body_or_media_type() {
        let prepared = prepare_request_body(RequestBodyDraft::None);
        assert_eq!(prepared.body, None);
        assert_eq!(prepared.recommended_content_type, None);
    }

    #[test]
    fn text_modes_recommend_media_types_and_keep_original_bytes() {
        for (draft, expected_type, expected_body) in [
            (
                RequestBodyDraft::Xml("<x/>".to_owned()),
                "application/xml",
                "<x/>",
            ),
            (
                RequestBodyDraft::Html("<b>hi</b>".to_owned()),
                "text/html",
                "<b>hi</b>",
            ),
            (
                RequestBodyDraft::Text("hello".to_owned()),
                "text/plain",
                "hello",
            ),
        ] {
            let prepared = prepare_request_body(draft);
            assert_eq!(prepared.body.unwrap().0, expected_body.as_bytes());
            assert_eq!(
                prepared.recommended_content_type.as_deref(),
                Some(expected_type)
            );
        }
    }

    #[test]
    fn empty_form_placeholder_does_not_create_an_equals_pair() {
        let prepared =
            prepare_request_body(RequestBodyDraft::FormUrlEncoded(vec![NameValue::new(
                "", "",
            )]));
        assert_eq!(prepared.body.unwrap().0, b"");
    }

    #[test]
    fn json_formats_pretty_and_compact_without_mutating_input() {
        use super::{JsonFormat, format_json};

        let input = "{\"answer\": 42}";
        assert_eq!(
            format_json(input, JsonFormat::Pretty).unwrap(),
            "{\n  \"answer\": 42\n}"
        );
        assert_eq!(
            format_json(input, JsonFormat::Compact).unwrap(),
            "{\"answer\":42}"
        );
        assert_eq!(input, "{\"answer\": 42}");
        assert!(format_json("{invalid", JsonFormat::Pretty).is_err());
    }

    #[test]
    fn json_format_preserves_object_key_order() {
        use super::{JsonFormat, format_json};

        let input = r#"{"z":1,"a":2,"nested":{"y":3,"b":4}}"#;
        assert_eq!(format_json(input, JsonFormat::Compact).unwrap(), input);
        let pretty = format_json(input, JsonFormat::Pretty).unwrap();
        assert!(pretty.find("\"z\"").unwrap() < pretty.find("\"a\"").unwrap());
        assert!(pretty.find("\"y\"").unwrap() < pretty.find("\"b\"").unwrap());
    }
}
