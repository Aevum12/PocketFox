use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

pub(super) fn sensitive_data_json(report: &Value) -> String {
    fn collect(value: &Value, output: &mut Vec<Value>) {
        if let Some(data) = value.get("sensitive_data") {
            output.push(data.clone());
        }
        if let Some(steps) = value.get("steps").and_then(Value::as_array) {
            for step in steps {
                collect(step, output);
            }
        }
        if let Some(iteration) = value.get("iteration") {
            collect(iteration, output);
        }
        if let Some(iterations) = value.get("iterations").and_then(Value::as_array) {
            for iteration in iterations {
                collect(iteration, output);
            }
        }
        if let Some(environments) = value.get("environments").and_then(Value::as_array) {
            for environment in environments {
                if let Some(run) = environment.get("run") {
                    collect(run, output);
                }
            }
        }
    }

    let mut data = Vec::new();
    collect(report, &mut data);
    serde_json::to_string(&data).unwrap_or_else(|_| "[]".into())
}

/// Selects report data. Sensitive values stay omitted unless `reveal_sensitive` is explicit.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RunReportPolicy {
    pub include_request_body: bool,
    pub include_response_body: bool,
    pub include_headers: bool,
    pub excluded_headers: Vec<String>,
    pub include_variables: bool,
    pub reveal_sensitive: bool,
}

impl RunReportPolicy {
    pub fn validate(&self) -> Result<(), String> {
        if !self.reveal_sensitive
            && (self.include_request_body
                || self.include_response_body
                || self.include_headers
                || self.include_variables)
        {
            return Err(
                "including sensitive report data requires explicit reveal_sensitive permission"
                    .into(),
            );
        }
        Ok(())
    }

    pub fn includes_sensitive_data(&self) -> bool {
        self.include_request_body
            || self.include_response_body
            || self.include_headers
            || self.include_variables
    }

    pub(crate) fn metadata(&self) -> Value {
        json!({
            "request_body": if self.include_request_body { "selected_base64_when_buffered" } else { "omitted" },
            "response_body": if self.include_response_body { "selected_base64" } else { "omitted" },
            "headers": if self.include_headers { "included_base64_except_excluded" } else { "omitted" },
            "excluded_headers": self.excluded_headers,
            "variables": if self.include_variables { "included" } else { "omitted" },
            "reveal_sensitive": self.reveal_sensitive,
            "assertion_names_and_messages": "omitted",
            "diagnostic_messages": "omitted",
        })
    }

    pub(crate) fn sensitive_data(&self, execution: &crate::ScriptedHttpExecution) -> Value {
        let mut data = serde_json::Map::new();
        if self.include_request_body {
            if let Some(body) = &execution.request.body {
                data.insert(
                    "request_body_base64".into(),
                    json!(STANDARD.encode(&body.0)),
                );
                data.insert("request_body_status".into(), json!("included"));
            } else if execution.request.multipart.is_some() {
                data.insert(
                    "request_body_status".into(),
                    json!("multipart_not_embedded"),
                );
            } else if execution.request.file_body.is_some() {
                data.insert("request_body_status".into(), json!("file_not_embedded"));
            } else {
                data.insert("request_body_status".into(), json!("no_body"));
            }
        }
        if self.include_response_body
            && let Ok(response) = &execution.response
        {
            match response.body.read_all() {
                Ok(body) => {
                    data.insert("response_body_base64".into(), json!(STANDARD.encode(body)));
                    data.insert("response_body_status".into(), json!("included"));
                }
                Err(_) => {
                    data.insert("response_body_status".into(), json!("unavailable"));
                }
            }
        }
        if self.include_headers {
            let excluded = self
                .excluded_headers
                .iter()
                .map(|name| name.trim().to_ascii_lowercase())
                .collect::<std::collections::BTreeSet<_>>();
            let request_headers = execution
                .request
                .headers
                .iter()
                .filter(|header| header.enabled && !excluded.contains(&header.name.to_ascii_lowercase()))
                .map(|header| {
                    json!({"name": header.name, "value_base64": STANDARD.encode(&header.value)})
                })
                .collect::<Vec<_>>();
            data.insert("request_headers".into(), json!(request_headers));
            let response_headers = execution
                .response
                .as_ref()
                .ok()
                .into_iter()
                .flat_map(|response| response.headers.iter())
                .filter(|header| header.enabled && !excluded.contains(&header.name.to_ascii_lowercase()))
                .map(|header| {
                    json!({"name": header.name, "value_base64": STANDARD.encode(&header.value)})
                })
                .collect::<Vec<_>>();
            data.insert("response_headers".into(), json!(response_headers));
        }
        if self.include_variables {
            data.insert("variables".into(), json!(execution.variables));
        }
        Value::Object(data)
    }
}
