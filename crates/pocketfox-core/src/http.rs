use crate::{
    application::HttpResponseStreamSummary,
    cookies::CookieJar,
    error::{ApplicationError, RequestValidationError},
    model::{
        HttpHeader, HttpRequest, HttpResponse, HttpResponseTiming, MultipartRequest,
        MultipartRequestPartValue, NameValue,
    },
    response_body::{DEFAULT_RESPONSE_BODY_MEMORY_LIMIT_BYTES, ResponseBodyWriter},
};
use reqwest::{
    Method, StatusCode, Url,
    header::{HeaderMap, HeaderName, HeaderValue, LOCATION},
    multipart::{Form, Part},
};
use std::{
    collections::HashSet,
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

pub(crate) const LARGE_MEDIA_RESPONSE_WARNING_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct HttpExecutor {
    client: reqwest::Client,
    insecure_client: reqwest::Client,
    response_body_memory_limit_bytes: Arc<AtomicU64>,
}

impl HttpExecutor {
    pub(crate) fn new() -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| error.to_string())?;
        let insecure_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .danger_accept_invalid_certs(true)
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            client,
            insecure_client,
            response_body_memory_limit_bytes: Arc::new(AtomicU64::new(
                DEFAULT_RESPONSE_BODY_MEMORY_LIMIT_BYTES,
            )),
        })
    }

    pub(crate) fn set_response_body_memory_limit_bytes(&self, limit: u64) {
        self.response_body_memory_limit_bytes
            .store(limit, Ordering::Relaxed);
    }

    pub(crate) async fn execute(
        &self,
        request: HttpRequest,
    ) -> Result<HttpResponse, ApplicationError> {
        self.execute_with_body_progress(request, |_, _| {}).await
    }

    pub(crate) async fn execute_with_body_progress<F>(
        &self,
        request: HttpRequest,
        on_large_media_body: F,
    ) -> Result<HttpResponse, ApplicationError>
    where
        F: FnMut(u64, bool),
    {
        self.execute_with_body_progress_and_cookie_jar(request, on_large_media_body, None)
            .await
    }

    pub(crate) async fn execute_with_cookie_jar(
        &self,
        request: HttpRequest,
        cookie_jar: &mut CookieJar,
    ) -> Result<HttpResponse, ApplicationError> {
        self.execute_with_body_progress_and_cookie_jar(request, |_, _| {}, Some(cookie_jar))
            .await
    }

    pub(crate) async fn execute_with_body_progress_and_cookie_jar<F>(
        &self,
        request: HttpRequest,
        mut on_large_media_body: F,
        cookie_jar: Option<&mut CookieJar>,
    ) -> Result<HttpResponse, ApplicationError>
    where
        F: FnMut(u64, bool),
    {
        let started = Instant::now();
        let (response, redirect_chain, request_headers) = self
            .send_following_redirects(&request, started, cookie_jar)
            .await?;
        let final_url = response.url().as_str().to_owned();
        let status = response.status().as_u16();
        let reason = response.status().canonical_reason().map(str::to_owned);
        let version = response_version(&response);
        let headers = response_headers(&response);
        let response_headers = started.elapsed();
        let tracks_media_size = is_media_content_type(
            response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default(),
        );
        let declared_body_size = response.content_length();
        let mut large_media_warning_emitted = tracks_media_size
            && declared_body_size.is_some_and(|size| size >= LARGE_MEDIA_RESPONSE_WARNING_BYTES);
        if let Some(declared_body_size) = declared_body_size
            && large_media_warning_emitted
        {
            on_large_media_body(declared_body_size, true);
        }
        let body_started = Instant::now();
        let mut body = ResponseBodyWriter::new(
            self.response_body_memory_limit_bytes
                .load(Ordering::Relaxed),
        );
        let mut response_body_bytes = 0_u64;
        let mut response = response;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| ApplicationError::Transport(error.to_string()))?
        {
            response_body_bytes = response_body_bytes.saturating_add(chunk.len() as u64);
            body.write_all(&chunk)
                .map_err(|error| ApplicationError::Transport(error.to_string()))?;
            if tracks_media_size
                && !large_media_warning_emitted
                && response_body_bytes >= LARGE_MEDIA_RESPONSE_WARNING_BYTES
            {
                on_large_media_body(response_body_bytes, false);
                large_media_warning_emitted = true;
            }
        }

        Ok(HttpResponse {
            status,
            reason,
            version,
            headers,
            request_headers,
            body: body
                .finish()
                .map_err(|error| ApplicationError::Transport(error.to_string()))?,
            elapsed: started.elapsed(),
            timing: HttpResponseTiming {
                response_headers,
                body_download: body_started.elapsed(),
            },
            final_url,
            redirect_chain,
            warnings: tls_warnings(request.verify_tls_certificates),
        })
    }

    pub(crate) async fn execute_to_writer<W: std::io::Write>(
        &self,
        request: HttpRequest,
        writer: &mut W,
    ) -> Result<HttpResponseStreamSummary, ApplicationError> {
        self.execute_to_writer_with_optional_cookie_jar(request, writer, None)
            .await
    }

    pub(crate) async fn execute_to_writer_with_cookie_jar<W: std::io::Write>(
        &self,
        request: HttpRequest,
        writer: &mut W,
        cookie_jar: &mut CookieJar,
    ) -> Result<HttpResponseStreamSummary, ApplicationError> {
        self.execute_to_writer_with_optional_cookie_jar(request, writer, Some(cookie_jar))
            .await
    }

    async fn execute_to_writer_with_optional_cookie_jar<W: std::io::Write>(
        &self,
        request: HttpRequest,
        writer: &mut W,
        cookie_jar: Option<&mut CookieJar>,
    ) -> Result<HttpResponseStreamSummary, ApplicationError> {
        let started = Instant::now();
        let (mut response, redirect_chain, request_headers) = self
            .send_following_redirects(&request, started, cookie_jar)
            .await?;
        let final_url = response.url().as_str().to_owned();
        let status = response.status().as_u16();
        let reason = response.status().canonical_reason().map(str::to_owned);
        let version = response_version(&response);
        let headers = response_headers(&response);
        let response_headers = started.elapsed();
        let mut body_bytes_written = 0_u64;
        let mut body_download = std::time::Duration::ZERO;
        loop {
            let chunk_started = Instant::now();
            let chunk = response
                .chunk()
                .await
                .map_err(|error| ApplicationError::Transport(error.to_string()))?;
            body_download += chunk_started.elapsed();
            let Some(chunk) = chunk else {
                break;
            };
            writer
                .write_all(&chunk)
                .map_err(|error| ApplicationError::Transport(error.to_string()))?;
            body_bytes_written = body_bytes_written.saturating_add(chunk.len() as u64);
        }

        Ok(HttpResponseStreamSummary {
            status,
            reason,
            version,
            headers,
            request_headers,
            body_bytes_written,
            elapsed: started.elapsed(),
            timing: HttpResponseTiming {
                response_headers,
                body_download,
            },
            final_url,
            redirect_chain,
            warnings: tls_warnings(request.verify_tls_certificates),
        })
    }

    async fn send_following_redirects(
        &self,
        request: &HttpRequest,
        started: Instant,
        mut cookie_jar: Option<&mut CookieJar>,
    ) -> Result<(reqwest::Response, Vec<String>, Vec<HttpHeader>), ApplicationError> {
        let mut method =
            Method::from_bytes(request.method.as_str().as_bytes()).map_err(|error| {
                ApplicationError::InvalidRequest(RequestValidationError {
                    field: "method",
                    message: error.to_string(),
                })
            })?;
        let mut url = Url::parse(&request.url).map_err(|error| {
            ApplicationError::InvalidRequest(RequestValidationError {
                field: "url",
                message: error.to_string(),
            })
        })?;
        if request.query.iter().any(|pair| pair.enabled) {
            let mut pairs = url.query_pairs_mut();
            for pair in request.query.iter().filter(|pair| pair.enabled) {
                pairs.append_pair(&pair.name, &pair.value);
            }
        }
        let mut headers = HeaderMap::new();
        for header in request.headers.iter().filter(|header| header.enabled) {
            let name = HeaderName::from_bytes(header.name.as_bytes()).map_err(|error| {
                ApplicationError::InvalidRequest(RequestValidationError {
                    field: "headers",
                    message: error.to_string(),
                })
            })?;
            let value = HeaderValue::from_bytes(&header.value).map_err(|error| {
                ApplicationError::InvalidRequest(RequestValidationError {
                    field: "headers",
                    message: error.to_string(),
                })
            })?;
            headers.append(name, value);
        }
        let mut body = request.body.as_ref().map(|body| body.0.clone());
        let mut send_multipart = request.multipart.is_some();
        let mut send_file_body = request.file_body.is_some();
        let mut redirects = 0;
        let mut visited = HashSet::from([url.as_str().to_owned()]);
        let mut redirect_chain = vec![url.as_str().to_owned()];
        let mut first_request_headers = None;

        loop {
            let elapsed = started.elapsed();
            if elapsed >= request.timeout {
                return Err(ApplicationError::Transport("request timed out".into()));
            }
            let remaining_timeout = request.timeout - elapsed;
            let mut request_headers = headers.clone();
            if let Some(cookie_jar) = cookie_jar.as_deref_mut()
                && !request_headers.contains_key(reqwest::header::COOKIE)
            {
                let cookies = cookie_jar
                    .cookies_for_url(url.as_str())
                    .map_err(ApplicationError::Transport)?;
                if !cookies.is_empty() {
                    let value = cookies
                        .iter()
                        .map(|cookie| format!("{}={}", cookie.name, cookie.value))
                        .collect::<Vec<_>>()
                        .join("; ");
                    request_headers.insert(
                        reqwest::header::COOKIE,
                        HeaderValue::from_str(&value).map_err(|error| {
                            ApplicationError::Transport(format!(
                                "cookie jar produced an invalid Cookie header: {error}"
                            ))
                        })?,
                    );
                }
            }
            let explicit_content_types = if send_multipart {
                let values = request_headers
                    .get_all(reqwest::header::CONTENT_TYPE)
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>();
                request_headers.remove(reqwest::header::CONTENT_TYPE);
                values
            } else {
                Vec::new()
            };
            let mut builder = self
                .client
                .request(method.clone(), url.clone())
                .timeout(remaining_timeout)
                .headers(request_headers);
            if send_multipart {
                let multipart = request.multipart.as_ref().ok_or_else(|| {
                    ApplicationError::Transport("multipart request body is missing".into())
                })?;
                let form = build_multipart_form(multipart).await?;
                let boundary = form.boundary().to_owned();
                builder = builder.multipart(form);
                let content_type = explicit_content_types.first().and_then(|value| {
                    value.to_str().ok().map(|value| {
                        let mut parts = value.split(';');
                        if parts.next().is_some_and(|media_type| {
                            media_type
                                .trim()
                                .eq_ignore_ascii_case("multipart/form-data")
                        }) {
                            let parameters = parts
                                .map(str::trim)
                                .filter(|parameter| {
                                    !parameter.split_once('=').is_some_and(|(name, _)| {
                                        name.trim().eq_ignore_ascii_case("boundary")
                                    })
                                })
                                .collect::<Vec<_>>();
                            if parameters.is_empty() {
                                format!("multipart/form-data; boundary={boundary}")
                            } else {
                                format!(
                                    "multipart/form-data; {}; boundary={boundary}",
                                    parameters.join("; ")
                                )
                            }
                        } else {
                            value.to_owned()
                        }
                    })
                });
                if let Some(content_type) = content_type {
                    let value = HeaderValue::from_str(&content_type)
                        .map_err(|error| ApplicationError::Transport(error.to_string()))?;
                    let mut override_headers = HeaderMap::new();
                    override_headers.insert(reqwest::header::CONTENT_TYPE, value);
                    builder = builder.headers(override_headers);
                }
            } else if send_file_body {
                let file_body = request.file_body.as_ref().ok_or_else(|| {
                    ApplicationError::Transport("request file body is missing".into())
                })?;
                let file = tokio::fs::File::open(&file_body.path)
                    .await
                    .map_err(|error| {
                        ApplicationError::Transport(format!(
                            "{}: {error}",
                            file_body.path.display()
                        ))
                    })?;
                let size = file
                    .metadata()
                    .await
                    .map_err(|error| {
                        ApplicationError::Transport(format!(
                            "{}: {error}",
                            file_body.path.display()
                        ))
                    })?
                    .len();
                if !headers.contains_key(reqwest::header::CONTENT_TYPE) {
                    builder = builder.header(
                        reqwest::header::CONTENT_TYPE,
                        file_body.content_type.as_str(),
                    );
                }
                builder = builder.header(reqwest::header::CONTENT_LENGTH, size).body(
                    reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(file)),
                );
            } else if let Some(body) = &body {
                builder = builder.body(body.clone());
            }
            let built_request = builder
                .build()
                .map_err(|error| ApplicationError::Transport(error.to_string()))?;
            if first_request_headers.is_none() {
                first_request_headers = Some(request_header_diagnostics(
                    built_request.headers(),
                    &request.sensitive_headers,
                ));
            }
            let client = if request.verify_tls_certificates {
                &self.client
            } else {
                &self.insecure_client
            };
            let response = client
                .execute(built_request)
                .await
                .map_err(|error| ApplicationError::Transport(error.to_string()))?;
            if let Some(cookie_jar) = cookie_jar.as_deref_mut() {
                let response_headers = header_map_to_headers(response.headers());
                let _ =
                    cookie_jar.store_response_headers(&response_headers, response.url().as_str());
            }
            if !request.follow_redirects || !is_followable_redirect(response.status()) {
                return Ok((
                    response,
                    redirect_chain,
                    first_request_headers.unwrap_or_default(),
                ));
            }
            let Some(location) = response.headers().get(LOCATION) else {
                return Ok((
                    response,
                    redirect_chain,
                    first_request_headers.unwrap_or_default(),
                ));
            };
            let location = location.to_str().map_err(|error| {
                ApplicationError::Transport(format!("invalid redirect location: {error}"))
            })?;
            let next_url = response.url().join(location).map_err(|error| {
                ApplicationError::Transport(format!("invalid redirect location: {error}"))
            })?;
            if next_url.scheme() != "http" && next_url.scheme() != "https" {
                return Err(ApplicationError::Transport(format!(
                    "redirect uses unsupported URL scheme `{}`",
                    next_url.scheme()
                )));
            }
            if redirects >= request.max_redirects {
                return Err(ApplicationError::Transport(format!(
                    "redirect limit of {} was reached",
                    request.max_redirects
                )));
            }
            if !visited.insert(next_url.as_str().to_owned()) {
                return Err(ApplicationError::Transport("redirect loop detected".into()));
            }
            if request.strip_sensitive_headers_on_cross_origin
                && !same_origin(response.url(), &next_url)
            {
                for name in &request.sensitive_headers {
                    if let Ok(name) = HeaderName::from_bytes(name.trim().as_bytes()) {
                        headers.remove(name);
                    }
                }
            }
            if redirect_changes_to_get(response.status(), &method) {
                method = Method::GET;
                body = None;
                send_multipart = false;
                send_file_body = false;
                headers.remove("content-length");
                headers.remove("content-type");
                headers.remove("transfer-encoding");
            }
            url = next_url;
            redirects += 1;
            redirect_chain.push(url.as_str().to_owned());
        }
    }
}

