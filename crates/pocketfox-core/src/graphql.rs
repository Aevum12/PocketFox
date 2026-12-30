use serde::{Deserialize, Deserializer, de::IgnoredAny, de::MapAccess, de::Visitor};
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GraphqlOperationKind {
    Query,
    Mutation,
    Subscription,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GraphqlOperation {
    pub kind: GraphqlOperationKind,
    pub name: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct GraphqlResponseError {
    pub message: String,
    #[serde(default)]
    pub path: Option<Vec<Value>>,
}

struct GraphqlResponseEnvelope {
    errors: Vec<GraphqlResponseError>,
}

impl<'de> Deserialize<'de> for GraphqlResponseEnvelope {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct EnvelopeVisitor;

        impl<'de> Visitor<'de> for EnvelopeVisitor {
            type Value = GraphqlResponseEnvelope;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a GraphQL response object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut errors = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    if key == "errors" {
                        errors = map.next_value()?;
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(GraphqlResponseEnvelope { errors })
            }
        }

        deserializer.deserialize_map(EnvelopeVisitor)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Token {
    Name(String),
    Punctuation(u8),
    String,
}

/// Finds top-level GraphQL operation declarations for an operation selector.
///
/// This scans GraphQL lexical boundaries only. It does not validate the document against a schema.
pub fn graphql_operations(document: &str) -> Result<Vec<GraphqlOperation>, String> {
    let tokens = tokenize(document)?;
    let mut operations = Vec::new();
    let mut brace_depth = 0usize;
    let mut index = 0usize;
    let mut pending_selection = None;
    while index < tokens.len() {
        if brace_depth == 0 {
            if tokens[index] == Token::Punctuation(b'{') {
                if pending_selection.is_none() {
                    operations.push(GraphqlOperation {
                        kind: GraphqlOperationKind::Query,
                        name: None,
                    });
                }
                pending_selection = None;
                brace_depth += 1;
                index += 1;
                continue;
            }
            if let Token::Name(keyword) = &tokens[index] {
                let kind = match keyword.as_str() {
                    "query" => Some(GraphqlOperationKind::Query),
                    "mutation" => Some(GraphqlOperationKind::Mutation),
                    "subscription" => Some(GraphqlOperationKind::Subscription),
                    _ => None,
                };
                if let Some(kind) = kind {
                    let name = match tokens.get(index + 1) {
                        Some(Token::Name(name)) => Some(name.clone()),
                        _ => None,
                    };
                    operations.push(GraphqlOperation { kind, name });
                    pending_selection = Some(true);
                } else if matches!(
                    keyword.as_str(),
                    "fragment"
                        | "schema"
                        | "scalar"
                        | "type"
                        | "interface"
                        | "union"
                        | "enum"
                        | "input"
                        | "directive"
                        | "extend"
                ) {
                    pending_selection = Some(false);
                }
            }
        }
        match tokens[index] {
            Token::Punctuation(b'{') => brace_depth += 1,
            Token::Punctuation(b'}') => brace_depth = brace_depth.saturating_sub(1),
            _ => {}
        }
        index += 1;
    }
    if operations.is_empty() {
        return Err("GraphQL document has no query or mutation operation".into());
    }
    Ok(operations)
}

/// Builds the standard GraphQL-over-HTTP JSON request body.
pub fn prepare_graphql_body(
    document: &str,
    variables_json: &str,
    operation_name: Option<&str>,
) -> Result<Vec<u8>, String> {
    let operations = graphql_operations(document)?;
    if operations.len() > 1 && operation_name.is_none() {
        return Err(
            "choose an operation when the GraphQL document contains multiple operations".into(),
        );
    }
    if let Some(selected) = operation_name
        && !operations
            .iter()
            .any(|operation| operation.name.as_deref() == Some(selected))
    {
        return Err(format!(
            "GraphQL operation `{selected}` is not in the document"
        ));
    }
    let mut payload = Map::new();
    payload.insert("query".into(), Value::String(document.to_owned()));
    if !variables_json.trim().is_empty() {
        let variables: Value = serde_json::from_str(variables_json)
            .map_err(|error| format!("GraphQL variables must be valid JSON: {error}"))?;
        if !variables.is_object() {
            return Err("GraphQL variables must be a JSON object".into());
        }
        payload.insert("variables".into(), variables);
    }
    if let Some(operation_name) = operation_name {
        payload.insert(
            "operationName".into(),
            Value::String(operation_name.to_owned()),
        );
    }
    serde_json::to_vec(&Value::Object(payload)).map_err(|error| error.to_string())
}

/// Reads GraphQL execution errors from a JSON response without changing the response body.
pub fn graphql_response_errors(body: &[u8]) -> Result<Vec<GraphqlResponseError>, String> {
    let response: GraphqlResponseEnvelope = serde_json::from_slice(body)
        .map_err(|error| format!("GraphQL response is not valid JSON: {error}"))?;
    Ok(response.errors)
}

fn tokenize(document: &str) -> Result<Vec<Token>, String> {
    let bytes = document.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            byte if byte.is_ascii_whitespace() || byte == b',' => index += 1,
            b'#' => {
                while index < bytes.len() && bytes[index] != b'\n' && bytes[index] != b'\r' {
                    index += 1;
                }
            }
            b'"' if bytes.get(index..index + 3) == Some(b"\"\"\"") => {
                index += 3;
                let mut closed = false;
                while index + 2 < bytes.len() {
                    if bytes[index..index + 3] == *b"\"\"\"" {
                        index += 3;
                        closed = true;
                        break;
                    }
                    if bytes[index] == b'\\' {
                        index = (index + 2).min(bytes.len());
                    } else {
                        index += 1;
                    }
                }
                if !closed {
                    return Err("GraphQL document contains an unterminated block string".into());
                }
                tokens.push(Token::String);
            }
            b'"' => {
                index += 1;
                let mut closed = false;
                while index < bytes.len() {
                    match bytes[index] {
                        b'\\' => index = (index + 2).min(bytes.len()),
                        b'"' => {
                            index += 1;
                            closed = true;
                            break;
                        }
                        _ => index += 1,
                    }
                }
                if !closed {
                    return Err("GraphQL document contains an unterminated string".into());
                }
                tokens.push(Token::String);
            }
            byte if is_name_start(byte) => {
                let start = index;
                index += 1;
                while index < bytes.len() && is_name_continue(bytes[index]) {
                    index += 1;
                }
                tokens.push(Token::Name(document[start..index].to_owned()));
            }
            byte => {
                tokens.push(Token::Punctuation(byte));
                index += 1;
            }
        }
    }
    Ok(tokens)
}

fn is_name_start(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphabetic()
}

fn is_name_continue(byte: u8) -> bool {
    is_name_start(byte) || byte.is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use super::{
        GraphqlOperationKind, graphql_operations, graphql_response_errors, prepare_graphql_body,
    };

    #[test]
    fn finds_named_operations_without_reading_comments_or_strings() {
        let operations = graphql_operations(
            r#"# query Ignored
            query User($id: ID!) { field(arg: "mutation AlsoIgnored") }
            mutation Save { save }
            """ subscription Stream { ignored } """
            "#,
        )
        .unwrap();
        assert_eq!(operations.len(), 2);
        assert_eq!(operations[0].kind, GraphqlOperationKind::Query);
        assert_eq!(operations[0].name.as_deref(), Some("User"));
        assert_eq!(operations[1].kind, GraphqlOperationKind::Mutation);
        assert_eq!(operations[1].name.as_deref(), Some("Save"));
    }

    #[test]
    fn requires_operation_selection_and_builds_standard_payload() {
        let document = "query One { one } query Two { two }";
        assert!(prepare_graphql_body(document, "{}", None).is_err());
        let payload = prepare_graphql_body(document, r#"{"id":7}"#, Some("Two")).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(value["operationName"], "Two");
        assert_eq!(value["variables"]["id"], 7);
        assert_eq!(value["query"], document);
    }

    #[test]
    fn rejects_invalid_variables_and_unknown_operation() {
        assert!(prepare_graphql_body("{ user { id } }", "[]", None).is_err());
        assert!(prepare_graphql_body("query User { user { id } }", "{}", Some("Other")).is_err());
    }

    #[test]
    fn shorthand_query_is_a_single_anonymous_operation() {
        let operations = graphql_operations("{ users { id } }").unwrap();
        assert_eq!(operations.len(), 1);
        assert_eq!(operations[0].kind, GraphqlOperationKind::Query);
        assert_eq!(operations[0].name, None);
    }

    #[test]
    fn fragment_selection_sets_are_not_operations() {
        let operations = graphql_operations(
            "query User { user { ...UserFields } } fragment UserFields on User { id name }",
        )
        .unwrap();
        assert_eq!(operations.len(), 1);
        assert_eq!(operations[0].name.as_deref(), Some("User"));
    }

    #[test]
    fn reads_graphql_errors_and_paths_from_a_response_without_mutating_it() {
        let body =
            br#"{"data":{"user":null},"errors":[{"message":"user unavailable","path":["user"]}]}"#;
        let errors = graphql_response_errors(body).unwrap();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].message, "user unavailable");
        assert_eq!(errors[0].path.as_ref().unwrap()[0], "user");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(body).unwrap()["data"]["user"],
            serde_json::Value::Null
        );
    }

    #[test]
    fn graphql_response_without_errors_is_successful_and_malformed_errors_are_reported() {
        assert!(
            graphql_response_errors(br#"{"data":{"ok":true}}"#)
                .unwrap()
                .is_empty()
        );
        assert!(graphql_response_errors(br#"{"errors":"invalid"}"#).is_err());
        assert!(graphql_response_errors(br#"{"errors":[{}]}"#).is_err());
        assert!(graphql_response_errors(br#"[]"#).is_err());
    }
}
