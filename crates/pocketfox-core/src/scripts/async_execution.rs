use super::{
    CapturedOutput, EncodedScriptContext, ScriptContext, ScriptError, ScriptExecutionResult,
    ScriptLimits, apply_variable_scope_values, decode_request_context, effective_variables,
    install_globals, map_engine_error, variable_scope_values,
};
use crate::{
    Application, HttpHeader, HttpMethod, HttpRequest, NetworkEvent, NetworkEventComponent,
    NetworkEventLevel, VariableScopes, charset::decode_response_text,
};
use rquickjs::{AsyncContext, AsyncRuntime, Function, Promise, prelude::Async};
use std::{
    cell::RefCell,
    io::{self, Write},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};

const MAX_SEND_REQUESTS: usize = 10;
const MAX_SEND_REQUEST_BODY_BYTES: usize = 8 * 1024 * 1024;

pub(crate) struct ScriptHttpEnvironment {
    pub(crate) application: Application,
    pub(crate) request_settings: HttpRequest,
    pub(crate) correlation_id: String,
    pub(crate) event_sender: Option<tokio::sync::mpsc::UnboundedSender<NetworkEvent>>,
    pub(crate) child_events: Arc<Mutex<Vec<NetworkEvent>>>,
    pub(crate) use_session_cookie_jar: bool,
}

