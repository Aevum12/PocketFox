use pocketfox_core::{
    Application, ApplicationError, HttpHeader, HttpMethod, HttpRequest, MultipartRequest,
    MultipartRequestPart, MultipartRequestPartValue, NameValue, RequestBody, RequestFileBody,
};

#[tokio::test]
async fn streams_multipart_file_parts_and_generates_matching_boundary() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let address = listener.local_addr().expect("read test server address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept request");
        let mut request = Vec::new();
        let mut chunk = [0; 8192];
        loop {
            let read = stream.read(&mut chunk).expect("read request");
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
            if let Some(headers_end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..headers_end]).to_ascii_lowercase();
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap();
                if request.len() >= headers_end + 4 + length {
                    break;
                }
            }
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
        request
    });

    let temp = std::env::temp_dir().join(format!(
        "pocketfox-streaming-upload-{}",
        uuid::Uuid::new_v4()
    ));
    let payload = vec![0xa5; 2 * 1024 * 1024];
    std::fs::write(&temp, &payload).unwrap();
    let mut request = HttpRequest::new(HttpMethod::Post, format!("http://{address}/upload"));
    request.headers.push(HttpHeader::new(
        "Content-Type",
        b"multipart/form-data; charset=utf-8; boundary=obsolete".to_vec(),
    ));
    request.multipart = Some(MultipartRequest {
        parts: vec![
            MultipartRequestPart {
                name: "note".into(),
                value: MultipartRequestPartValue::Text("stream test".into()),
                headers: vec![NameValue::new("X-Part-Mode", "fast")],
            },
            MultipartRequestPart {
                name: "file".into(),
                value: MultipartRequestPartValue::File {
                    path: temp.clone(),
                    file_name: "payload.bin".into(),
                    content_type: Some("application/octet-stream".into()),
                },
                headers: vec![],
            },
        ],
    });
    assert!(
        request.body.is_none(),
        "multipart bytes must not be buffered in HttpRequest"
    );
    let response = Application::new()
        .unwrap()
        .execute_http(request)
        .await
        .unwrap();
    let sent = server.join().unwrap();
    let headers_end = sent
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap();
    let headers = String::from_utf8_lossy(&sent[..headers_end]).to_ascii_lowercase();
    let content_type = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-type: "))
        .unwrap();
    assert_eq!(
        headers
            .lines()
            .filter(|line| line.starts_with("content-type: "))
            .count(),
        1,
        "multipart transport must send one Content-Type header"
    );
    assert!(content_type.contains("charset=utf-8"));
    let boundary = content_type
        .split("boundary=")
        .nth(1)
        .expect("transport-generated multipart boundary");
    let diagnostic_content_type = response
        .request_headers
        .iter()
        .find(|header| header.name.eq_ignore_ascii_case("content-type"))
        .map(|header| String::from_utf8_lossy(&header.value))
        .unwrap();
    assert_eq!(diagnostic_content_type, content_type);
    let body = &sent[headers_end + 4..];
    assert!(
        body.windows(boundary.len())
            .any(|window| window == boundary.as_bytes())
    );
    assert!(
        body.windows(b"name=\"note\"".len())
            .any(|window| window == b"name=\"note\"")
    );
    assert!(
        body.to_ascii_lowercase()
            .windows(b"x-part-mode: fast".len())
            .any(|window| window == b"x-part-mode: fast")
    );
    assert!(
        body.windows(payload.len())
            .any(|window| window == payload.as_slice())
    );
    assert_eq!(response.body.read_all().unwrap(), b"ok");
    std::fs::remove_file(temp).unwrap();
}