fn is_media_content_type(content_type: &str) -> bool {
    let media_type = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    media_type.starts_with("image/")
        || media_type.starts_with("audio/")
        || media_type.starts_with("video/")
        || media_type == "application/pdf"
}

#[cfg(test)]
mod media_type_tests {
    use super::is_media_content_type;

    #[test]
    fn identifies_supported_media_types_without_parameters() {
        for content_type in [
            "image/png",
            "audio/mpeg",
            "video/mp4",
            "application/pdf; charset=binary",
        ] {
            assert!(is_media_content_type(content_type), "{content_type}");
        }
        for content_type in ["application/json", "text/plain", "application/pdfx"] {
            assert!(!is_media_content_type(content_type), "{content_type}");
        }
    }
}

fn tls_warnings(verify_tls_certificates: bool) -> Vec<String> {
    if verify_tls_certificates {
        Vec::new()
    } else {
        vec!["TLS certificate verification is disabled for this request".into()]
    }
}

async fn build_multipart_form(multipart: &MultipartRequest) -> Result<Form, ApplicationError> {
    let mut form = Form::new();
    for part in &multipart.parts {
        match &part.value {
            MultipartRequestPartValue::Text(value) => {
                let text_part = Part::text(value.clone()).headers(part_headers(&part.headers)?);
                form = form.part(part.name.clone(), text_part);
            }
            MultipartRequestPartValue::File {
                path,
                file_name,
                content_type,
            } => {
                let mut file_part = Part::file(path)
                    .await
                    .map_err(|error| {
                        ApplicationError::Transport(format!("{}: {error}", path.display()))
                    })?
                    .file_name(file_name.clone());
                if let Some(content_type) = content_type {
                    file_part = file_part.mime_str(content_type).map_err(|error| {
                        ApplicationError::InvalidRequest(RequestValidationError {
                            field: "multipart content type",
                            message: error.to_string(),
                        })
                    })?;
                }
                file_part = file_part.headers(part_headers(&part.headers)?);
                form = form.part(part.name.clone(), file_part);
            }
        }
    }
    Ok(form)
}