pub(crate) async fn execute_with_http_context(
    source: &str,
    scopes: VariableScopes,
    script_context: ScriptContext,
    limits: ScriptLimits,
    environment: ScriptHttpEnvironment,
) -> Result<ScriptExecutionResult, ScriptError> {
    let ScriptHttpEnvironment {
        application,
        request_settings,
        correlation_id,
        event_sender,
        child_events,
        use_session_cookie_jar,
    } = environment;
    let cookies = if use_session_cookie_jar {
        let url = scopes
            .resolve_text(&request_settings.url)
            .map(|resolved| resolved.text)
            .unwrap_or_else(|_| request_settings.url.clone());
        application
            .session_cookies_for_url(&url)
            .await
            .unwrap_or_default()
            .into_iter()
            .fold(std::collections::BTreeMap::new(), |mut values, cookie| {
                values.entry(cookie.name).or_insert(cookie.value);
                values
            })
    } else {
        std::collections::BTreeMap::new()
    };
    let encoded_cookies = serde_json::to_string(&cookies)
        .map_err(|error| ScriptError::JavaScript(error.to_string()))?;
    if limits.timeout.is_zero()
        || limits.memory_bytes == 0
        || limits.stack_bytes == 0
        || limits.output_bytes == 0
    {
        return Err(ScriptError::InvalidLimits);
    }

    let started = Instant::now();
    let timeout_clock = Arc::new(Mutex::new(Instant::now()));
    let interrupt_clock = Arc::clone(&timeout_clock);
    let timed_out = Arc::new(AtomicBool::new(false));
    let interrupt_flag = Arc::clone(&timed_out);
    let runtime = AsyncRuntime::new().map_err(engine_error)?;
    runtime.set_memory_limit(limits.memory_bytes).await;
    runtime.set_max_stack_size(limits.stack_bytes).await;
    let timeout = limits.timeout;
    runtime
        .set_interrupt_handler(Some(Box::new(move || {
            let expired = interrupt_clock
                .lock()
                .map(|clock| clock.elapsed() >= timeout)
                .unwrap_or(true);
            if expired {
                interrupt_flag.store(true, Ordering::Relaxed);
            }
            expired
        })))
        .await;

    let context = AsyncContext::full(&runtime).await.map_err(engine_error)?;
    let output = Rc::new(RefCell::new(CapturedOutput::default()));
    let output_limit = limits.output_bytes;
    let encoded_variables = serde_json::to_string(&serde_json::json!({
        "variables": effective_variables(&scopes),
        "scopes": variable_scope_values(&scopes),
    }))
    .map_err(|error| ScriptError::JavaScript(error.to_string()))?;
    let encoded_request = serde_json::to_string(&script_context.request.as_ref().map(|request| {
        serde_json::json!({
            "method": request.method,
            "url": request.url,
            "headers": request.headers.iter().map(|header| {
                serde_json::json!({ "key": header.key, "value": header.value })
            }).collect::<Vec<_>>(),
        })
    }))
    .map_err(|error| ScriptError::JavaScript(error.to_string()))?;
    let encoded_response =
        serde_json::to_string(&script_context.response.as_ref().map(|response| {
            serde_json::json!({
                "code": response.code,
                "status": response.status,
                "headers": response.headers.iter().map(|header| {
                    serde_json::json!({ "key": header.key, "value": header.value })
                }).collect::<Vec<_>>(),
                "text": response.text,
                "responseTime": response.response_time_ms,
                "responseSize": response.response_size,
            })
        }))
        .map_err(|error| ScriptError::JavaScript(error.to_string()))?;
    let encoded_transport_error = serde_json::to_string(
        &script_context
            .transport_error
            .as_ref()
            .map(|error| serde_json::json!({ "message": error.message })),
    )
    .map_err(|error| ScriptError::JavaScript(error.to_string()))?;

    let send_count = Arc::new(AtomicUsize::new(0));
    let native_app = application.clone();
    let native_settings = request_settings.clone();
    let native_scopes = scopes.clone();
    let native_use_session_cookie_jar = use_session_cookie_jar;
    let native_timeout_clock = Arc::clone(&timeout_clock);
    let native_child_events = Arc::clone(&child_events);
    let native_event_sender = event_sender;
    let event_correlation_id = correlation_id.clone();
    let execution = tokio::time::timeout(
        request_settings.timeout,
        context.async_with(async |ctx| {
            install_globals(
                &ctx,
                Rc::clone(&output),
                output_limit,
                &encoded_variables,
                &EncodedScriptContext {
                    request: &encoded_request,
                    response: &encoded_response,
                    transport_error: &encoded_transport_error,
                    cookies: &encoded_cookies,
                },
            )
            .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;

            let request_counter = Arc::clone(&send_count);
            let app = native_app.clone();
            let settings = native_settings.clone();
            let variable_scopes = native_scopes.clone();
            let use_session_cookie_jar = native_use_session_cookie_jar;
            let timeout_clock = Arc::clone(&native_timeout_clock);
            let child_events = Arc::clone(&native_child_events);
            let event_sender = native_event_sender.clone();
            let correlation_id = event_correlation_id.clone();
            let native_send = Function::new(
                ctx.clone(),
                Async(move |input: String| {
                    let request_counter = Arc::clone(&request_counter);
                    let app = app.clone();
                    let settings = settings.clone();
                    let variable_scopes = variable_scopes.clone();
                        let use_session_cookie_jar = use_session_cookie_jar;
                    let timeout_clock = Arc::clone(&timeout_clock);
                    let child_events = Arc::clone(&child_events);
                    let event_sender = event_sender.clone();
                    let correlation_id = correlation_id.clone();
                    async move {
                        let request_number = request_counter.fetch_add(1, Ordering::Relaxed) + 1;
                        if request_number > MAX_SEND_REQUESTS {
                            return serde_json::json!({
                                "ok": false,
                                "error": format!("pm.sendRequest limit ({MAX_SEND_REQUESTS}) exceeded"),
                            }).to_string();
                        }
                        push_child_event(
                            &child_events, &event_sender, &correlation_id,
                            NetworkEventLevel::Info, "script HTTP request started",
                            request_number, None,
                        );
                        let result = execute_child_request(
                            &app,
                            &settings,
                            &variable_scopes,
                            &input,
                            use_session_cookie_jar,
                        ).await;
                        if let Ok(mut clock) = timeout_clock.lock() {
                            *clock = Instant::now();
                        }
                        match result {
                            Ok(response) => {
                                let status = response["code"].as_u64().unwrap_or_default();
                                let elapsed_ms = response["responseTime"].as_u64().unwrap_or_default();
                                push_child_event(
                                    &child_events, &event_sender, &correlation_id,
                                    NetworkEventLevel::Info, "script HTTP response received",
                                    request_number, Some((status, elapsed_ms)),
                                );
                                serde_json::json!({ "ok": true, "response": response }).to_string()
                            }
                            Err(error) => {
                                push_child_event(
                                    &child_events, &event_sender, &correlation_id,
                                    NetworkEventLevel::Error, "script HTTP request failed",
                                    request_number, None,
                                );
                                serde_json::json!({ "ok": false, "error": error }).to_string()
                            }
                        }
                    }
                }),
            )
            .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;
            ctx.globals()
                .set("__pfSendRequestNative", native_send)
                .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;

            let cookie_app = native_app.clone();
            let cookie_session_enabled = native_use_session_cookie_jar;
            let native_cookie_jar = Function::new(
                ctx.clone(),
                Async(move |input: String| {
                    let application = cookie_app.clone();
                    async move {
                        let result = if cookie_session_enabled {
                            execute_cookie_jar_operation(&application, &input).await
                        } else {
                            Err("cookie jar requires an application session".into())
                        };
                        match result {
                            Ok(value) => serde_json::json!({ "ok": true, "value": value }),
                            Err(error) => serde_json::json!({ "ok": false, "error": error }),
                        }
                        .to_string()
                    }
                }),
            )
            .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;
            ctx.globals()
                .set("__pfCookieJarNative", native_cookie_jar)
                .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;
            ctx.eval::<(), _>(super::SCRIPT_BOOTSTRAP)
                .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;
            ctx.eval::<(), _>(SEND_REQUEST_BOOTSTRAP)
                .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;

            let wrapped_source = format!(
                "(async () => {{\n{}\nawait __pfWaitForSendRequests();\nawait __pfWaitForCookieOperations();\nawait __pfWaitForTests();\n}})()",
                source
            );
            let promise = ctx
                .eval::<Promise, _>(wrapped_source)
                .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;
            promise
                .into_future::<()>()
                .await
                .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;
            let result = ctx.eval::<String, _>(
                "JSON.stringify({ scopes: __pfVariableScopes, request: __pfRequest })",
            )
            .map_err(|error| map_engine_error(&ctx, error, &timed_out))?;
            Ok::<_, ScriptError>(result)
        }),
    )
    .await
    .map_err(|_| ScriptError::Timeout)?;

    if let Err(error) = execution {
        let _ = runtime.idle().await;
        return Err(error);
    }
    runtime.idle().await;
    let result_json = execution?;
    let result: serde_json::Value = serde_json::from_str(&result_json)
        .map_err(|error| ScriptError::JavaScript(error.to_string()))?;
    let variable_scopes = apply_variable_scope_values(
        scopes,
        serde_json::from_value(
            result
                .get("scopes")
                .cloned()
                .ok_or_else(|| ScriptError::JavaScript("script variables are missing".into()))?,
        )
        .map_err(|error| ScriptError::JavaScript(error.to_string()))?,
    );
    let variables = effective_variables(&variable_scopes);
    let script_context = decode_request_context(result.get("request"), script_context);
    let captured = output.borrow();
    Ok(ScriptExecutionResult {
        variables,
        variable_scopes,
        context: script_context,
        tests: captured.tests.clone(),
        console: captured.console.clone(),
        elapsed: started.elapsed(),
        output_truncated: captured.truncated,
    })
}