#[tokio::test]
async fn streams_raw_file_body_without_buffering_it_in_the_request() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let address = listener.local_addr().expect("read test server address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept request");
        let mut request = Vec::new();
        let mut chunk = [0; 8192];
        loop {
            let read = stream.read(&mut chunk).expect("read request");
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
            if let Some(headers_end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..headers_end]).to_ascii_lowercase();
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap();
                if request.len() >= headers_end + 4 + length {
                    break;
                }
            }
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
        request
    });

    let temp = std::env::temp_dir().join(format!(
        "pocketfox-streaming-binary-{}",
        uuid::Uuid::new_v4()
    ));
    let payload = vec![0x5a; 2 * 1024 * 1024];
    std::fs::write(&temp, &payload).unwrap();
    let mut request = HttpRequest::new(HttpMethod::Post, format!("http://{address}/upload"));
    request.file_body = Some(RequestFileBody {
        path: temp.clone(),
        size_bytes: payload.len() as u64,
        content_type: "application/octet-stream".into(),
    });
    assert!(
        request.body.is_none(),
        "file bytes must not be buffered in HttpRequest"
    );
    let response = Application::new()
        .unwrap()
        .execute_http(request)
        .await
        .unwrap();
    let sent = server.join().unwrap();
    let headers_end = sent
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap();
    let headers = String::from_utf8_lossy(&sent[..headers_end]).to_ascii_lowercase();
    assert!(headers.contains("content-type: application/octet-stream"));
    assert!(headers.contains(&format!("content-length: {}", payload.len())));
    assert!(sent[headers_end + 4..].ends_with(&payload));
    assert_eq!(response.body.read_all().unwrap(), b"ok");
    std::fs::remove_file(temp).unwrap();
}
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

struct SlowWriter(Vec<u8>);

impl Write for SlowWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        thread::sleep(Duration::from_millis(80));
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn executes_request_and_preserves_response_body_bytes() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let address = listener.local_addr().expect("read test server address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept request");
        let mut request = Vec::new();
        let mut chunk = [0; 1024];
        loop {
            let read = stream.read(&mut chunk).expect("read request");
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
            if let Some(headers_end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..headers_end]).to_ascii_lowercase();
                let content_length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(0);
                if request.len() >= headers_end + 4 + content_length {
                    break;
                }
            }
        }
        stream
            .write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 4\r\nX-Test: yes\r\nConnection: close\r\n\r\n")
            .expect("write response headers");
        thread::sleep(Duration::from_millis(100));
        stream.write_all(b"pong").expect("write response body");
        request
    });

    let mut request = HttpRequest::new(HttpMethod::Post, format!("http://{address}/items"));
    request.query.push(NameValue::new("source", "ui test"));
    let mut disabled_query = NameValue::new("ignored", "value");
    disabled_query.enabled = false;
    request.query.push(disabled_query);
    request
        .headers
        .push(HttpHeader::new("x-client", b"pocketfox-test".to_vec()));
    let mut disabled_header = HttpHeader::new("x-ignored", b"value".to_vec());
    disabled_header.enabled = false;
    request.headers.push(disabled_header);
    request.body = Some(RequestBody(b"payload".to_vec()));

    let response = Application::new()
        .expect("create application")
        .execute_http(request)
        .await
        .expect("execute HTTP request");
    let request_bytes = server.join().expect("join test server");
    let request_text = String::from_utf8_lossy(&request_bytes).to_ascii_lowercase();

    assert!(request_text.starts_with("post /items?source=ui+test http/1.1"));
    assert!(request_text.contains("x-client: pocketfox-test"));
    assert!(!request_text.contains("ignored"));
    assert!(request_bytes.ends_with(b"payload"));
    assert_eq!(response.status, 201);
    assert_eq!(response.reason.as_deref(), Some("Created"));
    assert_eq!(response.version, "HTTP/1.1");
    assert_eq!(response.body.read_all().unwrap(), b"pong");
    assert!(response.timing.body_download >= Duration::from_millis(75));
    assert!(response.timing.response_headers < response.elapsed);
    assert!(
        response
            .headers
            .iter()
            .any(|header| header.name == "x-test" && header.value == b"yes")
    );
}

#[tokio::test]
async fn buffered_http_response_spills_at_the_application_memory_limit() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let address = listener.local_addr().expect("read test server address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept request");
        let mut request = [0; 1024];
        let _ = stream.read(&mut request).expect("read request");
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabcdef")
            .expect("write response");
    });

    let application = Application::new().expect("create application");
    application.set_response_body_memory_limit_bytes(4);
    let response = application
        .execute_http(HttpRequest::new(
            HttpMethod::Get,
            format!("http://{address}/large"),
        ))
        .await
        .expect("execute HTTP request");
    server.join().expect("join test server");

    assert!(response.body.is_file_backed());
    assert_eq!(response.body.read_prefix(3).unwrap(), b"abc");
    assert_eq!(response.body.read_all().unwrap(), b"abcdef");
}

