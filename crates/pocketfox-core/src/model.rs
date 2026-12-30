use std::time::Duration;

use crate::ResponseBody;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HttpMethod {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
    Trace,
    Custom(String),
}

impl HttpMethod {
    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Options => "OPTIONS",
            Self::Trace => "TRACE",
            Self::Custom(method) => method,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NameValue {
    pub name: String,
    pub value: String,
    pub description: String,
    pub enabled: bool,
}

impl NameValue {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            description: String::new(),
            enabled: true,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HttpHeader {
    pub name: String,
    pub value: Vec<u8>,
    pub enabled: bool,
}

impl HttpHeader {
    pub fn new(name: impl Into<String>, value: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            enabled: true,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestBody(pub Vec<u8>);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MultipartRequest {
    pub parts: Vec<MultipartRequestPart>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestFileBody {
    pub path: std::path::PathBuf,
    pub size_bytes: u64,
    pub content_type: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MultipartRequestPart {
    pub name: String,
    pub value: MultipartRequestPartValue,
    pub headers: Vec<NameValue>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MultipartRequestPartValue {
    Text(String),
    File {
        path: std::path::PathBuf,
        file_name: String,
        content_type: Option<String>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HttpRequest {
    pub method: HttpMethod,
    pub url: String,
    pub query: Vec<NameValue>,
    pub headers: Vec<HttpHeader>,
    pub body: Option<RequestBody>,
    pub multipart: Option<MultipartRequest>,
    pub file_body: Option<RequestFileBody>,
    pub timeout: Duration,
    pub follow_redirects: bool,
    pub max_redirects: usize,
    pub verify_tls_certificates: bool,
    pub strip_sensitive_headers_on_cross_origin: bool,
    pub sensitive_headers: Vec<String>,
}

impl HttpRequest {
    pub fn new(method: HttpMethod, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            query: Vec::new(),
            headers: Vec::new(),
            body: None,
            multipart: None,
            file_body: None,
            timeout: Duration::from_secs(30),
            follow_redirects: true,
            max_redirects: 10,
            verify_tls_certificates: true,
            strip_sensitive_headers_on_cross_origin: true,
            sensitive_headers: vec![
                "authorization".into(),
                "cookie".into(),
                "cookie2".into(),
                "proxy-authorization".into(),
                "www-authenticate".into(),
            ],
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HttpResponse {
    pub status: u16,
    pub reason: Option<String>,
    pub version: String,
    pub headers: Vec<HttpHeader>,
    pub request_headers: Vec<HttpHeader>,
    pub body: ResponseBody,
    pub elapsed: Duration,
    pub timing: HttpResponseTiming,
    pub final_url: String,
    pub redirect_chain: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HttpResponseTiming {
    pub response_headers: Duration,
    pub body_download: Duration,
}