fn part_headers(headers: &[NameValue]) -> Result<HeaderMap, ApplicationError> {
    let mut result = HeaderMap::new();
    for header in headers.iter().filter(|header| header.enabled) {
        let name = HeaderName::from_bytes(header.name.as_bytes()).map_err(|error| {
            ApplicationError::InvalidRequest(RequestValidationError {
                field: "multipart headers",
                message: error.to_string(),
            })
        })?;
        let value = HeaderValue::from_bytes(header.value.as_bytes()).map_err(|error| {
            ApplicationError::InvalidRequest(RequestValidationError {
                field: "multipart headers",
                message: error.to_string(),
            })
        })?;
        result.append(name, value);
    }
    Ok(result)
}

fn is_followable_redirect(status: StatusCode) -> bool {
    matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308)
}

fn redirect_changes_to_get(status: StatusCode, method: &Method) -> bool {
    (matches!(status.as_u16(), 301 | 302) && method == Method::POST)
        || (status == StatusCode::SEE_OTHER && method != Method::HEAD)
}

fn same_origin(left: &Url, right: &Url) -> bool {
    left.scheme() == right.scheme()
        && left.host_str() == right.host_str()
        && left.port_or_known_default() == right.port_or_known_default()
}

fn response_version(response: &reqwest::Response) -> String {
    match response.version() {
        reqwest::Version::HTTP_09 => "HTTP/0.9",
        reqwest::Version::HTTP_10 => "HTTP/1.0",
        reqwest::Version::HTTP_11 => "HTTP/1.1",
        reqwest::Version::HTTP_2 => "HTTP/2",
        reqwest::Version::HTTP_3 => "HTTP/3",
        _ => "unknown",
    }
    .to_owned()
}