#[tokio::test]
async fn sends_custom_http_method_without_a_body() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let address = listener.local_addr().expect("read test server address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept request");
        let mut request = Vec::new();
        let mut chunk = [0; 1024];
        loop {
            let read = stream.read(&mut chunk).expect("read request");
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
            if request.windows(4).any(|window| window == b"\r\n\r\n") {
                break;
            }
        }
        stream
            .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
            .expect("write response");
        request
    });

    let request = HttpRequest::new(
        HttpMethod::Custom("PURGE".into()),
        format!("http://{address}/cache"),
    );
    let response = Application::new()
        .expect("create application")
        .execute_http(request)
        .await
        .expect("execute HTTP request");
    let request_bytes = server.join().expect("join test server");
    let headers_end = request_bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("request headers end");
    let request_line = String::from_utf8_lossy(&request_bytes[..headers_end])
        .lines()
        .next()
        .expect("request line")
        .to_owned();

    assert_eq!(request_line, "PURGE /cache HTTP/1.1");
    assert!(request_bytes[headers_end + 4..].is_empty());
    assert_eq!(response.status, 204);
    assert!(response.body.is_empty());
}

#[tokio::test]
async fn preserves_repeated_response_headers_as_separate_fields() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let address = listener.local_addr().expect("read test server address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept request");
        let mut request = [0; 1024];
        let _ = stream.read(&mut request).expect("read request");
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nX-Repeat: first\r\nX-Repeat: second\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .expect("write response");
    });

    let response = Application::new()
        .expect("create application")
        .execute_http(HttpRequest::new(
            HttpMethod::Get,
            format!("http://{address}/headers"),
        ))
        .await
        .expect("execute HTTP request");
    server.join().expect("join test server");

    let repeated_values = response
        .headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case("x-repeat"))
        .map(|header| header.value.as_slice())
        .collect::<Vec<_>>();
    assert_eq!(repeated_values, [b"first".as_slice(), b"second".as_slice()]);
}

#[tokio::test]
async fn streams_response_bytes_to_writer_without_returning_a_buffered_body() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let address = listener.local_addr().expect("read test server address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept request");
        let mut request = [0; 1024];
        let _ = stream.read(&mut request).expect("read request");
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nX-Test: streamed\r\nConnection: close\r\n\r\n",
            )
            .expect("write response headers");
        thread::sleep(Duration::from_millis(100));
        stream.write_all(b"\0A\xff\n").expect("write response body");
    });

    let request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/download"));
    let mut output = SlowWriter(Vec::new());
    let response = Application::new()
        .expect("create application")
        .execute_http_to_writer(request, &mut output)
        .await
        .expect("stream response");
    server.join().expect("join test server");

    assert_eq!(output.0, [0x00, b'A', 0xff, b'\n']);
    assert_eq!(response.status, 200);
    assert_eq!(response.body_bytes_written, output.0.len() as u64);
    assert!(response.timing.body_download >= Duration::from_millis(75));
    assert!(response.timing.response_headers < response.elapsed);
    assert!(response.elapsed >= response.timing.body_download + Duration::from_millis(50));
    assert!(
        response
            .headers
            .iter()
            .any(|header| { header.name == "x-test" && header.value == b"streamed" })
    );
}

#[tokio::test]
async fn request_timeout_returns_a_transport_error() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let address = listener.local_addr().expect("read test server address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept request");
        thread::sleep(Duration::from_millis(150));
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
    });

    let mut request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/slow"));
    request.timeout = Duration::from_millis(25);
    let result = Application::new()
        .expect("create application")
        .execute_http(request)
        .await;
    server.join().expect("join test server");

    assert!(matches!(result, Err(ApplicationError::Transport(_))));
}
