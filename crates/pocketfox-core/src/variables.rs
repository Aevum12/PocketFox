use std::collections::{BTreeMap, BTreeSet};

use crate::{HttpRequest, MultipartRequestPartValue, RequestBody};

/// A value source ordered from most specific to least specific.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum VariableScope {
    Local,
    Data,
    Environment,
    Collection,
    Workspace,
}

impl VariableScope {
    const PRECEDENCE: [Self; 5] = [
        Self::Local,
        Self::Data,
        Self::Environment,
        Self::Collection,
        Self::Workspace,
    ];
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VariableDefinition {
    pub value: String,
    pub source: Option<String>,
}

impl VariableDefinition {
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            source: None,
        }
    }

    pub fn from_source(value: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            source: Some(source.into()),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct VariableScopes {
    pub local: BTreeMap<String, VariableDefinition>,
    pub data: BTreeMap<String, VariableDefinition>,
    pub environment: BTreeMap<String, VariableDefinition>,
    pub collection: BTreeMap<String, VariableDefinition>,
    pub workspace: BTreeMap<String, VariableDefinition>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedVariable {
    pub name: String,
    pub value: String,
    pub winning_scope: VariableScope,
    pub source: Option<String>,
    pub shadowed: Vec<ShadowedVariable>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShadowedVariable {
    pub scope: VariableScope,
    pub source: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedText {
    pub text: String,
    pub references: Vec<ResolvedVariable>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VariableResolutionError {
    Unresolved(String),
    Cycle(Vec<String>),
    Multiple(Vec<VariableResolutionError>),
    Context {
        error: Box<VariableResolutionError>,
        expression: String,
        source_chain: Vec<(String, VariableScope, Option<String>)>,
    },
}

impl std::fmt::Display for VariableResolutionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unresolved(name) => write!(formatter, "unresolved variable `{name}`"),
            Self::Cycle(chain) => write!(
                formatter,
                "cyclic variable reference: {}",
                chain.join(" -> ")
            ),
            Self::Multiple(errors) => {
                for (index, error) in errors.iter().enumerate() {
                    if index > 0 {
                        write!(formatter, "; ")?;
                    }
                    write!(formatter, "{error}")?;
                }
                Ok(())
            }
            Self::Context {
                error,
                expression,
                source_chain,
            } => {
                write!(formatter, "{error} in expression `{expression}`")?;
                if !source_chain.is_empty() {
                    write!(formatter, "; definitions: ")?;
                    for (index, (name, scope, source)) in source_chain.iter().enumerate() {
                        if index > 0 {
                            write!(formatter, " -> ")?;
                        }
                        write!(formatter, "{name} ({scope:?}")?;
                        if let Some(source) = source {
                            write!(formatter, ", {source}")?;
                        }
                        write!(formatter, ")")?;
                    }
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for VariableResolutionError {}

impl VariableScopes {
    /// Resolves variables in the outgoing request, preserving non-UTF-8 payloads.
    pub fn resolve_request(
        &self,
        request: &mut HttpRequest,
    ) -> Result<(), VariableResolutionError> {
        request.url = self.resolve_text(&request.url)?.text;
        for field in &mut request.query {
            if field.enabled {
                field.name = self.resolve_text(&field.name)?.text;
                field.value = self.resolve_text(&field.value)?.text;
            }
        }
        for header in &mut request.headers {
            if header.enabled {
                header.name = self.resolve_text(&header.name)?.text;
                if let Ok(value) = std::str::from_utf8(&header.value) {
                    header.value = self.resolve_text(value)?.text.into_bytes();
                }
            }
        }
        if let Some(RequestBody(bytes)) = &mut request.body
            && let Ok(value) = std::str::from_utf8(bytes)
        {
            *bytes = self.resolve_text(value)?.text.into_bytes();
        }
        if let Some(multipart) = &mut request.multipart {
            for part in &mut multipart.parts {
                part.name = self.resolve_text(&part.name)?.text;
                for header in part.headers.iter_mut().filter(|header| header.enabled) {
                    header.name = self.resolve_text(&header.name)?.text;
                    header.value = self.resolve_text(&header.value)?.text;
                }
                match &mut part.value {
                    MultipartRequestPartValue::Text(value) => {
                        *value = self.resolve_text(value)?.text
                    }
                    MultipartRequestPartValue::File {
                        file_name,
                        content_type,
                        ..
                    } => {
                        *file_name = self.resolve_text(file_name)?.text;
                        if let Some(content_type) = content_type {
                            *content_type = self.resolve_text(content_type)?.text;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Resolves one variable and expands any `{{name}}` references in its value.
    pub fn resolve(&self, name: &str) -> Result<Option<ResolvedVariable>, VariableResolutionError> {
        let Some((scope, definition, shadowed)) = self.find(name) else {
            return Ok(None);
        };
        let mut references = Vec::new();
        let mut errors = Vec::new();
        let mut stack = vec![name.to_owned()];
        let value =
            self.expand_collect(&definition.value, &mut stack, &mut references, &mut errors);
        if !errors.is_empty() {
            return Err(aggregate_errors(
                errors.into_iter().map(strip_context).collect(),
            ));
        }
        Ok(Some(ResolvedVariable {
            name: name.to_owned(),
            value,
            winning_scope: scope,
            source: definition.source.clone(),
            shadowed,
        }))
    }

    /// Resolves all `{{name}}` references in a string. Missing names are errors.
    pub fn resolve_text(&self, input: &str) -> Result<ResolvedText, VariableResolutionError> {
        self.resolve_text_with_diagnostics(input)
            .map_err(strip_context)
    }

    /// Resolves references while retaining the expression and definition chain for diagnostics.
    pub fn resolve_text_with_diagnostics(
        &self,
        input: &str,
    ) -> Result<ResolvedText, VariableResolutionError> {
        let mut references = Vec::new();
        let mut errors = Vec::new();
        let text = self.expand_collect(input, &mut Vec::new(), &mut references, &mut errors);
        if !errors.is_empty() {
            return Err(aggregate_errors(errors));
        }
        Ok(ResolvedText { text, references })
    }

    fn expand_collect(
        &self,
        input: &str,
        stack: &mut Vec<String>,
        references: &mut Vec<ResolvedVariable>,
        errors: &mut Vec<VariableResolutionError>,
    ) -> String {
        let mut output = String::with_capacity(input.len());
        let mut rest = input;
        while let Some(open) = rest.find("{{") {
            output.push_str(&rest[..open]);
            let after_open = &rest[open + 2..];
            let Some(close) = after_open.find("}}") else {
                output.push_str(&rest[open..]);
                rest = "";
                break;
            };
            let name = after_open[..close].trim();
            if name.is_empty() {
                output.push_str("{{}}");
            } else {
                if let Some(index) = stack.iter().position(|item| item == name) {
                    let mut chain = stack[index..].to_vec();
                    chain.push(name.to_owned());
                    errors.push(self.contextualize(
                        VariableResolutionError::Cycle(chain),
                        &format!("{{{{{name}}}}}"),
                        stack,
                    ));
                    output.push_str(&rest[open..open + close + 4]);
                } else if let Some((scope, definition, shadowed)) = self.find(name) {
                    stack.push(name.to_owned());
                    let error_count = errors.len();
                    let value = self.expand_collect(&definition.value, stack, references, errors);
                    stack.pop();
                    if errors.len() == error_count {
                        references.push(ResolvedVariable {
                            name: name.to_owned(),
                            value: value.clone(),
                            winning_scope: scope,
                            source: definition.source.clone(),
                            shadowed,
                        });
                    }
                    output.push_str(&value);
                } else {
                    errors.push(self.contextualize(
                        VariableResolutionError::Unresolved(name.to_owned()),
                        &format!("{{{{{name}}}}}"),
                        stack,
                    ));
                    output.push_str(&rest[open..open + close + 4]);
                }
            }
            rest = &after_open[close + 2..];
        }
        output.push_str(rest);
        output
    }

    fn contextualize(
        &self,
        error: VariableResolutionError,
        expression: &str,
        stack: &[String],
    ) -> VariableResolutionError {
        let source_chain = stack
            .iter()
            .filter_map(|name| {
                self.find(name)
                    .map(|(scope, definition, _)| (name.clone(), scope, definition.source.clone()))
            })
            .collect();
        VariableResolutionError::Context {
            error: Box::new(error),
            expression: expression.to_owned(),
            source_chain,
        }
    }

    fn find(
        &self,
        name: &str,
    ) -> Option<(VariableScope, &VariableDefinition, Vec<ShadowedVariable>)> {
        let mut winner = None;
        let mut shadowed = Vec::new();
        for scope in VariableScope::PRECEDENCE {
            if let Some(definition) = self.values(scope).get(name) {
                if winner.is_none() {
                    winner = Some((scope, definition));
                } else {
                    shadowed.push(ShadowedVariable {
                        scope,
                        source: definition.source.clone(),
                    });
                }
            }
        }
        winner.map(|(scope, definition)| (scope, definition, shadowed))
    }

    fn values(&self, scope: VariableScope) -> &BTreeMap<String, VariableDefinition> {
        match scope {
            VariableScope::Local => &self.local,
            VariableScope::Data => &self.data,
            VariableScope::Environment => &self.environment,
            VariableScope::Collection => &self.collection,
            VariableScope::Workspace => &self.workspace,
        }
    }

    /// Lists distinct variable names across all scopes.
    pub fn names(&self) -> BTreeSet<&str> {
        VariableScope::PRECEDENCE
            .iter()
            .flat_map(|scope| self.values(*scope).keys().map(String::as_str))
            .collect()
    }
}

fn aggregate_errors(mut errors: Vec<VariableResolutionError>) -> VariableResolutionError {
    if errors.len() == 1 {
        errors.pop().expect("one error was checked")
    } else {
        VariableResolutionError::Multiple(errors)
    }
}

fn strip_context(error: VariableResolutionError) -> VariableResolutionError {
    match error {
        VariableResolutionError::Context { error, .. } => strip_context(*error),
        VariableResolutionError::Multiple(errors) => {
            aggregate_errors(errors.into_iter().map(strip_context).collect())
        }
        error => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HttpMethod, NameValue};

    #[test]
    fn request_fields_resolve_variables_and_preserve_binary_body() {
        let mut scopes = VariableScopes::default();
        scopes
            .environment
            .insert("host".into(), VariableDefinition::new("example.test"));
        scopes
            .collection
            .insert("token".into(), VariableDefinition::new("abc"));
        let mut request = HttpRequest::new(HttpMethod::Get, "https://{{host}}/items");
        request.query.push(NameValue::new("id", "{{token}}"));
        request
            .headers
            .push(crate::HttpHeader::new("X-Token", b"{{token}}".to_vec()));
        request.body = Some(RequestBody(vec![0xff, 0x00]));

        scopes.resolve_request(&mut request).unwrap();

        assert_eq!(request.url, "https://example.test/items");
        assert_eq!(request.query[0].value, "abc");
        assert_eq!(request.headers[0].value, b"abc");
        assert_eq!(request.body.unwrap().0, [0xff, 0x00]);
    }

    #[test]
    fn unresolved_request_variable_fails_before_send() {
        let mut request = HttpRequest::new(HttpMethod::Get, "https://{{missing}}/");
        let error = VariableScopes::default()
            .resolve_request(&mut request)
            .unwrap_err();
        assert_eq!(error, VariableResolutionError::Unresolved("missing".into()));
    }

    #[test]
    fn precedence_reports_winner_and_shadowed_sources() {
        let mut scopes = VariableScopes::default();
        scopes.workspace.insert(
            "host".into(),
            VariableDefinition::from_source("workspace", "workspace.json"),
        );
        scopes.collection.insert(
            "host".into(),
            VariableDefinition::from_source("collection", "collection.json"),
        );
        scopes.environment.insert(
            "host".into(),
            VariableDefinition::from_source("environment", "environments/test.json"),
        );
        let resolved = scopes.resolve("host").unwrap().unwrap();
        assert_eq!(resolved.value, "environment");
        assert_eq!(resolved.winning_scope, VariableScope::Environment);
        assert_eq!(resolved.source.as_deref(), Some("environments/test.json"));
        assert_eq!(
            resolved
                .shadowed
                .iter()
                .map(|item| item.scope)
                .collect::<Vec<_>>(),
            vec![VariableScope::Collection, VariableScope::Workspace]
        );
    }

    #[test]
    fn local_runtime_and_data_values_override_environment() {
        let mut scopes = VariableScopes::default();
        scopes
            .environment
            .insert("token".into(), VariableDefinition::new("env"));
        scopes
            .data
            .insert("token".into(), VariableDefinition::new("row"));
        scopes
            .local
            .insert("token".into(), VariableDefinition::new("runtime"));
        assert_eq!(scopes.resolve("token").unwrap().unwrap().value, "runtime");
        scopes.local.clear();
        assert_eq!(scopes.resolve("token").unwrap().unwrap().value, "row");
    }

    #[test]
    fn narrowest_scope_wins_across_all_postman_variable_scopes() {
        let mut scopes = VariableScopes::default();
        scopes
            .workspace
            .insert("token".into(), VariableDefinition::new("global"));
        scopes
            .collection
            .insert("token".into(), VariableDefinition::new("collection"));
        scopes
            .environment
            .insert("token".into(), VariableDefinition::new("environment"));
        scopes
            .data
            .insert("token".into(), VariableDefinition::new("data"));
        scopes
            .local
            .insert("token".into(), VariableDefinition::new("local"));

        let resolved = scopes.resolve("token").unwrap().unwrap();
        assert_eq!(resolved.value, "local");
        assert_eq!(resolved.winning_scope, VariableScope::Local);
        assert_eq!(
            resolved
                .shadowed
                .iter()
                .map(|item| item.scope)
                .collect::<Vec<_>>(),
            vec![
                VariableScope::Data,
                VariableScope::Environment,
                VariableScope::Collection,
                VariableScope::Workspace,
            ]
        );
    }

    #[test]
    fn request_values_override_collection_and_collection_overrides_workspace() {
        let mut scopes = VariableScopes::default();
        scopes
            .workspace
            .insert("apiUrl".into(), VariableDefinition::new("workspace-url"));
        scopes
            .collection
            .insert("apiUrl".into(), VariableDefinition::new("collection-url"));

        let collection_value = scopes.resolve("apiUrl").unwrap().unwrap();
        assert_eq!(collection_value.value, "collection-url");
        assert_eq!(collection_value.winning_scope, VariableScope::Collection);
        assert_eq!(collection_value.shadowed[0].scope, VariableScope::Workspace);

        scopes
            .local
            .insert("apiUrl".into(), VariableDefinition::new("request-url"));
        let request_value = scopes.resolve("apiUrl").unwrap().unwrap();
        assert_eq!(request_value.value, "request-url");
        assert_eq!(request_value.winning_scope, VariableScope::Local);
        assert_eq!(request_value.shadowed[0].scope, VariableScope::Collection);
        assert_eq!(request_value.shadowed[1].scope, VariableScope::Workspace);
    }

    #[test]
    fn resolves_nested_references_and_keeps_empty_distinct_from_missing() {
        let mut scopes = VariableScopes::default();
        scopes.environment.insert(
            "base".into(),
            VariableDefinition::new("https://example.test"),
        );
        scopes
            .environment
            .insert("url".into(), VariableDefinition::new("{{base}}/items"));
        scopes
            .environment
            .insert("empty".into(), VariableDefinition::new(""));
        assert_eq!(
            scopes.resolve_text("{{url}}?q={{empty}}").unwrap().text,
            "https://example.test/items?q="
        );
        assert_eq!(scopes.resolve("empty").unwrap().unwrap().value, "");
        assert_eq!(scopes.resolve("missing").unwrap(), None);
        assert_eq!(
            scopes.resolve_text("{{missing}}").unwrap_err(),
            VariableResolutionError::Unresolved("missing".into())
        );
    }

    #[test]
    fn reports_all_unresolved_and_cyclic_references_in_a_template_expression() {
        let mut scopes = VariableScopes::default();
        scopes.collection.insert(
            "base".into(),
            VariableDefinition::new("{{missing_a}} and {{missing_b}}"),
        );
        scopes
            .collection
            .insert("loop".into(), VariableDefinition::new("{{loop}}"));

        let error = scopes
            .resolve_text("{{base}}; {{missing_c}}; {{loop}}")
            .unwrap_err();

        assert_eq!(
            error,
            VariableResolutionError::Multiple(vec![
                VariableResolutionError::Unresolved("missing_a".into()),
                VariableResolutionError::Unresolved("missing_b".into()),
                VariableResolutionError::Unresolved("missing_c".into()),
                VariableResolutionError::Cycle(vec!["loop".into(), "loop".into()]),
            ])
        );
        assert_eq!(
            error.to_string(),
            "unresolved variable `missing_a`; unresolved variable `missing_b`; unresolved variable `missing_c`; cyclic variable reference: loop -> loop"
        );
    }

    #[test]
    fn detailed_resolution_identifies_the_source_expression_and_definitions() {
        let mut scopes = VariableScopes::default();
        scopes.environment.insert(
            "base_url".into(),
            VariableDefinition::from_source("https://{{missing_host}}", "environment Staging"),
        );

        let error = scopes
            .resolve_text_with_diagnostics("{{base_url}}/items")
            .unwrap_err();

        assert_eq!(
            error,
            VariableResolutionError::Context {
                error: Box::new(VariableResolutionError::Unresolved("missing_host".into())),
                expression: "{{missing_host}}".into(),
                source_chain: vec![(
                    "base_url".into(),
                    VariableScope::Environment,
                    Some("environment Staging".into()),
                )],
            }
        );
        assert!(
            error
                .to_string()
                .contains("in expression `{{missing_host}}`")
        );
        assert!(
            error
                .to_string()
                .contains("base_url (Environment, environment Staging)")
        );
        assert_eq!(
            scopes.resolve_text("{{base_url}}/items").unwrap_err(),
            VariableResolutionError::Unresolved("missing_host".into())
        );
    }

    #[test]
    fn reports_complete_cycle_chain() {
        let mut scopes = VariableScopes::default();
        scopes
            .collection
            .insert("a".into(), VariableDefinition::new("{{b}}"));
        scopes
            .environment
            .insert("b".into(), VariableDefinition::new("{{c}}"));
        scopes
            .local
            .insert("c".into(), VariableDefinition::new("{{a}}"));
        assert_eq!(
            scopes.resolve("a").unwrap_err(),
            VariableResolutionError::Cycle(vec!["a".into(), "b".into(), "c".into(), "a".into()])
        );
    }
}