fn push_child_event(
    events: &Arc<Mutex<Vec<NetworkEvent>>>,
    sender: &Option<tokio::sync::mpsc::UnboundedSender<NetworkEvent>>,
    correlation_id: &str,
    level: NetworkEventLevel,
    message: &str,
    request_number: usize,
    response: Option<(u64, u64)>,
) {
    let mut event = NetworkEvent::new(
        correlation_id,
        level,
        NetworkEventComponent::Transport,
        message,
    );
    event.fields.insert("source".into(), "script".into());
    event
        .fields
        .insert("request_number".into(), request_number.to_string());
    if let Some((status, elapsed_ms)) = response {
        event.fields.insert("status".into(), status.to_string());
        event
            .fields
            .insert("elapsed_ms".into(), elapsed_ms.to_string());
    }
    if let Some(sender) = sender {
        let _ = sender.send(event.clone());
    }
    if let Ok(mut events) = events.lock() {
        events.push(event);
    }
}

async fn execute_child_request(
    application: &Application,
    settings: &HttpRequest,
    scopes: &VariableScopes,
    input: &str,
    use_session_cookie_jar: bool,
) -> Result<serde_json::Value, String> {
    let input: serde_json::Value =
        serde_json::from_str(input).map_err(|error| error.to_string())?;
    let url = input
        .get("url")
        .and_then(serde_json::Value::as_str)
        .filter(|url| !url.trim().is_empty())
        .ok_or_else(|| "pm.sendRequest requires a URL".to_owned())?;
    let method = input
        .get("method")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("GET");
    let method = match method.to_ascii_uppercase().as_str() {
        "GET" => HttpMethod::Get,
        "HEAD" => HttpMethod::Head,
        "POST" => HttpMethod::Post,
        "PUT" => HttpMethod::Put,
        "PATCH" => HttpMethod::Patch,
        "DELETE" => HttpMethod::Delete,
        "OPTIONS" => HttpMethod::Options,
        "TRACE" => HttpMethod::Trace,
        _ => HttpMethod::Custom(method.to_owned()),
    };
    let mut request = HttpRequest::new(method, url);
    request.timeout = settings.timeout;
    request.follow_redirects = settings.follow_redirects;
    request.max_redirects = settings.max_redirects;
    request.strip_sensitive_headers_on_cross_origin =
        settings.strip_sensitive_headers_on_cross_origin;
    request
        .sensitive_headers
        .clone_from(&settings.sensitive_headers);
    let headers = input.get("headers").or_else(|| input.get("header"));
    match headers {
        Some(serde_json::Value::Array(headers)) => {
            for header in headers {
                if header.get("disabled").and_then(serde_json::Value::as_bool) == Some(true) {
                    continue;
                }
                let Some(name) = header
                    .get("key")
                    .or_else(|| header.get("name"))
                    .and_then(serde_json::Value::as_str)
                else {
                    continue;
                };
                let Some(value) = header.get("value").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                request
                    .headers
                    .push(HttpHeader::new(name, value.as_bytes().to_vec()));
            }
        }
        Some(serde_json::Value::Object(headers)) => {
            for (name, value) in headers {
                if let Some(value) = value.as_str() {
                    request
                        .headers
                        .push(HttpHeader::new(name, value.as_bytes().to_vec()));
                }
            }
        }
        _ => {}
    }
    if let Some(body) = input.get("body") {
        let body = body
            .as_str()
            .or_else(|| body.get("raw").and_then(serde_json::Value::as_str))
            .unwrap_or_default();
        if body.len() > MAX_SEND_REQUEST_BODY_BYTES {
            return Err("pm.sendRequest raw body exceeds the 8 MiB limit".to_owned());
        }
        request.body = Some(crate::RequestBody(body.as_bytes().to_vec()));
    }
    scopes
        .resolve_request(&mut request)
        .map_err(|error| error.to_string())?;
    let mut body = BoundedBody::default();
    let response = if use_session_cookie_jar {
        application
            .execute_http_to_writer_in_session(request, &mut body)
            .await
    } else {
        application.execute_http_to_writer(request, &mut body).await
    }
    .map_err(|error| error.to_string())?;
    let decoded = decode_response_text(&body.0, &response.headers, None)?;
    Ok(serde_json::json!({
        "code": response.status,
        "status": response.reason.unwrap_or_else(|| response.status.to_string()),
        "responseTime": response.elapsed.as_millis(),
        "responseSize": response.body_bytes_written,
        "headers": response.headers.iter().map(|header| serde_json::json!({
            "key": header.name,
            "value": String::from_utf8_lossy(&header.value),
        })).collect::<Vec<_>>(),
        "body": decoded.text,
    }))
}

