use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use crate::{
    Application, HttpHeader, HttpMethod, HttpRequest, HttpResponse, NetworkEvent,
    NetworkEventComponent, NetworkEventLevel, ScriptContext, ScriptError, ScriptExecutionResult,
    ScriptHeader, ScriptLimits, ScriptRequestContext, ScriptResponseContext,
    ScriptTransportErrorContext, VariableDefinition, VariableScopes, compose_url_query,
    parse_url_query,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScriptStage {
    PreRequest,
    PostResponse,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScriptStageError {
    pub stage: ScriptStage,
    pub error: ScriptError,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScriptedHttpExecution {
    pub correlation_id: String,
    pub events: Vec<NetworkEvent>,
    pub request: HttpRequest,
    pub response: Result<HttpResponse, String>,
    pub variables: BTreeMap<String, String>,
    pub variable_scopes: VariableScopes,
    pub pre_request: Option<ScriptExecutionResult>,
    pub post_response: Option<ScriptExecutionResult>,
    pub script_error: Option<ScriptStageError>,
}

impl Application {
    pub async fn execute_http_with_scripts(
        &self,
        request: HttpRequest,
        pre_request_script: &str,
        post_response_script: &str,
        variables: BTreeMap<String, String>,
        limits: ScriptLimits,
    ) -> ScriptedHttpExecution {
        let mut scopes = VariableScopes::default();
        scopes.local.extend(
            variables
                .into_iter()
                .map(|(name, value)| (name, VariableDefinition::new(value))),
        );
        self.execute_http_with_variable_scopes(
            request,
            pre_request_script,
            post_response_script,
            scopes,
            limits,
        )
        .await
    }

    pub async fn execute_http_with_variable_scopes(
        &self,
        request: HttpRequest,
        pre_request_script: &str,
        post_response_script: &str,
        scopes: VariableScopes,
        limits: ScriptLimits,
    ) -> ScriptedHttpExecution {
        self.execute_http_with_variable_scopes_and_events(
            request,
            pre_request_script,
            post_response_script,
            scopes,
            limits,
            None,
        )
        .await
    }

    pub async fn execute_http_with_variable_scopes_and_events(
        &self,
        request: HttpRequest,
        pre_request_script: &str,
        post_response_script: &str,
        scopes: VariableScopes,
        limits: ScriptLimits,
        event_sender: Option<tokio::sync::mpsc::UnboundedSender<NetworkEvent>>,
    ) -> ScriptedHttpExecution {
        self.execute_http_with_variable_scopes_and_events_internal(
            request,
            pre_request_script,
            post_response_script,
            scopes,
            limits,
            event_sender,
            false,
        )
        .await
    }

    pub async fn execute_http_with_variable_scopes_and_events_in_session(
        &self,
        request: HttpRequest,
        pre_request_script: &str,
        post_response_script: &str,
        scopes: VariableScopes,
        limits: ScriptLimits,
        event_sender: Option<tokio::sync::mpsc::UnboundedSender<NetworkEvent>>,
    ) -> ScriptedHttpExecution {
        self.execute_http_with_variable_scopes_and_events_internal(
            request,
            pre_request_script,
            post_response_script,
            scopes,
            limits,
            event_sender,
            true,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_http_with_variable_scopes_and_events_internal(
        &self,
        mut request: HttpRequest,
        pre_request_script: &str,
        post_response_script: &str,
        mut scopes: VariableScopes,
        limits: ScriptLimits,
        event_sender: Option<tokio::sync::mpsc::UnboundedSender<NetworkEvent>>,
        use_session_cookie_jar: bool,
    ) -> ScriptedHttpExecution {
        let correlation_id = uuid::Uuid::new_v4().to_string();
        let mut events = NetworkEventCollector::new(event_sender);
        let script_event_sender = events.sender.clone();
        events.push(NetworkEvent::new(
            &correlation_id,
            NetworkEventLevel::Info,
            NetworkEventComponent::Runner,
            "execution started",
        ));
        let mut variables = scopes
            .names()
            .into_iter()
            .filter_map(|name| {
                scopes
                    .resolve(name)
                    .ok()
                    .flatten()
                    .map(|value| (name.to_owned(), value.value))
            })
            .collect();
        let mut pre_request = None;
        let mut post_response = None;
        let mut script_error = None;

        if !pre_request_script.trim().is_empty() {
            events.push(NetworkEvent::new(
                &correlation_id,
                NetworkEventLevel::Info,
                NetworkEventComponent::Script,
                "pre-request script started",
            ));
            let request_context = match script_request_context(&request) {
                Ok(context) => context,
                Err(error) => {
                    events.push(NetworkEvent::new(
                        &correlation_id,
                        NetworkEventLevel::Error,
                        NetworkEventComponent::Script,
                        "pre-request script request context is invalid",
                    ));
                    return ScriptedHttpExecution {
                        correlation_id,
                        events: events.into_events(),
                        request: request.clone(),
                        response: Err(error),
                        variables,
                        variable_scopes: scopes.clone(),
                        pre_request,
                        post_response,
                        script_error,
                    };
                }
            };
            let child_events = Arc::new(Mutex::new(Vec::new()));
            let script_result = crate::scripts::execute_with_http_context(
                pre_request_script,
                scopes.clone(),
                ScriptContext {
                    request: Some(request_context),
                    response: None,
                    transport_error: None,
                },
                limits.clone(),
                crate::scripts::ScriptHttpEnvironment {
                    application: self.clone(),
                    request_settings: request.clone(),
                    correlation_id: correlation_id.clone(),
                    event_sender: script_event_sender.clone(),
                    child_events: Arc::clone(&child_events),
                    use_session_cookie_jar,
                },
            )
            .await;
            events.push_already_sent(child_events);
            match script_result {
                Ok(result) => {
                    push_assertion_summary(&mut events, &correlation_id, "pre-request", &result);
                    variables = result.variables.clone();
                    scopes = result.variable_scopes.clone();
                    if let Some(script_request) = &result.context.request {
                        request.method = match script_request.method.to_ascii_uppercase().as_str() {
                            "GET" => HttpMethod::Get,
                            "HEAD" => HttpMethod::Head,
                            "POST" => HttpMethod::Post,
                            "PUT" => HttpMethod::Put,
                            "PATCH" => HttpMethod::Patch,
                            "DELETE" => HttpMethod::Delete,
                            "OPTIONS" => HttpMethod::Options,
                            "TRACE" => HttpMethod::Trace,
                            _ => HttpMethod::Custom(script_request.method.clone()),
                        };
                        match parse_url_query(&script_request.url) {
                            Ok((url, query)) => {
                                request.url = url;
                                request.query = query;
                            }
                            Err(error) => {
                                let error = ScriptError::JavaScript(format!(
                                    "pre-request script produced an invalid URL: {error}"
                                ));
                                script_error = Some(ScriptStageError {
                                    stage: ScriptStage::PreRequest,
                                    error: error.clone(),
                                });
                                events.push(NetworkEvent::new(
                                    &correlation_id,
                                    NetworkEventLevel::Error,
                                    NetworkEventComponent::Script,
                                    "pre-request script produced an invalid request URL",
                                ));
                                return ScriptedHttpExecution {
                                    correlation_id,
                                    events: events.into_events(),
                                    request,
                                    response: Err(error.to_string()),
                                    variables,
                                    variable_scopes: scopes.clone(),
                                    pre_request: Some(result),
                                    post_response,
                                    script_error,
                                };
                            }
                        }
                        request.headers = script_request
                            .headers
                            .iter()
                            .map(|header| {
                                HttpHeader::new(&header.key, header.value.as_bytes().to_vec())
                            })
                            .collect();
                    }
                    pre_request = Some(result);
                }
                Err(error) => {
                    script_error = Some(ScriptStageError {
                        stage: ScriptStage::PreRequest,
                        error: error.clone(),
                    });
                    events.push(NetworkEvent::new(
                        &correlation_id,
                        NetworkEventLevel::Error,
                        NetworkEventComponent::Script,
                        "pre-request script failed",
                    ));
                    return ScriptedHttpExecution {
                        correlation_id,
                        events: events.into_events(),
                        request,
                        response: Err(format!("pre-request script failed: {error}")),
                        variables,
                        variable_scopes: scopes.clone(),
                        pre_request,
                        post_response,
                        script_error,
                    };
                }
            }
            events.push(NetworkEvent::new(
                &correlation_id,
                NetworkEventLevel::Info,
                NetworkEventComponent::Script,
                "pre-request script completed",
            ));
        }

        if let Err(error) = scopes.resolve_request(&mut request) {
            events.push(NetworkEvent::new(
                &correlation_id,
                NetworkEventLevel::Error,
                NetworkEventComponent::Validation,
                "request variable resolution failed",
            ));
            return ScriptedHttpExecution {
                correlation_id,
                events: events.into_events(),
                request,
                response: Err(error.to_string()),
                variables,
                variable_scopes: scopes.clone(),
                pre_request,
                post_response,
                script_error,
            };
        }

        push_transport_preflight_events(
            &mut events,
            &correlation_id,
            request.verify_tls_certificates,
        );
        let on_large_media_body = |body_bytes: u64, declared: bool| {
            let mut event = NetworkEvent::new(
                &correlation_id,
                NetworkEventLevel::Warning,
                NetworkEventComponent::Transport,
                "large media response exceeds the inline preview warning threshold",
            );
            event
                .fields
                .insert("body_size_bytes".into(), body_bytes.to_string());
            event.fields.insert(
                "size_source".into(),
                if declared {
                    "content_length"
                } else {
                    "received_bytes"
                }
                .into(),
            );
            event.fields.insert(
                "warning_threshold_bytes".into(),
                crate::http::LARGE_MEDIA_RESPONSE_WARNING_BYTES.to_string(),
            );
            events.push(event);
        };
        let response = if use_session_cookie_jar {
            self.execute_http_with_body_progress_in_session(request.clone(), on_large_media_body)
                .await
        } else {
            self.execute_http_with_body_progress(request.clone(), on_large_media_body)
                .await
        };
        match &response {
            Ok(response) => {
                let mut event = NetworkEvent::new(
                    &correlation_id,
                    NetworkEventLevel::Info,
                    NetworkEventComponent::Transport,
                    "HTTP response received",
                );
                event
                    .fields
                    .insert("status".into(), response.status.to_string());
                event.fields.insert(
                    "elapsed_ms".into(),
                    response.elapsed.as_millis().to_string(),
                );
                events.push(event);
            }
            Err(_) => events.push(NetworkEvent::new(
                &correlation_id,
                NetworkEventLevel::Error,
                NetworkEventComponent::Transport,
                "HTTP transport failed",
            )),
        }
        if !post_response_script.trim().is_empty() {
            let response_context_limit = u64::try_from(limits.memory_bytes / 16)
                .unwrap_or(u64::MAX)
                .min(crate::scripts::MAX_RESPONSE_CONTEXT_BYTES);
            let mut response_context_error = None;
            let response_context = match &response {
                Ok(response) => match response_context(response, response_context_limit) {
                    Ok(context) => Some(context),
                    Err(error) => {
                        response_context_error = Some(error);
                        None
                    }
                },
                Err(_) => None,
            };
            if response_context_error.is_some() {
                events.push(NetworkEvent::new(
                    &correlation_id,
                    NetworkEventLevel::Error,
                    NetworkEventComponent::Script,
                    "post-response script could not read the response body",
                ));
            } else {
                events.push(NetworkEvent::new(
                    &correlation_id,
                    NetworkEventLevel::Info,
                    NetworkEventComponent::Script,
                    "post-response script started",
                ));
            }
            let request_context = script_request_context(&request).ok();
            let transport_error =
                response
                    .as_ref()
                    .err()
                    .map(|error| ScriptTransportErrorContext {
                        message: error.to_string(),
                    });
            let child_events = Arc::new(Mutex::new(Vec::new()));
            let script_result = if let Some(error) = response_context_error {
                Err(error)
            } else {
                crate::scripts::execute_with_http_context(
                    post_response_script,
                    scopes.clone(),
                    ScriptContext {
                        request: request_context,
                        response: response_context,
                        transport_error,
                    },
                    limits,
                    crate::scripts::ScriptHttpEnvironment {
                        application: self.clone(),
                        request_settings: request.clone(),
                        correlation_id: correlation_id.clone(),
                        event_sender: script_event_sender.clone(),
                        child_events: Arc::clone(&child_events),
                        use_session_cookie_jar,
                    },
                )
                .await
            };
            events.push_already_sent(child_events);
            match script_result {
                Ok(result) => {
                    push_assertion_summary(&mut events, &correlation_id, "post-response", &result);
                    variables = result.variables.clone();
                    scopes = result.variable_scopes.clone();
                    post_response = Some(result);
                }
                Err(error) => {
                    script_error = Some(ScriptStageError {
                        stage: ScriptStage::PostResponse,
                        error,
                    });
                    events.push(NetworkEvent::new(
                        &correlation_id,
                        NetworkEventLevel::Error,
                        NetworkEventComponent::Script,
                        "post-response script failed",
                    ));
                }
            }
            if script_error.is_none() {
                events.push(NetworkEvent::new(
                    &correlation_id,
                    NetworkEventLevel::Info,
                    NetworkEventComponent::Script,
                    "post-response script completed",
                ));
            }
        }

        events.push(NetworkEvent::new(
            &correlation_id,
            NetworkEventLevel::Info,
            NetworkEventComponent::Runner,
            "execution completed",
        ));
        ScriptedHttpExecution {
            correlation_id,
            events: events.into_events(),
            request,
            response: response.map_err(|error| error.to_string()),
            variables,
            variable_scopes: scopes,
            pre_request,
            post_response,
            script_error,
        }
    }
}

struct NetworkEventCollector {
    events: Vec<NetworkEvent>,
    sender: Option<tokio::sync::mpsc::UnboundedSender<NetworkEvent>>,
}

fn push_transport_preflight_events(
    events: &mut NetworkEventCollector,
    correlation_id: &str,
    verify_tls_certificates: bool,
) {
    if !verify_tls_certificates {
        events.push(NetworkEvent::new(
            correlation_id,
            NetworkEventLevel::Warning,
            NetworkEventComponent::Transport,
            "TLS certificate verification is disabled for this request",
        ));
    }
    events.push(NetworkEvent::new(
        correlation_id,
        NetworkEventLevel::Info,
        NetworkEventComponent::Transport,
        "HTTP request started",
    ));
}

impl NetworkEventCollector {
    fn new(sender: Option<tokio::sync::mpsc::UnboundedSender<NetworkEvent>>) -> Self {
        Self {
            events: Vec::new(),
            sender,
        }
    }

    fn push(&mut self, event: NetworkEvent) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(event.clone());
        }
        self.events.push(event);
    }

    fn push_already_sent(&mut self, child_events: Arc<Mutex<Vec<NetworkEvent>>>) {
        if let Ok(mut child_events) = child_events.lock() {
            self.events.append(&mut child_events);
        }
    }

    fn into_events(self) -> Vec<NetworkEvent> {
        self.events
    }
}

fn push_assertion_summary(
    events: &mut NetworkEventCollector,
    correlation_id: &str,
    stage: &str,
    result: &ScriptExecutionResult,
) {
    if result.tests.is_empty() {
        return;
    }
    let passed = result.tests.iter().filter(|test| test.passed).count();
    let failed = result.tests.len() - passed;
    let level = if failed == 0 {
        NetworkEventLevel::Info
    } else {
        NetworkEventLevel::Error
    };
    let mut event = NetworkEvent::new(
        correlation_id,
        level,
        NetworkEventComponent::Assertion,
        if failed == 0 {
            "script assertions passed"
        } else {
            "script assertions failed"
        },
    );
    event.fields.insert("stage".into(), stage.into());
    event
        .fields
        .insert("total".into(), result.tests.len().to_string());
    event.fields.insert("passed".into(), passed.to_string());
    event.fields.insert("failed".into(), failed.to_string());
    events.push(event);
}

fn script_request_context(request: &HttpRequest) -> Result<ScriptRequestContext, String> {
    let method = match &request.method {
        HttpMethod::Get => "GET",
        HttpMethod::Head => "HEAD",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
        HttpMethod::Options => "OPTIONS",
        HttpMethod::Trace => "TRACE",
        HttpMethod::Custom(method) => method,
    };
    Ok(ScriptRequestContext {
        method: method.to_owned(),
        url: compose_url_query(&request.url, &request.query)?,
        headers: request
            .headers
            .iter()
            .filter(|header| header.enabled)
            .map(|header| ScriptHeader {
                key: header.name.clone(),
                value: String::from_utf8_lossy(&header.value).into_owned(),
            })
            .collect(),
    })
}

fn response_context(
    response: &HttpResponse,
    max_body_bytes: u64,
) -> Result<ScriptResponseContext, ScriptError> {
    if response.body.len() > max_body_bytes {
        return Err(ScriptError::ResponseBodyTooLarge {
            size_bytes: response.body.len(),
            limit_bytes: max_body_bytes,
        });
    }
    let body = response
        .body
        .read_all()
        .map_err(|error| ScriptError::ResponseContext(error.to_string()))?;
    Ok(ScriptResponseContext {
        code: response.status,
        status: response.reason.clone().unwrap_or_default(),
        headers: response
            .headers
            .iter()
            .map(|header| ScriptHeader {
                key: header.name.clone(),
                value: String::from_utf8_lossy(&header.value).into_owned(),
            })
            .collect(),
        text: String::from_utf8_lossy(&body).into_owned(),
        response_time_ms: response.elapsed.as_millis(),
        response_size: usize::try_from(response.body.len()).unwrap_or(usize::MAX),
    })
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    use super::*;

    #[test]
    fn script_response_context_rejects_body_over_its_memory_budget() {
        let response = HttpResponse {
            status: 200,
            reason: Some("OK".into()),
            version: "HTTP/1.1".into(),
            headers: Vec::new(),
            request_headers: Vec::new(),
            body: b"12345".to_vec().into(),
            elapsed: std::time::Duration::ZERO,
            timing: Default::default(),
            final_url: "http://example.test/".into(),
            redirect_chain: Vec::new(),
            warnings: Vec::new(),
        };

        let error = response_context(&response, 4).unwrap_err();

        assert_eq!(
            error,
            ScriptError::ResponseBodyTooLarge {
                size_bytes: 5,
                limit_bytes: 4,
            }
        );
        assert_eq!(response_context(&response, 5).unwrap().text, "12345");
    }

    #[tokio::test]
    async fn failed_variable_resolution_returns_correlated_redacted_events() {
        let application = Application::new().unwrap();
        let mut request = HttpRequest::new(HttpMethod::Get, "https://{{missing}}/items");
        request.url = "https://{{missing}}/items".into();
        let execution = application
            .execute_http_with_variable_scopes(
                request,
                "",
                "",
                VariableScopes::default(),
                ScriptLimits::default(),
            )
            .await;
        assert!(!execution.correlation_id.is_empty());
        assert!(!execution.events.is_empty());
        assert!(
            execution
                .events
                .iter()
                .all(|event| event.correlation_id == execution.correlation_id)
        );
        assert!(execution.events.iter().any(|event| {
            event.component == NetworkEventComponent::Validation
                && event.level == NetworkEventLevel::Error
        }));
        assert!(execution.events.iter().all(|event| {
            !event.message.contains("missing")
                && event.fields.values().all(|value| value != "{{missing}}")
        }));
    }

    #[tokio::test]
    async fn successful_execution_events_omit_url_header_and_body_secrets() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let _ = stream.read(&mut request).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
        });

        let url_secret = "url-secret-7f21";
        let header_secret = "header-secret-8a42";
        let body_secret = "body-secret-9b63";
        let mut request = HttpRequest::new(
            HttpMethod::Post,
            format!("http://{address}/items?token={url_secret}"),
        );
        request.headers.push(HttpHeader::new(
            "X-Private-Value",
            header_secret.as_bytes().to_vec(),
        ));
        request.body = Some(crate::RequestBody(body_secret.as_bytes().to_vec()));

        let application = Application::new().unwrap();
        let execution = application
            .execute_http_with_variable_scopes(
                request,
                "",
                "",
                VariableScopes::default(),
                ScriptLimits::default(),
            )
            .await;
        server.join().unwrap();

        assert!(execution.response.is_ok());
        let serialized_events = execution
            .events
            .iter()
            .map(|event| event.to_json().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        for secret in [url_secret, header_secret, body_secret] {
            assert!(!serialized_events.contains(secret));
        }
    }

    #[tokio::test]
    async fn scripts_read_matching_session_cookies_before_and_after_http_execution() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let _ = stream.read(&mut request).unwrap();
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nSet-Cookie: theme=after; Path=/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
        });

        let application = Application::new().unwrap();
        application
            .set_session_cookie(crate::HttpCookie {
                name: "sid".into(),
                value: "before".into(),
                domain: "127.0.0.1".into(),
                host_only: true,
                path: "/".into(),
                expires: None,
                max_age: None,
                secure: false,
                http_only: false,
                same_site: None,
            })
            .await
            .unwrap();
        application
            .set_session_cookie(crate::HttpCookie {
                name: "sid".into(),
                value: "path-specific".into(),
                domain: "127.0.0.1".into(),
                host_only: true,
                path: "/profile".into(),
                expires: None,
                max_age: None,
                secure: false,
                http_only: false,
                same_site: None,
            })
            .await
            .unwrap();
        application
            .set_session_cookie(crate::HttpCookie {
                name: "other".into(),
                value: "unrelated".into(),
                domain: "other.test".into(),
                host_only: true,
                path: "/".into(),
                expires: None,
                max_age: None,
                secure: false,
                http_only: false,
                same_site: None,
            })
            .await
            .unwrap();

        let mut scopes = VariableScopes::default();
        scopes.environment.insert(
            "host".into(),
            crate::VariableDefinition::new(address.to_string()),
        );
        let execution = application
            .execute_http_with_variable_scopes_and_events_in_session(
                HttpRequest::new(HttpMethod::Get, "http://{{host}}/profile"),
                "pm.test('request cookie', () => { if (!pm.cookies.has('sid') || pm.cookies.get('sid') !== 'path-specific' || pm.cookies.toObject().sid !== 'path-specific' || pm.cookies.has('other')) throw new Error('request cookie missing or incorrectly scoped'); });",
                "pm.test('response cookie', () => { if (pm.cookies.get('theme') !== 'after' || pm.cookies.get('sid') !== 'path-specific') throw new Error('updated cookie missing'); });",
                scopes,
                ScriptLimits::default(),
                None,
            )
            .await;
        server.join().unwrap();

        assert!(execution.response.is_ok());
        assert!(execution.pre_request.unwrap().tests[0].passed);
        assert!(execution.post_response.unwrap().tests[0].passed);
    }

    #[tokio::test]
    async fn cookie_jar_scripts_use_allowlisted_core_session_with_promises_and_callbacks() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            loop {
                let read = stream.read(&mut buffer).unwrap();
                request.extend_from_slice(&buffer[..read]);
                if read == 0 || request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nSet-Cookie: post=done; Path=/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
            request
        });

        let application = Application::new().unwrap();
        application
            .allow_cookie_script_domain("127.0.0.1")
            .await
            .unwrap();
        let mut scopes = VariableScopes::default();
        scopes.environment.insert(
            "host".into(),
            crate::VariableDefinition::new(address.to_string()),
        );
        let pre_script = r#"
          const jar = pm.cookies.jar();
          const target = "http://{{host}}/profile";
          await jar.set(target, "scripted", "before");
          const value = await jar.get(target, "scripted");
          const all = await jar.getAll(target);
          const callbackCookie = await new Promise((resolve, reject) => {
            jar.set(target, { name: "callback", value: "yes" }, (error, cookie) =>
              error ? reject(error) : resolve(cookie));
          });
          let blockedDomain = false;
          try { await jar.get("http://not-allowed.test/", "private"); }
          catch (_) { blockedDomain = true; }
          pm.test("allowlisted cookie jar", () => {
            if (value !== "before" || all.length !== 1 || callbackCookie.name !== "callback" || !blockedDomain)
              throw new Error("cookie jar operation failed");
          });
        "#;
        let post_script = format!(
            "pm.test('response cookie update', async () => {{ const value = await pm.cookies.jar().get('http://{address}/profile', 'post'); if (value !== 'done') throw new Error('response cookie missing'); }});"
        );
        let execution = application
            .execute_http_with_variable_scopes_and_events_in_session(
                HttpRequest::new(HttpMethod::Get, "http://{{host}}/profile"),
                pre_script,
                &post_script,
                scopes,
                ScriptLimits::default(),
                None,
            )
            .await;
        let request = String::from_utf8_lossy(&server.join().unwrap()).to_ascii_lowercase();

        assert!(execution.response.is_ok());
        assert!(
            request.contains("cookie: scripted=before; callback=yes"),
            "{request}"
        );
        assert!(execution.pre_request.unwrap().tests[0].passed);
        assert!(execution.post_response.unwrap().tests[0].passed);
        assert_eq!(application.session_cookies().await.len(), 3);
    }

    #[tokio::test]
    async fn large_media_response_warns_and_skips_over_limit_post_response_script() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let body = vec![b'x'; crate::http::LARGE_MEDIA_RESPONSE_WARNING_BYTES as usize + 1];
        let body_length = body.len();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut chunk = [0; 1024];
            loop {
                let read = stream.read(&mut chunk).unwrap();
                request.extend_from_slice(&chunk[..read]);
                if read == 0 || request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {body_length}\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        });

        let application = Application::new().unwrap();
        let request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/image"));
        let execution = application
            .execute_http_with_variable_scopes(
                request,
                "",
                "pm.test('should not run', () => {});",
                VariableScopes::default(),
                ScriptLimits::default(),
            )
            .await;
        server.join().unwrap();

        let warning = execution
            .events
            .iter()
            .position(|event| {
                event.message == "large media response exceeds the inline preview warning threshold"
            })
            .unwrap();
        let completed = execution
            .events
            .iter()
            .position(|event| event.message == "HTTP response received")
            .unwrap();
        let warning_event = &execution.events[warning];
        assert!(warning < completed);
        assert_eq!(warning_event.level, NetworkEventLevel::Warning);
        assert_eq!(warning_event.component, NetworkEventComponent::Transport);
        assert_eq!(warning_event.correlation_id, execution.correlation_id);
        assert_eq!(
            warning_event.fields["body_size_bytes"],
            body_length.to_string()
        );
        assert_eq!(warning_event.fields["size_source"], "content_length");
        assert_eq!(
            warning_event.fields["warning_threshold_bytes"],
            crate::http::LARGE_MEDIA_RESPONSE_WARNING_BYTES.to_string()
        );
        let warning_json = warning_event.to_json();
        assert!(warning_json.get("body").is_none());
        assert!(warning_json.get("url").is_none());
        assert!(warning_json.get("headers").is_none());
        assert_eq!(
            execution.response.as_ref().unwrap().body.len(),
            body_length as u64
        );
        assert!(execution.post_response.is_none());
        assert!(matches!(
            execution.script_error,
            Some(ScriptStageError {
                stage: ScriptStage::PostResponse,
                error: ScriptError::ResponseBodyTooLarge {
                    size_bytes,
                    limit_bytes,
                },
            }) if size_bytes == body_length as u64
                && limit_bytes
                    == u64::try_from(ScriptLimits::default().memory_bytes / 16).unwrap()
        ));
        assert!(execution.events.iter().any(|event| {
            event.message == "post-response script could not read the response body"
        }));
        assert!(
            !execution
                .events
                .iter()
                .any(|event| event.message == "post-response script started")
        );
    }

    #[test]
    fn assertion_event_summarizes_counts_without_test_names_or_errors() {
        let result = crate::execute_script(
            r#"pm.test("secret test title", () => { throw new Error("secret assertion detail"); });"#,
            BTreeMap::new(),
            ScriptLimits::default(),
        )
        .unwrap();
        let mut events = NetworkEventCollector::new(None);
        push_assertion_summary(&mut events, "execution-1", "pre-request", &result);
        let event = &events.events[0];
        assert_eq!(event.component, NetworkEventComponent::Assertion);
        assert_eq!(event.level, NetworkEventLevel::Error);
        assert_eq!(event.fields["total"], "1");
        assert_eq!(event.fields["failed"], "1");
        let json = event.to_json().to_string();
        assert!(!json.contains("secret test title"));
        assert!(!json.contains("secret assertion detail"));
    }

    #[test]
    fn event_collector_publishes_events_as_soon_as_they_are_recorded() {
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let mut events = NetworkEventCollector::new(Some(sender));
        events.push(NetworkEvent::new(
            "execution-1",
            NetworkEventLevel::Info,
            NetworkEventComponent::Runner,
            "execution started",
        ));
        let event = receiver.try_recv().unwrap();
        assert_eq!(event.correlation_id, "execution-1");
        assert_eq!(event.message, "execution started");
        assert_eq!(events.into_events().len(), 1);
    }

    #[test]
    fn insecure_request_emits_a_privacy_safe_tls_warning_before_transport() {
        let mut events = NetworkEventCollector::new(None);
        push_transport_preflight_events(&mut events, "execution-1", false);
        let events = events.into_events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].level, NetworkEventLevel::Warning);
        assert_eq!(events[0].component, NetworkEventComponent::Transport);
        assert_eq!(
            events[0].message,
            "TLS certificate verification is disabled for this request"
        );
        assert_eq!(events[0].correlation_id, "execution-1");
        assert_eq!(events[1].message, "HTTP request started");
        assert!(events.iter().all(|event| event.fields.is_empty()));
    }

    #[tokio::test]
    async fn scoped_script_changes_are_used_by_request_preparation() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            loop {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            stream
                .write_all(
                    b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
            request
        });

        let application = Application::new().unwrap();
        let mut scopes = VariableScopes::default();
        scopes
            .environment
            .insert("tag".into(), VariableDefinition::new("before"));
        scopes
            .collection
            .insert("tag".into(), VariableDefinition::new("collection"));
        let mut request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/items"));
        request.query.push(crate::NameValue::new("tag", "{{tag}}"));
        let execution = application
            .execute_http_with_variable_scopes(
                request,
                "pm.environment.set('tag', 'after'); pm.variables.set('run_id', 'local');",
                "pm.collectionVariables.set('last_status', String(pm.response.code));",
                scopes,
                ScriptLimits::default(),
            )
            .await;

        assert_eq!(execution.response.as_ref().unwrap().status, 204);
        let sent_request = String::from_utf8_lossy(&server.join().unwrap()).to_ascii_lowercase();
        assert!(
            sent_request.starts_with("get /items?tag=after http/1.1"),
            "{sent_request}"
        );
        let pre_scopes = &execution.pre_request.as_ref().unwrap().variable_scopes;
        assert_eq!(pre_scopes.environment["tag"].value, "after");
        assert_eq!(pre_scopes.local["run_id"].value, "local");
        let post_scopes = &execution.post_response.as_ref().unwrap().variable_scopes;
        assert_eq!(post_scopes.collection["last_status"].value, "204");
        assert_eq!(
            execution.variable_scopes.collection["last_status"].value,
            "204"
        );
    }

    #[tokio::test]
    async fn script_send_request_awaits_json_response_and_updates_shared_variables() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let mut received = Vec::new();
            for index in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buffer = [0; 1024];
                loop {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                    if request.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                }
                received.push(String::from_utf8_lossy(&request).to_string());
                if index == 0 {
                    stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"token\":\"abc\"}",
                    ).unwrap();
                } else if index == 1 {
                    stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nokay",
                        )
                        .unwrap();
                } else {
                    stream.write_all(
                        b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    ).unwrap();
                }
            }
            received
        });

        let application = Application::new().unwrap();
        let mut request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/main"));
        request
            .query
            .push(crate::NameValue::new("token", "{{token}}"));
        let execution = application
            .execute_http_with_variable_scopes(
                request,
                &format!(
                    "const response = await pm.sendRequest('http://{address}/token');\npm.variables.set('token', response.json().token);\npm.sendRequest('http://{address}/callback', (error, result) => {{ if (error) throw error; pm.variables.set('callback_code', String(result.code)); }});"
                ),
                "",
                VariableScopes::default(),
                ScriptLimits::default(),
            )
            .await;

        assert_eq!(execution.response.as_ref().unwrap().status, 204);
        assert_eq!(
            execution.pre_request.as_ref().unwrap().variables["token"],
            "abc"
        );
        assert_eq!(
            execution.pre_request.as_ref().unwrap().variables["callback_code"],
            "200"
        );
        assert!(execution.events.iter().any(|event| {
            event.correlation_id == execution.correlation_id
                && event.component == NetworkEventComponent::Transport
                && event
                    .fields
                    .get("source")
                    .is_some_and(|source| source == "script")
        }));
        for event in execution.events.iter().filter(|event| {
            event
                .fields
                .get("source")
                .is_some_and(|source| source == "script")
        }) {
            assert_eq!(event.correlation_id, execution.correlation_id);
            let mut json = event.to_json();
            // Random UUIDs can contain the token's short hexadecimal value.
            json.as_object_mut().unwrap().remove("correlation_id");
            let json = json.to_string();
            assert!(!json.contains("/token"));
            assert!(!json.contains("abc"));
            assert!(!event.fields.contains_key("url"));
            assert!(!event.fields.contains_key("headers"));
            assert!(!event.fields.contains_key("body"));
        }
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("GET /token HTTP/1.1"));
        assert!(requests[1].starts_with("GET /callback HTTP/1.1"));
        assert!(requests[2].starts_with("GET /main?token=abc HTTP/1.1"));
    }

    #[tokio::test]
    async fn post_response_script_can_await_send_request() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buffer = [0; 1024];
                loop {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                    if request.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                }
                let response = if request.starts_with(b"GET /main ") {
                    b"HTTP/1.1 204 No Content\r\nSet-Cookie: sid=session-value; Path=/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".as_slice()
                } else {
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ready\":1}".as_slice()
                };
                requests.push(String::from_utf8_lossy(&request).to_string());
                stream.write_all(response).unwrap();
            }
            requests
        });

        let application = Application::new().unwrap();
        let request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/main"));
        let execution = application
            .execute_http_with_variable_scopes_and_events_in_session(
                request,
                "",
                &format!(
                    "const readiness = await pm.sendRequest('http://{address}/readiness');\npm.variables.set('ready', String(readiness.json().ready));"
                ),
                VariableScopes::default(),
                ScriptLimits::default(),
                None,
            )
            .await;

        assert_eq!(execution.response.as_ref().unwrap().status, 204);
        assert_eq!(execution.variable_scopes.local["ready"].value, "1");
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("GET /main HTTP/1.1"));
        assert!(requests[1].starts_with("GET /readiness HTTP/1.1"));
        assert!(
            requests[1]
                .to_ascii_lowercase()
                .contains("cookie: sid=session-value")
        );
    }

    #[tokio::test]
    async fn pre_and_post_scripts_share_request_response_and_variables() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            loop {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            stream
                .write_all(
                    b"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}",
                )
                .unwrap();
            request
        });

        let application = Application::new().unwrap();
        let mut request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/items"));
        request
            .headers
            .push(HttpHeader::new("X-Base", b"base".to_vec()));
        let execution = application
            .execute_http_with_scripts(
                request,
                r#"
                  pm.request.headers.add({ key: "X-Script", value: pm.variables.get("token") });
                  pm.request.headers.add({ key: "X-Late", value: "{{stage}}" });
                  pm.request.method = "POST";
                  pm.request.url = pm.request.url + "?from=script";
                  pm.variables.set("stage", "pre");
                "#,
                r#"
                  pm.test("response context", () => {
                    if (pm.response.code !== 201) throw new Error("wrong status");
                    if (pm.response.json().ok !== true) throw new Error("wrong body");
                    if (pm.request.headers.all[1].key !== "X-Script") throw new Error("request missing");
                  });
                  pm.variables.set("stage", "post");
                "#,
                BTreeMap::from([("token".into(), "secret".into())]),
                ScriptLimits::default(),
            )
            .await;

        let response = execution.response.as_ref().unwrap();
        assert_eq!(response.status, 201);
        assert!(execution.script_error.is_none());
        assert!(execution.pre_request.is_some());
        assert!(execution.post_response.as_ref().unwrap().tests[0].passed);
        assert_eq!(execution.variables["stage"], "post");
        let sent_request = String::from_utf8_lossy(&server.join().unwrap()).to_ascii_lowercase();
        assert!(
            sent_request.starts_with("post /items?from=script http/1.1"),
            "unexpected request: {sent_request}"
        );
        assert!(sent_request.contains("x-script: secret"));
        assert!(sent_request.contains("x-late: pre"));
    }

    #[tokio::test]
    async fn composed_collection_folder_and_request_scripts_run_in_order() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            loop {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            stream
                .write_all(
                    b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
            String::from_utf8_lossy(&request).into_owned()
        });

        let mut plan = crate::RequestScriptPlan::default();
        plan.append(
            "collection",
            "API",
            "const marker = 'collection'; pm.variables.set('stage', marker);",
            "const marker = 'collection'; if (pm.variables.get('stage') !== 'request') throw new Error('request pre order'); pm.variables.set('post_stage', marker);",
        );
        plan.append(
            "folder:auth",
            "Auth",
            "const marker = 'folder'; if (pm.variables.get('stage') !== 'collection') throw new Error('collection pre order'); pm.variables.set('stage', marker);",
            "const marker = 'folder'; if (pm.variables.get('post_stage') !== 'collection') throw new Error('collection post order'); pm.variables.set('post_stage', marker);",
        );
        plan.append(
            "request",
            "Login",
            "const marker = 'request'; if (pm.variables.get('stage') !== 'folder') throw new Error('folder pre order'); pm.variables.set('stage', marker); pm.request.headers.add({ key: 'X-Script-Order', value: marker });",
            "const marker = 'request'; if (pm.variables.get('post_stage') !== 'folder') throw new Error('folder post order'); pm.variables.set('post_stage', marker);",
        );
        let application = Application::new().unwrap();
        let execution = application
            .execute_http_with_scripts(
                HttpRequest::new(HttpMethod::Get, format!("http://{address}/")),
                &plan.pre_request_source(),
                &plan.post_response_source(),
                BTreeMap::new(),
                ScriptLimits::default(),
            )
            .await;

        assert!(
            execution.script_error.is_none(),
            "script failure: {:?}",
            execution.script_error
        );
        assert_eq!(execution.variables["stage"], "request");
        assert_eq!(execution.variables["post_stage"], "request");
        let sent_request = server.join().unwrap().to_ascii_lowercase();
        assert!(sent_request.contains("x-script-order: request"));
    }

    #[tokio::test]
    async fn post_script_receives_transport_error_without_response() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            drop(stream);
        });
        let application = Application::new().unwrap();
        let execution = application
            .execute_http_with_scripts(
                HttpRequest::new(HttpMethod::Get, format!("http://{address}/")),
                "",
                r#"pm.test("transport error context", () => {
                  if (pm.response !== undefined) throw new Error("response should be absent");
                  if (!pm.error.message) throw new Error("transport error is missing");
                });"#,
                BTreeMap::new(),
                ScriptLimits::default(),
            )
            .await;
        server.join().unwrap();

        assert!(execution.response.is_err());
        assert!(execution.script_error.is_none());
        assert!(execution.post_response.as_ref().unwrap().tests[0].passed);
    }
}