fn response_headers(response: &reqwest::Response) -> Vec<HttpHeader> {
    header_map_to_headers(response.headers())
}

fn header_map_to_headers(headers: &HeaderMap) -> Vec<HttpHeader> {
    headers
        .iter()
        .map(|(name, value)| HttpHeader {
            name: name.to_string(),
            value: value.as_bytes().to_vec(),
            enabled: true,
        })
        .collect()
}

fn request_header_diagnostics(headers: &HeaderMap, sensitive_names: &[String]) -> Vec<HttpHeader> {
    header_map_to_headers(headers)
        .into_iter()
        .map(|mut header| {
            if header.name.eq_ignore_ascii_case("cookie") {
                header.value = redact_cookie_header(&header.value);
            } else if header.name.eq_ignore_ascii_case("cookie2")
                || sensitive_names
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&header.name))
            {
                header.value = b"<redacted>".to_vec();
            }
            header
        })
        .collect()
}

fn redact_cookie_header(value: &[u8]) -> Vec<u8> {
    let Ok(value) = std::str::from_utf8(value) else {
        return b"<redacted>".to_vec();
    };
    let mut redacted = Vec::new();
    for pair in value
        .split(';')
        .map(str::trim)
        .filter(|pair| !pair.is_empty())
    {
        let Some((name, _)) = pair.split_once('=') else {
            return b"<redacted>".to_vec();
        };
        let name = name.trim();
        if name.is_empty()
            || !name.bytes().all(|byte| {
                byte.is_ascii_alphanumeric()
                    || matches!(
                        byte,
                        b'!' | b'#'
                            ..=b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
                    )
            })
        {
            return b"<redacted>".to_vec();
        }
        redacted.push(format!("{name}=<redacted>"));
    }
    if redacted.is_empty() {
        b"<redacted>".to_vec()
    } else {
        redacted.join("; ").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Application, CookieJar, HttpMethod, RequestBody, ScriptLimits, VariableScopes};
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        thread,
    };

    #[test]
    fn disabled_tls_verification_is_reported_as_a_response_warning() {
        assert!(tls_warnings(true).is_empty());
        assert_eq!(
            tls_warnings(false),
            ["TLS certificate verification is disabled for this request"]
        );
    }

    fn read_request(stream: &mut TcpStream) -> Vec<u8> {
        let mut request = Vec::new();
        let mut chunk = [0; 1024];
        loop {
            let read = stream.read(&mut chunk).expect("read request");
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
            let Some(headers_end) = request.windows(4).position(|window| window == b"\r\n\r\n")
            else {
                continue;
            };
            let headers = String::from_utf8_lossy(&request[..headers_end]).to_ascii_lowercase();
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            if request.len() >= headers_end + 4 + content_length {
                break;
            }
        }
        request
    }

    fn write_response(stream: &mut TcpStream, response: &[u8]) {
        stream.write_all(response).expect("write response");
    }

    fn local_test_executor() -> HttpExecutor {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("create direct local client");
        HttpExecutor {
            insecure_client: client.clone(),
            client,
            response_body_memory_limit_bytes: std::sync::Arc::new(
                std::sync::atomic::AtomicU64::new(super::DEFAULT_RESPONSE_BODY_MEMORY_LIMIT_BYTES),
            ),
        }
    }

    #[test]
    fn redirect_statuses_apply_method_rules() {
        assert!(redirect_changes_to_get(
            StatusCode::MOVED_PERMANENTLY,
            &Method::POST
        ));
        assert!(redirect_changes_to_get(StatusCode::FOUND, &Method::POST));
        assert!(redirect_changes_to_get(
            StatusCode::SEE_OTHER,
            &Method::POST
        ));
        assert!(redirect_changes_to_get(StatusCode::SEE_OTHER, &Method::GET));
        assert!(!redirect_changes_to_get(
            StatusCode::SEE_OTHER,
            &Method::HEAD
        ));
        assert!(!redirect_changes_to_get(
            StatusCode::MOVED_PERMANENTLY,
            &Method::PUT
        ));
        assert!(!redirect_changes_to_get(
            StatusCode::TEMPORARY_REDIRECT,
            &Method::POST
        ));
        assert!(!redirect_changes_to_get(
            StatusCode::PERMANENT_REDIRECT,
            &Method::POST
        ));
    }

    #[test]
    fn request_header_diagnostics_redact_sensitive_values_case_insensitively() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", HeaderValue::from_static("Bearer secret"));
        headers.insert(
            "cookie",
            HeaderValue::from_static("sid=private; theme=dark"),
        );
        headers.insert("content-type", HeaderValue::from_static("text/plain"));

        let diagnostics = request_header_diagnostics(
            &headers,
            &["Authorization".to_owned(), "X-Private".to_owned()],
        );

        assert_eq!(
            diagnostics
                .iter()
                .find(|header| header.name == "authorization")
                .unwrap()
                .value,
            b"<redacted>"
        );
        let cookie = diagnostics
            .iter()
            .find(|header| header.name == "cookie")
            .unwrap();
        assert_eq!(cookie.value, b"sid=<redacted>; theme=<redacted>");
        assert!(!String::from_utf8_lossy(&cookie.value).contains("private"));
        assert_eq!(
            diagnostics
                .iter()
                .find(|header| header.name == "content-type")
                .unwrap()
                .value,
            b"text/plain"
        );
    }

    #[tokio::test]
    async fn follows_relative_redirect_and_reports_chain_and_final_url() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind server");
        let address = listener.local_addr().expect("server address");
        let server = thread::spawn(move || {
            let (mut first, _) = listener.accept().expect("accept first request");
            let first_request = read_request(&mut first);
            write_response(
                &mut first,
                b"HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            let (mut second, _) = listener.accept().expect("accept redirected request");
            let second_request = read_request(&mut second);
            write_response(
                &mut second,
                b"HTTP/1.1 201 Created\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            );
            (first_request, second_request)
        });

        let mut request = HttpRequest::new(HttpMethod::Post, format!("http://{address}/start"));
        request.body = Some(RequestBody(b"payload".to_vec()));
        let response = HttpExecutor::new()
            .expect("create executor")
            .execute(request)
            .await
            .expect("follow redirect");
        let (first_request, second_request) = server.join().expect("join server");

        assert!(String::from_utf8_lossy(&first_request).starts_with("POST /start HTTP/1.1"));
        assert!(String::from_utf8_lossy(&second_request).starts_with("GET /final HTTP/1.1"));
        assert!(!second_request.ends_with(b"payload"));
        assert_eq!(response.status, 201);
        assert_eq!(response.final_url, format!("http://{address}/final"));
        assert_eq!(
            response.redirect_chain,
            [
                format!("http://{address}/start"),
                format!("http://{address}/final")
            ]
        );
    }

    #[tokio::test]
    async fn cookie_jar_applies_redirect_response_cookies_before_the_next_hop() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind server");
        let address = listener.local_addr().expect("server address");
        let server = thread::spawn(move || {
            let (mut first, _) = listener.accept().expect("accept first request");
            let first_request = read_request(&mut first);
            write_response(
                &mut first,
                b"HTTP/1.1 302 Found\r\nLocation: /final\r\nSet-Cookie: sid=redirect; Path=/; HttpOnly\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            let (mut second, _) = listener.accept().expect("accept redirected request");
            let second_request = read_request(&mut second);
            write_response(
                &mut second,
                b"HTTP/1.1 200 OK\r\nSet-Cookie: theme=dark; Path=/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            (first_request, second_request)
        });

        let mut jar = CookieJar::default();
        let mut request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/start"));
        request.timeout = std::time::Duration::from_secs(120);
        let response = local_test_executor()
            .execute_with_cookie_jar(request, &mut jar)
            .await
            .expect("follow redirect with cookie jar");
        let (first_request, second_request) = server.join().expect("join server");

        let first_request = String::from_utf8_lossy(&first_request).to_ascii_lowercase();
        let second_request = String::from_utf8_lossy(&second_request).to_ascii_lowercase();
        assert!(!first_request.contains("cookie:"));
        assert!(second_request.contains("cookie: sid=redirect"));
        let cookies = jar
            .cookies_for_url(&format!("http://{address}/final"))
            .unwrap();
        assert_eq!(
            cookies
                .iter()
                .map(|cookie| cookie.name.as_str())
                .collect::<Vec<_>>(),
            ["sid", "theme"]
        );
        assert_eq!(response.status, 200);
    }

    #[tokio::test]
    async fn saved_request_sessions_share_cookies_across_application_clones() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind server");
        let address = listener.local_addr().expect("server address");
        let server = thread::spawn(move || {
            let (mut login, _) = listener.accept().expect("accept login request");
            let _ = read_request(&mut login);
            write_response(
                &mut login,
                b"HTTP/1.1 200 OK\r\nSet-Cookie: sid=active; Path=/\r\nSet-Cookie: theme=dark; Path=/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            let (mut profile, _) = listener.accept().expect("accept profile request");
            let profile_request = read_request(&mut profile);
            write_response(
                &mut profile,
                b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            profile_request
        });

        let application = Application::new().expect("create application");
        let login = HttpRequest::new(HttpMethod::Get, format!("http://{address}/login"));
        let login_result = application
            .execute_http_with_variable_scopes_and_events_in_session(
                login,
                "",
                "",
                VariableScopes::default(),
                ScriptLimits::default(),
                None,
            )
            .await;
        assert!(login_result.response.is_ok());

        let profile_client = application.clone();
        let profile = HttpRequest::new(HttpMethod::Get, format!("http://{address}/profile"));
        let profile_result = profile_client
            .execute_http_with_variable_scopes_and_events_in_session(
                profile,
                "",
                "",
                VariableScopes::default(),
                ScriptLimits::default(),
                None,
            )
            .await;
        let profile_response = profile_result.response.unwrap();

        let profile_request =
            String::from_utf8_lossy(&server.join().expect("join server")).to_ascii_lowercase();
        assert!(profile_request.contains("cookie: sid=active"));
        let diagnostic_cookie = profile_response
            .request_headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case("cookie"))
            .expect("cookie diagnostic");
        assert_eq!(diagnostic_cookie.value, b"sid=<redacted>; theme=<redacted>");
        assert_eq!(application.session_cookies().await.len(), 2);
        assert!(
            !application
                .remove_session_cookie("missing", "example.test", "/")
                .await
        );
        assert!(
            application
                .remove_session_cookie("sid", "127.0.0.1", "/")
                .await
        );
        assert_eq!(application.session_cookies().await[0].name, "theme");
        assert!(
            !application
                .remove_session_cookie("sid", "127.0.0.1", "/")
                .await
        );
        assert_eq!(
            application.clear_session_cookie_domain("127.0.0.1").await,
            1
        );
        assert!(application.session_cookies().await.is_empty());
        application.clear_session_cookies().await;
        assert!(application.session_cookies().await.is_empty());
    }

    #[tokio::test]
    async fn manual_cookie_update_replaces_atomically_and_rejects_invalid_input() {
        let application = Application::new().expect("create application");
        let cookie = crate::HttpCookie {
            name: "session".into(),
            value: "first".into(),
            domain: "example.test".into(),
            host_only: true,
            path: "/".into(),
            expires: None,
            max_age: None,
            secure: true,
            http_only: true,
            same_site: Some("Strict".into()),
        };
        application
            .set_session_cookie(cookie.clone())
            .await
            .unwrap();

        let mut invalid = cookie.clone();
        invalid.path = "relative".into();
        assert!(
            application
                .replace_session_cookie("session", "example.test", "/", invalid)
                .await
                .is_err()
        );
        let stored = application.session_cookies().await;
        assert_eq!(stored.as_slice(), std::slice::from_ref(&cookie));

        let mut replacement = cookie.clone();
        replacement.name = "renamed".into();
        replacement.value = "second".into();
        application
            .replace_session_cookie("session", "example.test", "/", replacement.clone())
            .await
            .unwrap();
        assert_eq!(application.session_cookies().await, [replacement]);
    }

    #[tokio::test]
    async fn sends_repeated_request_headers_as_separate_fields() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind server");
        let address = listener.local_addr().expect("server address");
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept request");
            let request = read_request(&mut stream);
            write_response(
                &mut stream,
                b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            request
        });

        let mut request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/"));
        request
            .headers
            .push(HttpHeader::new("X-Tag", b"first".to_vec()));
        request
            .headers
            .push(HttpHeader::new("x-tag", b"second".to_vec()));
        let mut disabled = HttpHeader::new("X-Disabled", b"not-sent".to_vec());
        disabled.enabled = false;
        request.headers.push(disabled);
        HttpExecutor::new()
            .expect("create executor")
            .execute(request)
            .await
            .expect("send request");

        let request =
            String::from_utf8_lossy(&server.join().expect("join server")).to_ascii_lowercase();
        assert!(request.contains("x-tag: first\r\n"));
        assert!(request.contains("x-tag: second\r\n"));
        assert!(!request.contains("x-disabled:"));
    }

    #[tokio::test]
    async fn disabled_redirect_returns_the_original_response() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind server");
        let address = listener.local_addr().expect("server address");
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept request");
            let _ = read_request(&mut stream);
            write_response(
                &mut stream,
                b"HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        });
        let mut request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/start"));
        request.follow_redirects = false;

        let response = HttpExecutor::new()
            .expect("create executor")
            .execute(request)
            .await
            .expect("return original response");
        server.join().expect("join server");

        assert_eq!(response.status, 302);
        assert_eq!(response.final_url, format!("http://{address}/start"));
        assert_eq!(response.redirect_chain, [format!("http://{address}/start")]);
    }

    #[tokio::test]
    async fn redirect_limit_returns_a_transport_error() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind server");
        let address = listener.local_addr().expect("server address");
        let server = thread::spawn(move || {
            for path in ["/start", "/next"] {
                let (mut stream, _) = listener.accept().expect("accept request");
                let _ = read_request(&mut stream);
                let location = if path == "/start" { "/next" } else { "/last" };
                let response = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                write_response(&mut stream, response.as_bytes());
            }
        });
        let mut request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/start"));
        request.max_redirects = 1;

        let result = HttpExecutor::new()
            .expect("create executor")
            .execute(request)
            .await;
        server.join().expect("join server");

        assert!(matches!(
            result,
            Err(ApplicationError::Transport(message)) if message.contains("redirect limit")
        ));
    }

    #[tokio::test]
    async fn strips_sensitive_headers_when_origin_changes() {
        let target_listener = TcpListener::bind("127.0.0.1:0").expect("bind target server");
        let target_address = target_listener.local_addr().expect("target address");
        let target = thread::spawn(move || {
            let (mut stream, _) = target_listener.accept().expect("accept redirected request");
            let request = read_request(&mut stream);
            write_response(
                &mut stream,
                b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            request
        });
        let source_listener = TcpListener::bind("127.0.0.1:0").expect("bind source server");
        let source_address = source_listener.local_addr().expect("source address");
        let source = thread::spawn(move || {
            let (mut stream, _) = source_listener.accept().expect("accept first request");
            let _ = read_request(&mut stream);
            let response = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://{target_address}/final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            write_response(&mut stream, response.as_bytes());
        });
        let mut request =
            HttpRequest::new(HttpMethod::Get, format!("http://{source_address}/start"));
        request.headers = vec![
            HttpHeader::new("Authorization", b"Bearer secret".to_vec()),
            HttpHeader::new("Cookie", b"session=secret".to_vec()),
            HttpHeader::new("X-Api-Key", b"custom-secret".to_vec()),
            HttpHeader::new("Accept", b"application/json".to_vec()),
        ];
        request.sensitive_headers.push("x-api-key".into());

        HttpExecutor::new()
            .expect("create executor")
            .execute(request)
            .await
            .expect("follow cross-origin redirect");
        source.join().expect("join source server");
        let redirected_request =
            String::from_utf8_lossy(&target.join().expect("join target server"))
                .to_ascii_lowercase();

        assert!(!redirected_request.contains("authorization:"));
        assert!(!redirected_request.contains("cookie:"));
        assert!(!redirected_request.contains("x-api-key:"));
        assert!(redirected_request.contains("accept: application/json"));
    }
}