async fn execute_cookie_jar_operation(
    application: &Application,
    input: &str,
) -> Result<serde_json::Value, String> {
    let input: serde_json::Value =
        serde_json::from_str(input).map_err(|error| error.to_string())?;
    let operation = input
        .get("operation")
        .and_then(serde_json::Value::as_str)
        .ok_or("cookie jar operation is missing")?;
    let raw_url = input
        .get("url")
        .and_then(serde_json::Value::as_str)
        .filter(|url| !url.trim().is_empty())
        .ok_or("cookie jar operation requires a URL")?;
    let url = normalize_cookie_script_url(raw_url)?;
    match operation {
        "get" => {
            let name = input
                .get("name")
                .and_then(serde_json::Value::as_str)
                .ok_or("cookie jar get requires a cookie name")?;
            let cookie = application
                .script_cookie_jar_get_all(&url)
                .await?
                .into_iter()
                .find(|cookie| cookie.name == name);
            Ok(cookie
                .map(|cookie| serde_json::Value::String(cookie.value))
                .unwrap_or(serde_json::Value::Null))
        }
        "getAll" => {
            let options = input.get("options");
            let include_http_only = options
                .and_then(|options| options.get("http"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            let include_secure = options
                .and_then(|options| options.get("secure"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            Ok(serde_json::Value::Array(
                application
                    .script_cookie_jar_get_all(&url)
                    .await?
                    .into_iter()
                    .filter(|cookie| include_http_only || !cookie.http_only)
                    .filter(|cookie| include_secure || !cookie.secure)
                    .map(script_cookie_json)
                    .collect(),
            ))
        }
        "set" => {
            let cookie = script_cookie_from_input(&url, input.get("cookie"))?;
            application
                .script_cookie_jar_set(&url, cookie.clone())
                .await?;
            Ok(script_cookie_json(cookie))
        }
        "unset" => {
            let name = input
                .get("name")
                .and_then(serde_json::Value::as_str)
                .ok_or("cookie jar unset requires a cookie name")?;
            let removed = application.script_cookie_jar_unset(&url, name).await? > 0;
            Ok(serde_json::Value::Bool(removed))
        }
        "clear" => {
            application.script_cookie_jar_clear(&url).await?;
            Ok(serde_json::Value::Null)
        }
        _ => Err(format!("unsupported cookie jar operation `{operation}`")),
    }
}

fn normalize_cookie_script_url(url: &str) -> Result<String, String> {
    let url = if url.contains("://") {
        url.to_owned()
    } else {
        format!("https://{}/", url.trim().trim_start_matches('.'))
    };
    let parsed =
        reqwest::Url::parse(&url).map_err(|error| format!("invalid cookie URL: {error}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("cookie access requires an HTTP or HTTPS URL".into());
    }
    Ok(parsed.into())
}

fn script_cookie_from_input(
    url: &str,
    input: Option<&serde_json::Value>,
) -> Result<crate::HttpCookie, String> {
    let input = input.ok_or("cookie jar set requires a cookie")?;
    let url = reqwest::Url::parse(url).map_err(|error| error.to_string())?;
    let host = url.host_str().ok_or("cookie URL has no host")?;
    let name = input
        .get("name")
        .and_then(serde_json::Value::as_str)
        .ok_or("cookie name is required")?;
    let value = input
        .get("value")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let domain = input
        .get("domain")
        .and_then(serde_json::Value::as_str)
        .unwrap_or(host)
        .trim_start_matches('.');
    let host_only = input
        .get("hostOnly")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or_else(|| input.get("domain").is_none());
    let optional_string = |name: &str| {
        input
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    Ok(crate::HttpCookie {
        name: name.to_owned(),
        value: value.to_owned(),
        domain: domain.to_owned(),
        host_only,
        path: optional_string("path").unwrap_or_else(|| "/".into()),
        expires: optional_string("expires"),
        max_age: input.get("maxAge").and_then(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .or_else(|| value.as_i64().map(|age| age.to_string()))
        }),
        secure: input
            .get("secure")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        http_only: input
            .get("httpOnly")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        same_site: optional_string("sameSite"),
    })
}

fn script_cookie_json(cookie: crate::HttpCookie) -> serde_json::Value {
    serde_json::json!({
        "name": cookie.name,
        "value": cookie.value,
        "domain": cookie.domain,
        "hostOnly": cookie.host_only,
        "path": cookie.path,
        "expires": cookie.expires,
        "maxAge": cookie.max_age,
        "secure": cookie.secure,
        "httpOnly": cookie.http_only,
        "sameSite": cookie.same_site,
    })
}

#[derive(Default)]
struct BoundedBody(Vec<u8>);

impl Write for BoundedBody {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.0.len().saturating_add(bytes.len()) > MAX_SEND_REQUEST_BODY_BYTES {
            return Err(io::Error::other(
                "pm.sendRequest response exceeds the 8 MiB limit",
            ));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn engine_error(error: impl std::fmt::Display) -> ScriptError {
    ScriptError::JavaScript(error.to_string())
}

const SEND_REQUEST_BOOTSTRAP: &str = r#"
const __pfPendingRequests = new Set();
const __pfPendingCookieOperations = new Set();
const __pfPendingTests = new Set();
const __pfMakeSendResponse = (data) => {
  const headers = {
    all: () => data.headers.map((header) => ({ key: header.key, value: header.value })),
    get: (name) => {
      const found = data.headers.filter((header) => header.key.toLowerCase() === String(name).toLowerCase());
      return found.length ? found[found.length - 1].value : undefined;
    },
    has: (name, value) => data.headers.some((header) =>
      header.key.toLowerCase() === String(name).toLowerCase()
      && (value === undefined || header.value === String(value))),
  };
  const response = {
    code: data.code,
    status: data.status,
    responseTime: data.responseTime,
    responseSize: data.responseSize,
    headers,
    text: () => data.body,
    json: () => JSON.parse(data.body),
  };
  return response;
};
pm.sendRequest = (request, callback) => {
  const input = typeof request === "string" ? { url: request } : { ...request };
  if (input.url) input.url = pm.variables.replaceIn(input.url);
  if (typeof input.body === "string") input.body = pm.variables.replaceIn(input.body);
  const responsePromise = __pfSendRequestNative(JSON.stringify(input)).then((result) => {
    const parsed = JSON.parse(result);
    if (!parsed.ok) throw new Error(parsed.error);
    return __pfMakeSendResponse(parsed.response);
  });
  let pending = responsePromise;
  if (typeof callback === "function") {
    pending = responsePromise.then(
      async (response) => { await callback(null, response); return response; },
      async (error) => { await callback(error, null); throw error; },
    );
  }
  __pfPendingRequests.add(pending);
  pending.finally(() => __pfPendingRequests.delete(pending)).catch(() => {});
  return pending;
};
const __pfCookieJarCall = (operation, url, fields, callback) => {
  const input = { operation, url: pm.variables.replaceIn(String(url)), ...fields };
  const response = __pfCookieJarNative(JSON.stringify(input)).then((raw) => {
    const result = JSON.parse(raw);
    if (!result.ok) throw new Error(result.error);
    return result.value;
  });
  let pending = response;
  if (typeof callback === "function") {
    pending = response.then(
      async (value) => { await callback(null, value); return value; },
      async (error) => { await callback(error); throw error; },
    );
  }
  __pfPendingCookieOperations.add(pending);
  pending.finally(() => __pfPendingCookieOperations.delete(pending)).catch(() => {});
  return pending;
};
pm.cookies.jar = () => ({
  get: (url, name, callback) => __pfCookieJarCall("get", url, { name: String(name) }, callback),
  getAll: (url, options, callback) => {
    if (typeof options === "function") { callback = options; options = undefined; }
    return __pfCookieJarCall("getAll", url, { options: options || {} }, callback);
  },
  set: (url, nameOrCookie, valueOrCallback, callback) => {
    if (nameOrCookie !== null && typeof nameOrCookie === "object") {
      callback = valueOrCallback;
      return __pfCookieJarCall("set", url, { cookie: nameOrCookie }, callback);
    }
    return __pfCookieJarCall(
      "set", url,
      { cookie: { name: String(nameOrCookie), value: String(valueOrCallback ?? "") } },
      callback,
    );
  },
  unset: (url, name, callback) => __pfCookieJarCall("unset", url, { name: String(name) }, callback),
  clear: (url, callback) => __pfCookieJarCall("clear", url, {}, callback),
});
const __pfOriginalTest = pm.test;
pm.test = (name, callback) => {
  let value;
  try { value = callback(); }
  catch (error) { __pfRecordTest(String(name), false, String(error)); return; }
  if (!value || typeof value.then !== "function") {
    __pfRecordTest(String(name), true, "");
    return;
  }
  const pending = Promise.resolve(value).then(
    () => __pfRecordTest(String(name), true, ""),
    (error) => __pfRecordTest(String(name), false, String(error)),
  );
  __pfPendingTests.add(pending);
  pending.finally(() => __pfPendingTests.delete(pending));
  return pending;
};
globalThis.__pfWaitForSendRequests = async () => {
  while (__pfPendingRequests.size) await Promise.allSettled([...__pfPendingRequests]);
};
globalThis.__pfWaitForCookieOperations = async () => {
  while (__pfPendingCookieOperations.size) await Promise.allSettled([...__pfPendingCookieOperations]);
};
globalThis.__pfWaitForTests = async () => {
  while (__pfPendingTests.size) await Promise.all([...__pfPendingTests]);
};
"#;
