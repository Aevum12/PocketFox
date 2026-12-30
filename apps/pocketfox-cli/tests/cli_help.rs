use std::{
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Stdio},
    thread,
};

fn run_cli(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pocketfox-cli"))
        .args(args)
        .output()
        .expect("CLI process should start")
}

fn run_cli_in(directory: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pocketfox-cli"))
        .current_dir(directory)
        .args(args)
        .output()
        .expect("CLI process should start")
}

fn run_cli_with_stdin(args: &[&str], input: &[u8]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pocketfox-cli"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("CLI process should start");
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

fn run_cli_with_closed_stdout(args: &[&str]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pocketfox-cli"))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("CLI process should start");
    drop(child.stdout.take());
    child.wait_with_output().unwrap()
}

fn create_closed_pipe_collection(root: &std::path::Path) -> (String, std::path::PathBuf) {
    let collection = pocketfox_core::create_collection(root, "Closed pipe").unwrap();
    (collection.id, collection.path)
}

fn save_closed_pipe_request(
    collection_path: &std::path::Path,
    id: &str,
    url: String,
    post_response_script: &str,
) {
    use pocketfox_core::{SavedRequest, SavedRequestBody, save_collection_request};

    save_collection_request(
        collection_path,
        &SavedRequest {
            id: id.into(),
            name: id.into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url,
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: Default::default(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: post_response_script.into(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: false,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();
}

#[test]
fn raw_output_and_request_body_can_be_piped_as_bytes() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut request = [0; 2048];
        let read = stream.read(&mut request).unwrap();
        let response_body = [0, 0xff, b'\n', 0x7f];
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            response_body.len()
        )
        .unwrap();
        stream.write_all(&response_body).unwrap();
        request[..read].to_vec()
    });
    let request_body = [0x00, b'A', 0xff, b'\n'];
    let output = run_cli_with_stdin(
        &[
            "POST",
            &format!("http://{address}/pipe"),
            "--body-file",
            "-",
            "--content-type",
            "application/octet-stream",
            "--output",
            "-",
        ],
        &request_body,
    );
    let request = server.join().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, [0, 0xff, b'\n', 0x7f]);
    assert!(output.stderr.is_empty());
    assert!(
        request
            .windows(request_body.len())
            .any(|window| window == request_body)
    );
}

#[test]
fn raw_output_exits_successfully_when_the_consumer_closes_its_pipe() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 1024];
        let _ = stream.read(&mut request).unwrap();
        let body = vec![b'x'; 1024 * 1024];
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .unwrap();
        let _ = stream.write_all(&body);
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_pocketfox-cli"))
        .args(["GET", &format!("http://{address}/large"), "--output", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("CLI process should start");
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    server.join().unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn sigint_cancels_cli_request_with_exit_130_and_removes_partial_output() {
    use std::sync::mpsc;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (response_started, response_started_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 1024];
        let _ = stream.read(&mut request).unwrap();
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\nConnection: close\r\n\r\npartial",
            )
            .unwrap();
        response_started.send(()).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
        let mut after_cancel = [0; 1];
        stream.read(&mut after_cancel)
    });
    let output_path = std::env::temp_dir().join(format!(
        "pocketfox-cli-sigint-{}-{}.bin",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let child = Command::new(env!("CARGO_BIN_EXE_pocketfox-cli"))
        .args([
            "GET",
            &format!("http://{address}/download"),
            "--output",
            output_path.to_str().unwrap(),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("CLI process should start");

    response_started_rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("server should start the response");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::fs::metadata(&output_path)
        .map(|metadata| metadata.len())
        .unwrap_or_default()
        == 0
    {
        assert!(
            std::time::Instant::now() < deadline,
            "CLI should write partial bytes"
        );
        thread::sleep(std::time::Duration::from_millis(10));
    }
    let signal = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("send SIGINT to CLI process");
    assert!(signal.success());
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        server.join().unwrap().unwrap(),
        0,
        "client should close the connection after cancellation"
    );

    assert_eq!(output.status.code(), Some(130));
    assert!(
        !output_path.exists(),
        "partial output must be removed after SIGINT"
    );
}

#[test]
fn event_and_run_report_stdout_exit_successfully_when_pipes_close() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let _ = stream.read(&mut request).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .unwrap();
        }
    });
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-closed-machine-pipes-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let (collection_id, collection_path) = create_closed_pipe_collection(&root);
    save_closed_pipe_request(
        &collection_path,
        "event-request",
        format!("http://{address}/event"),
        "",
    );
    save_closed_pipe_request(
        &collection_path,
        "report-request",
        format!("http://{address}/report"),
        "",
    );

    let event_output = run_cli_with_closed_stdout(&[
        "workspace",
        "run-request",
        &collection_id,
        "event-request",
        root.to_str().unwrap(),
        "--events-jsonl",
        "-",
    ]);
    assert!(
        event_output.status.success(),
        "{}",
        String::from_utf8_lossy(&event_output.stderr)
    );

    let report_output = run_cli_with_closed_stdout(&[
        "workspace",
        "run-collection",
        &collection_id,
        root.to_str().unwrap(),
        "--request",
        "report-request",
        "--report-jsonl",
        "-",
    ]);
    assert!(
        report_output.status.success(),
        "{}",
        String::from_utf8_lossy(&report_output.stderr)
    );
    server.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn collection_exit_codes_classify_preflight_assertion_and_transport_failures() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 1024];
        let _ = stream.read(&mut request).unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
    });
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-failure-codes-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let (collection_id, collection_path) = create_closed_pipe_collection(&root);
    save_closed_pipe_request(
        &collection_path,
        "assertion-request",
        format!("http://{address}/assertion"),
        "pm.test('fails', () => { throw new Error('no'); });",
    );
    save_closed_pipe_request(
        &collection_path,
        "transport-request",
        "http://127.0.0.1:1/transport".into(),
        "",
    );

    let preflight = run_cli(&[
        "workspace",
        "run-collection",
        &collection_id,
        root.to_str().unwrap(),
        "--request",
        "missing-request",
    ]);
    assert_eq!(preflight.status.code(), Some(2));

    let assertion = run_cli(&[
        "workspace",
        "run-collection",
        &collection_id,
        root.to_str().unwrap(),
        "--request",
        "assertion-request",
    ]);
    assert_eq!(assertion.status.code(), Some(3));

    let transport = run_cli(&[
        "workspace",
        "run-collection",
        &collection_id,
        root.to_str().unwrap(),
        "--request",
        "transport-request",
    ]);
    assert_eq!(transport.status.code(), Some(4));

    server.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cli_exit_codes_separate_input_assertion_transport_and_internal_errors() {
    let invalid = run_cli(&["GET", "http://example.test", "--timeout-ms", "0"]);
    assert_eq!(invalid.status.code(), Some(2));

    let script = std::env::temp_dir().join(format!(
        "pocketfox-cli-failed-test-{}-{}.js",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::write(
        &script,
        "pm.test('fails', () => { throw new Error('no'); });",
    )
    .unwrap();
    let failed_test = run_cli(&["script", script.to_str().unwrap()]);
    assert_eq!(failed_test.status.code(), Some(3));
    std::fs::remove_file(script).unwrap();

    let transport = run_cli(&["GET", "http://127.0.0.1:1/transport", "--timeout-ms", "500"]);
    assert_eq!(transport.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&transport.stderr).contains("HTTP transport:"));

    let internal = run_cli(&[
        "GET",
        "http://127.0.0.1:1/not-sent",
        "--output",
        "/no/such/pocketfox-parent/response.bin",
    ]);
    assert_eq!(internal.status.code(), Some(1));
}

#[test]
fn saved_request_raw_output_keeps_script_diagnostics_off_stdout() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, save_collection_request,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-raw-saved-request-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 1024];
        let _ = stream.read(&mut request).unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nanswer")
            .unwrap();
    });
    let collection = create_collection(&root, "Raw Output").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "raw-request".into(),
            name: "Raw request".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: format!("http://{address}/raw"),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: Default::default(),
            body: SavedRequestBody::Empty,
            pre_request_script: "console.log('script diagnostic')".into(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: false,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();

    let output = run_cli(&[
        "workspace",
        "run-request",
        &collection.id,
        "raw-request",
        root.to_str().unwrap(),
        "--output",
        "-",
    ]);
    server.join().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"answer");
    assert!(String::from_utf8_lossy(&output.stderr).contains("script diagnostic"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn saved_request_can_emit_versioned_jsonl_events_to_stdout() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, save_collection_request,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-events-stdout-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 1024];
        let _ = stream.read(&mut request).unwrap();
        stream
            .write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .unwrap();
    });
    let collection = create_collection(&root, "Event Output").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "event-request".into(),
            name: "Event request".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: format!("http://{address}/events"),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: Default::default(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: false,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();

    let output = run_cli(&[
        "workspace",
        "run-request",
        &collection.id,
        "event-request",
        root.to_str().unwrap(),
        "--events-jsonl",
        "-",
    ]);
    server.join().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines = String::from_utf8(output.stdout).unwrap();
    let events = lines
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert!(!events.is_empty());
    assert!(events.iter().all(|event| {
        event["schema_version"] == 1
            && event["correlation_id"].is_string()
            && event["level"].is_string()
            && event["component"].is_string()
    }));
    assert!(events.iter().any(|event| event["component"] == "transport"));
    assert!(events.iter().all(|event| event.get("body").is_none()));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("HTTP/1.1"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn postman_preview_outputs_computed_script_access_review_with_source_line() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-postman-preview-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("collection.json");
    std::fs::write(
        &source,
        r#"{"info":{"name":"Computed API","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},"item":[{"name":"Request","request":{"method":"GET","url":"https://example.test"},"event":[{"listen":"test","script":{"exec":["pm[apiRoot].setNextRequest('next');"]}}]}]}"#,
    )
    .unwrap();

    let output = run_cli(&["workspace", "preview-postman", source.to_str().unwrap()]);

    assert!(output.status.success());
    let preview: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let issue = preview["unsupported"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| {
            issue["message"]
                .as_str()
                .is_some_and(|message| message.contains("manual compatibility review"))
        })
        .unwrap();
    assert!(
        issue["path"]
            .as_str()
            .unwrap()
            .ends_with(".script.exec[line 1]")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn run_collection_previews_path_and_tag_selection_without_sending_requests() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, save_collection_request,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-selection-preview-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Selection").unwrap();
    for (id, tags) in [("first", vec!["smoke".to_owned()]), ("second", vec![])] {
        save_collection_request(
            &collection.path,
            &SavedRequest {
                id: id.into(),
                name: format!("Request {id}"),
                description: String::new(),
                tags,
                method: "GET".into(),
                url: "http://127.0.0.1:1/must-not-send".into(),
                path_params: Vec::new(),
                query_params: Vec::new(),
                headers: Vec::new(),
                authorization: Default::default(),
                body: SavedRequestBody::Empty,
                pre_request_script: String::new(),
                post_response_script: String::new(),
                timeout_ms: None,
                follow_redirects: None,
                max_redirects: None,
                verify_tls_certificates: None,
                strip_sensitive_headers_on_cross_origin: None,
                additional_sensitive_headers: Vec::new(),
                record_history: false,
                snapshot: String::new(),
            },
            None,
        )
        .unwrap();
    }

    let output = run_cli(&[
        "workspace",
        "run-collection",
        &collection.id,
        root.to_str().unwrap(),
        "--request-path",
        "requests/second.json",
        "--tag",
        "SMOKE",
        "--preview-selection",
    ]);

    assert!(output.status.success());
    let preview: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(preview["schema_version"], 1);
    assert_eq!(preview["requests"][0]["id"], "first");
    assert_eq!(preview["requests"][1]["id"], "second");
    assert_eq!(
        preview["requests"][1]["relative_path"],
        "requests/second.json"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn run_collection_executes_only_requests_matched_by_tag_or_relative_path() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, create_collection_environment,
        save_collection_request,
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for _ in 0..5 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 2048];
            let _ = stream.read(&mut request).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .unwrap();
        }
    });
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-selection-run-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Selection").unwrap();
    let local = create_collection_environment(&collection.path, "Local").unwrap();
    let staging = create_collection_environment(&collection.path, "Staging").unwrap();
    for (id, tags, url) in [
        (
            "selected",
            vec!["smoke".to_owned()],
            format!("http://{address}/selected"),
        ),
        (
            "not-selected",
            vec![],
            "http://127.0.0.1:1/must-not-send".to_owned(),
        ),
    ] {
        save_collection_request(
            &collection.path,
            &SavedRequest {
                id: id.into(),
                name: format!("Request {id}"),
                description: String::new(),
                tags,
                method: "GET".into(),
                url,
                path_params: Vec::new(),
                query_params: Vec::new(),
                headers: Vec::new(),
                authorization: Default::default(),
                body: SavedRequestBody::Empty,
                pre_request_script: String::new(),
                post_response_script: String::new(),
                timeout_ms: None,
                follow_redirects: None,
                max_redirects: None,
                verify_tls_certificates: None,
                strip_sensitive_headers_on_cross_origin: None,
                additional_sensitive_headers: Vec::new(),
                record_history: false,
                snapshot: String::new(),
            },
            None,
        )
        .unwrap();
    }

    let output = run_cli(&[
        "workspace",
        "run-collection",
        &collection.id,
        root.to_str().unwrap(),
        "--tag",
        "smoke",
        "--report-jsonl",
        "-",
    ]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let records = stdout
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(records[0]["record"], "run");
    assert_eq!(records[1]["record"], "step");
    assert_eq!(records[1]["step"]["request_id"], "selected");
    assert!(!stdout.contains("Request selected"));
    assert!(!stdout.contains("Request not-selected"));

    let output = run_cli(&[
        "workspace",
        "run-collection",
        &collection.id,
        root.to_str().unwrap(),
        "--request-path",
        "requests/selected.json",
        "--report-jsonl",
        "-",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path_records = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|record| record["record"] == "step")
        .collect::<Vec<_>>();
    assert_eq!(path_records.len(), 1);
    assert_eq!(path_records[0]["step"]["request_id"], "selected");

    let data_path = root.join("rows.json");
    std::fs::write(&data_path, r#"[{"case":"data"}]"#).unwrap();
    let output = run_cli(&[
        "workspace",
        "run-collection",
        &collection.id,
        root.to_str().unwrap(),
        "--tag",
        "smoke",
        "--data-file",
        data_path.to_str().unwrap(),
        "--data-format",
        "json",
        "--report-jsonl",
        "-",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let records = stdout
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(records[0]["record"], "run");
    assert_eq!(records[0]["selected_rows"], 1);
    assert_eq!(records[1]["record"], "iteration");
    assert!(records.iter().any(|record| record["record"] == "step"));

    let output = run_cli(&[
        "workspace",
        "run-collection",
        &collection.id,
        root.to_str().unwrap(),
        "--tag",
        "smoke",
        "--environment",
        &local.profile.id,
        "--environment",
        &staging.profile.id,
        "--report-jsonl",
        "-",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let records = stdout
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(records[0]["record"], "environment_matrix");
    assert_eq!(records[0]["environment_count"], 2);
    assert_eq!(
        records
            .iter()
            .filter(|record| record["record"] == "step")
            .count(),
        2
    );
    assert!(!stdout.contains("Environment Local"));
    server.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_run_request_resolves_saved_bearer_authorization_from_cli_variable() {
    use pocketfox_core::{
        AuthorizationDraft, SavedRequest, SavedRequestBody, create_collection,
        save_collection_request,
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        let length = stream.read(&mut request).unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
        String::from_utf8_lossy(&request[..length]).into_owned()
    });
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-saved-auth-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Authorization").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "authenticated".into(),
            name: "Authenticated request".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: format!("http://{address}/resource"),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::Bearer {
                token: "{{access_token}}".into(),
            },
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: false,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();

    let output = run_cli(&[
        "workspace",
        "run-request",
        &collection.id,
        "authenticated",
        root.to_str().unwrap(),
        "--env-var",
        "access_token=runtime-token",
    ]);
    let sent_request = server.join().unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        sent_request
            .to_ascii_lowercase()
            .contains("authorization: bearer runtime-token")
    );
    assert!(
        !std::fs::read_to_string(collection.path.join("requests/authenticated.json"))
            .unwrap()
            .contains("runtime-token")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_run_request_resolves_persisted_collection_over_workspace_values() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, load_collection_variable_values,
        load_workspace_variable_values, save_collection_request, save_collection_variable_values,
        save_workspace_variable_values,
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        let length = stream.read(&mut request).unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
        String::from_utf8_lossy(&request[..length]).into_owned()
    });
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-persisted-vars-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Persisted variables").unwrap();
    let workspace_values = load_workspace_variable_values(&root).unwrap();
    save_workspace_variable_values(
        &root,
        &[pocketfox_core::NameValue::new("route", "from-workspace")],
        &workspace_values.snapshot,
    )
    .unwrap();
    let collection_values = load_collection_variable_values(&collection.path).unwrap();
    save_collection_variable_values(
        &collection.path,
        &[pocketfox_core::NameValue::new("route", "from-collection")],
        &collection_values.snapshot,
    )
    .unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "scope-order".into(),
            name: "Scope order".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: format!("http://{address}/{{{{route}}}}"),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: pocketfox_core::AuthorizationDraft::None,
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: false,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();

    let output = run_cli(&[
        "workspace",
        "run-request",
        &collection.id,
        "scope-order",
        root.to_str().unwrap(),
        "--global-var",
        "route=from-cli-workspace",
    ]);
    let sent_request = server.join().unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        sent_request.starts_with("GET /from-collection "),
        "{sent_request}"
    );
    assert!(!sent_request.contains("from-workspace"));
    assert!(!sent_request.contains("from-cli-workspace"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_preview_request_uses_persisted_scopes_and_cli_environment_override() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, create_collection_environment,
        load_collection_variable_values, load_workspace_variable_values,
        save_collection_environment, save_collection_request, save_collection_variable_values,
        save_workspace_variable_values,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-variable-preview-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Variable preview").unwrap();
    let workspace_values = load_workspace_variable_values(&root).unwrap();
    save_workspace_variable_values(
        &root,
        &[pocketfox_core::NameValue::new(
            "apiUrl",
            "https://workspace.example.test",
        )],
        &workspace_values.snapshot,
    )
    .unwrap();
    let collection_values = load_collection_variable_values(&collection.path).unwrap();
    save_collection_variable_values(
        &collection.path,
        &[pocketfox_core::NameValue::new(
            "apiUrl",
            "https://collection.example.test",
        )],
        &collection_values.snapshot,
    )
    .unwrap();
    let mut environment = create_collection_environment(&collection.path, "Test").unwrap();
    environment.profile.variables = vec![pocketfox_core::NameValue::new(
        "apiUrl",
        "https://environment.example.test",
    )];
    environment.snapshot = save_collection_environment(
        &collection.path,
        &environment.profile,
        &environment.snapshot,
    )
    .unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "preview-variable".into(),
            name: "Preview variable".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "{{apiUrl}}/users".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: pocketfox_core::AuthorizationDraft::None,
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: false,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();

    let preview = run_cli(&[
        "workspace",
        "preview-request",
        &collection.id,
        "preview-variable",
        root.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    let preview_json: serde_json::Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert_eq!(preview_json["url"], "https://collection.example.test/users");

    let environment_preview = run_cli(&[
        "workspace",
        "preview-request",
        &collection.id,
        "preview-variable",
        root.to_str().unwrap(),
        "--json",
        "--environment",
        &environment.profile.id,
    ]);
    assert!(
        environment_preview.status.success(),
        "{}",
        String::from_utf8_lossy(&environment_preview.stderr)
    );
    let environment_json: serde_json::Value =
        serde_json::from_slice(&environment_preview.stdout).unwrap();
    assert_eq!(
        environment_json["url"],
        "https://environment.example.test/users"
    );

    let overridden = run_cli(&[
        "workspace",
        "preview-request",
        &collection.id,
        "preview-variable",
        root.to_str().unwrap(),
        "--json",
        "--environment",
        &environment.profile.id,
        "--env-var",
        "apiUrl=https://cli.example.test",
    ]);
    assert!(
        overridden.status.success(),
        "{}",
        String::from_utf8_lossy(&overridden.stderr)
    );
    let overridden_json: serde_json::Value = serde_json::from_slice(&overridden.stdout).unwrap();
    assert_eq!(overridden_json["url"], "https://cli.example.test/users");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_manual_example_prepares_request_with_persisted_environment_values() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, create_collection_environment,
        list_response_examples, load_collection_variable_values, load_response_example,
        load_workspace_variable_values, save_collection_environment, save_collection_request,
        save_collection_variable_values, save_workspace_variable_values,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-manual-example-scopes-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Manual example scopes").unwrap();
    let workspace_values = load_workspace_variable_values(&root).unwrap();
    save_workspace_variable_values(
        &root,
        &[pocketfox_core::NameValue::new(
            "apiUrl",
            "https://workspace.example.test",
        )],
        &workspace_values.snapshot,
    )
    .unwrap();
    let collection_values = load_collection_variable_values(&collection.path).unwrap();
    save_collection_variable_values(
        &collection.path,
        &[pocketfox_core::NameValue::new(
            "apiUrl",
            "https://collection.example.test",
        )],
        &collection_values.snapshot,
    )
    .unwrap();
    let mut environment = create_collection_environment(&collection.path, "Test").unwrap();
    environment.profile.variables = vec![pocketfox_core::NameValue::new(
        "apiUrl",
        "https://test.example.test",
    )];
    environment.snapshot = save_collection_environment(
        &collection.path,
        &environment.profile,
        &environment.snapshot,
    )
    .unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "manual-example-scope".into(),
            name: "Manual example scope".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "{{apiUrl}}/users".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: pocketfox_core::AuthorizationDraft::None,
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: false,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();
    let body_path = root.join("response.json");
    std::fs::write(&body_path, b"{\"ok\":true}").unwrap();

    let output = run_cli_in(
        &root,
        &[
            "workspace",
            "create-manual-example",
            &collection.id,
            "manual-example-scope",
            "Test response",
            "200",
            "response.json",
            ".",
            "--confirm-response-body-secrets",
            "--environment",
            &environment.profile.id,
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let examples = list_response_examples(&collection.path, "manual-example-scope").unwrap();
    let example =
        load_response_example(&collection.path, "manual-example-scope", &examples[0].id).unwrap();
    assert_eq!(
        example.environment_id.as_deref(),
        Some(environment.profile.id.as_str())
    );
    assert_eq!(example.request.url, "https://test.example.test/users");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_path_argument_is_resolved_from_cli_current_directory() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-relative-workspace-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();

    let output = run_cli_in(
        &root,
        &["workspace", "create-collection", "Relative", "workspace"],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(root.join("workspace/workspace.json").is_file());
    assert!(root.join("workspace/collections.json").is_file());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_collection_data_scope_overrides_environment_collection_and_workspace() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, create_collection_environment,
        load_collection_variable_values, load_workspace_variable_values,
        save_collection_environment, save_collection_request, save_collection_variable_values,
        save_workspace_variable_values,
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        let length = stream.read(&mut request).unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
        String::from_utf8_lossy(&request[..length]).into_owned()
    });
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-data-scope-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Data scope precedence").unwrap();
    let workspace_values = load_workspace_variable_values(&root).unwrap();
    save_workspace_variable_values(
        &root,
        &[pocketfox_core::NameValue::new("route", "workspace")],
        &workspace_values.snapshot,
    )
    .unwrap();
    let collection_values = load_collection_variable_values(&collection.path).unwrap();
    save_collection_variable_values(
        &collection.path,
        &[pocketfox_core::NameValue::new("route", "collection")],
        &collection_values.snapshot,
    )
    .unwrap();
    let mut environment = create_collection_environment(&collection.path, "Test").unwrap();
    environment.profile.variables = vec![pocketfox_core::NameValue::new("route", "environment")];
    environment.snapshot = save_collection_environment(
        &collection.path,
        &environment.profile,
        &environment.snapshot,
    )
    .unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "data-scope".into(),
            name: "Data scope".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: format!("http://{address}/{{{{route}}}}"),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: pocketfox_core::AuthorizationDraft::None,
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: false,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();
    let data_path = root.join("rows.json");
    std::fs::write(&data_path, r#"[{"route":"data"}]"#).unwrap();

    let output = run_cli(&[
        "workspace",
        "run-collection",
        &collection.id,
        root.to_str().unwrap(),
        "--request",
        "data-scope",
        "--environment",
        &environment.profile.id,
        "--data-file",
        data_path.to_str().unwrap(),
        "--data-format",
        "json",
    ]);
    let sent_request = server.join().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(sent_request.starts_with("GET /data "), "{sent_request}");
    assert!(!sent_request.contains("workspace"));
    assert!(!sent_request.contains("collection"));
    assert!(!sent_request.contains("environment"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn request_preview_json_keeps_a_redacted_partial_plan_on_preparation_error() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, save_collection_request,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-partial-request-preview-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Partial request preview").unwrap();
    let file_path = collection.path.join("request-files/partial/payload.bin");
    std::fs::create_dir_all(file_path.parent().unwrap()).unwrap();
    std::fs::write(&file_path, b"abc").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "partial".into(),
            name: "Partial request".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://api.example.test/items".into(),
            path_params: Vec::new(),
            query_params: vec![pocketfox_core::NameValue::new("token", "query-secret")],
            headers: vec![pocketfox_core::NameValue::new("X-Api-Key", "header-secret")],
            authorization: pocketfox_core::AuthorizationDraft::Bearer {
                token: "{{missing_token}}".into(),
            },
            body: SavedRequestBody::Multipart(vec![
                pocketfox_core::MultipartField {
                    name: "note".into(),
                    enabled: true,
                    value: pocketfox_core::MultipartFieldValue::Text("body-secret".into()),
                    headers: Vec::new(),
                },
                pocketfox_core::MultipartField {
                    name: "file".into(),
                    enabled: true,
                    value: pocketfox_core::MultipartFieldValue::File {
                        reference: pocketfox_core::RequestFileReference::CollectionAsset {
                            path: "request-files/partial/payload.bin".into(),
                        },
                        content_type: Some("application/octet-stream".into()),
                    },
                    headers: Vec::new(),
                },
            ]),
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: vec!["X-Api-Key".into()],
            record_history: false,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();

    let output = run_cli(&[
        "workspace",
        "preview-request",
        &collection.id,
        "partial",
        root.to_str().unwrap(),
        "--json",
    ]);

    assert_eq!(output.status.code(), Some(5));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["prepared"], false);
    assert_eq!(json["partial_request"]["method"], "POST");
    assert_eq!(json["partial_request"]["authorization"], "Bearer");
    assert_eq!(
        json["partial_request"]["body"]["file_metadata"][0]["size_bytes"],
        3
    );
    assert_eq!(
        json["partial_request"]["body"]["file_metadata"][0]["sha256"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    for protected in ["query-secret", "header-secret", "body-secret"] {
        assert!(!combined.contains(protected));
    }
    assert!(json.to_string().contains("••••••"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_run_graphql_displays_http_status_body_and_graphql_errors() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, save_collection_request,
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 2048];
        let _ = stream.read(&mut request).unwrap();
        let body =
            br#"{"data":{"user":null},"errors":[{"message":"user unavailable","path":["user"]}]}"#;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .unwrap();
        stream.write_all(body).unwrap();
    });
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-graphql-response-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "GraphQL").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "graphql-errors".into(),
            name: "GraphQL errors".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: format!("http://{address}/graphql"),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: Default::default(),
            body: SavedRequestBody::Graphql {
                document: "query { user { id } }".into(),
                variables: "{}".into(),
                operation_name: None,
            },
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: false,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();

    let output = run_cli(&[
        "workspace",
        "run-request",
        &collection.id,
        "graphql-errors",
        root.to_str().unwrap(),
    ]);
    server.join().unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("200 OK"));
    assert!(stdout.contains(r#""data":{"user":null}"#));
    assert!(stdout.contains("GraphQL errors (1):"));
    assert!(stdout.contains("user unavailable"));
    assert!(stdout.contains("path: \"user\""));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_run_request_resolves_cli_path_variable_before_transport() {
    use pocketfox_core::{
        AuthorizationDraft, NameValue, SavedRequest, SavedRequestBody, create_collection,
        save_collection_request,
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        let length = stream.read(&mut request).unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
        String::from_utf8_lossy(&request[..length]).into_owned()
    });
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-path-variable-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Path variable").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "path-variable".into(),
            name: "Path variable request".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: format!("http://{address}/items/:id"),
            path_params: vec![NameValue::new("id", "saved-value")],
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: false,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();

    let output = run_cli(&[
        "workspace",
        "run-request",
        &collection.id,
        "path-variable",
        root.to_str().unwrap(),
        "--path-var",
        "id=fox / 1",
    ]);
    let sent_request = server.join().unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(sent_request.starts_with("GET /items/fox%20%2F%201 HTTP/1.1"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_search_returns_typed_json_matches_from_the_shared_core_index() {
    use pocketfox_core::{
        AuthorizationDraft, SavedRequest, SavedRequestBody, create_collection,
        save_collection_request,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-search-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Searchable API").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "health".into(),
            name: "Health check".into(),
            description: "Readiness endpoint".into(),
            tags: vec!["smoke".into()],
            method: "GET".into(),
            url: "https://api.example.test/health".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: true,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();

    let output = run_cli(&[
        "workspace",
        "search",
        "Readiness",
        "--workspace",
        root.to_str().unwrap(),
        "--type",
        "request",
        "--protocol",
        "rest",
        "--method",
        "GET",
        "--tag",
        "smoke",
        "--json",
    ]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["results"][0]["entity_type"], "request");
    assert_eq!(json["results"][0]["id"], "health");
    assert_eq!(
        json["results"][0]["matches"][0]["fragment"],
        "Readiness endpoint"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_folder_commands_manage_hierarchy_and_confirm_cascade_delete() {
    use pocketfox_core::{
        AuthorizationDraft, SavedRequest, SavedRequestBody, create_collection, open_workspace,
        save_collection_request,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-folders-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Folder operations").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "request".into(),
            name: "Nested request".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: true,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();

    let workspace = root.to_str().unwrap();
    let create_folder = |name: &str, parent: &str| {
        let output = run_cli(&[
            "workspace",
            "create-folder",
            &collection.id,
            name,
            parent,
            workspace,
        ]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .rsplit_once('(')
            .and_then(|(_, tail)| tail.split_once(')'))
            .map(|(id, _)| id.to_owned())
            .expect("create-folder prints its new ID")
    };
    let parent = create_folder("Parent", "root");
    let nested = create_folder("Nested", &parent);
    let sibling = create_folder("Sibling", "root");

    let output = run_cli(&[
        "workspace",
        "move-request-to-folder",
        &collection.id,
        "request",
        &nested,
        workspace,
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = run_cli(&[
        "workspace",
        "move-folder",
        &collection.id,
        &nested,
        "root",
        workspace,
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = run_cli(&[
        "workspace",
        "reorder-item",
        &collection.id,
        "root",
        &sibling,
        "1",
        workspace,
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let before_delete = open_workspace(&root).unwrap();
    assert!(
        before_delete.collections[0]
            .requests
            .iter()
            .any(|request| request.id == "request")
    );
    assert!(matches!(
        &before_delete.collections[0].items[0],
        pocketfox_core::CollectionItemSummary::Folder(folder) if folder.id == sibling
    ));

    let output = run_cli(&[
        "workspace",
        "delete-folder",
        &collection.id,
        &nested,
        workspace,
    ]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("requires explicit confirmation"));
    assert!(collection.path.join("requests/request.json").is_file());

    let output = run_cli(&[
        "workspace",
        "delete-folder",
        &collection.id,
        &nested,
        workspace,
        "--yes",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!collection.path.join("requests/request.json").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_move_asset_updates_request_reference_within_collection() {
    use pocketfox_core::{
        AuthorizationDraft, RequestFileReference, SavedRequest, SavedRequestBody,
        create_collection, load_collection_request, save_collection_request,
    };
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-move-asset-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Move asset").unwrap();
    let source = "request-files/request/payload.bin";
    let destination = "request-files/archive/payload.bin";
    let source_file = collection.path.join(source);
    std::fs::create_dir_all(source_file.parent().unwrap()).unwrap();
    std::fs::write(&source_file, b"payload").unwrap();
    let request = SavedRequest {
        id: "request".into(),
        name: "Upload".into(),
        description: String::new(),
        tags: Vec::new(),
        method: "POST".into(),
        url: "https://example.test".into(),
        path_params: Vec::new(),
        query_params: Vec::new(),
        headers: Vec::new(),
        authorization: AuthorizationDraft::None,
        body: SavedRequestBody::BinaryFile {
            reference: RequestFileReference::CollectionAsset {
                path: source.into(),
            },
            content_type: "application/octet-stream".into(),
        },
        pre_request_script: String::new(),
        post_response_script: String::new(),
        timeout_ms: None,
        follow_redirects: None,
        max_redirects: None,
        verify_tls_certificates: None,
        strip_sensitive_headers_on_cross_origin: None,
        additional_sensitive_headers: Vec::new(),
        record_history: true,
        snapshot: String::new(),
    };
    save_collection_request(&collection.path, &request, None).unwrap();

    let output = run_cli(&[
        "workspace",
        "move-asset",
        &collection.id,
        source,
        destination,
        root.to_str().unwrap(),
    ]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("updated 1 reference owner(s)")
    );
    assert!(!collection.path.join(source).exists());
    assert_eq!(
        std::fs::read(collection.path.join(destination)).unwrap(),
        b"payload"
    );
    assert!(
        matches!(load_collection_request(&collection.path, "request").unwrap().body,
        SavedRequestBody::BinaryFile { reference: RequestFileReference::CollectionAsset { path }, .. } if path == destination)
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_move_asset_updates_response_example_body_metadata() {
    use pocketfox_core::{
        AuthorizationDraft, HttpHeader, HttpMethod, HttpRequest, ManualExampleResponseDraft,
        ResponseExampleDraft, ResponseExampleVariant, SavedRequest, SavedRequestBody,
        create_collection, create_manual_response_example, read_response_example_body,
        save_collection_request,
    };
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-move-example-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Move example body").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "request".into(),
            name: "Get response".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: true,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();
    let bytes = vec![0x5a; 1024 * 1024 + 1];
    let example = create_manual_response_example(
        &collection.path,
        "request",
        &ResponseExampleDraft {
            name: "Binary response".into(),
            description: String::new(),
            tags: Vec::new(),
            variant: ResponseExampleVariant::Success,
            environment_id: None,
            make_default: false,
            acknowledge_response_body_secrets: true,
        },
        &HttpRequest::new(HttpMethod::Get, "https://example.test"),
        &ManualExampleResponseDraft {
            status: 200,
            reason: None,
            version: "HTTP/1.1".into(),
            headers: vec![HttpHeader::new(
                "Content-Type",
                b"application/octet-stream".to_vec(),
            )],
            body: bytes.clone(),
        },
    )
    .unwrap();
    let source = format!("examples/request/{}/body.bin", example.id);
    let destination = format!("examples/request/{}/payload/response.bin", example.id);

    let output = run_cli(&[
        "workspace",
        "move-asset",
        &collection.id,
        &source,
        &destination,
        root.to_str().unwrap(),
    ]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        read_response_example_body(&collection.path, "request", &example.id).unwrap(),
        bytes
    );
    assert!(!collection.path.join(source).exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_move_request_copies_referenced_asset_and_preserves_source_usage() {
    use pocketfox_core::{
        AuthorizationDraft, RequestFileReference, SavedRequest, SavedRequestBody,
        create_collection, duplicate_collection_request, load_collection_request,
        save_collection_request,
    };
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-move-request-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let source = create_collection(&root, "Source").unwrap();
    let destination = create_collection(&root, "Destination").unwrap();
    let source_path = "request-files/shared/payload.bin";
    let source_file = source.path.join(source_path);
    std::fs::create_dir_all(source_file.parent().unwrap()).unwrap();
    std::fs::write(&source_file, b"shared payload").unwrap();
    save_collection_request(
        &source.path,
        &SavedRequest {
            id: "saved".into(),
            name: "Upload".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test/upload".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: SavedRequestBody::BinaryFile {
                reference: RequestFileReference::CollectionAsset {
                    path: source_path.into(),
                },
                content_type: "application/octet-stream".into(),
            },
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: true,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();
    let duplicate = duplicate_collection_request(&source.path, "saved", "Upload copy").unwrap();

    let output = run_cli(&[
        "workspace",
        "move-request",
        &source.id,
        "saved",
        &destination.id,
        root.to_str().unwrap(),
    ]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("Moved request Upload (saved)")
    );
    assert!(load_collection_request(&source.path, "saved").is_err());
    assert!(load_collection_request(&source.path, &duplicate.id).is_ok());
    let moved = load_collection_request(&destination.path, "saved").unwrap();
    assert!(matches!(
        moved.body,
        SavedRequestBody::BinaryFile {
            reference: RequestFileReference::CollectionAsset { ref path },
            ..
        } if path == "request-files/saved/payload.bin"
    ));
    assert_eq!(std::fs::read(source_file).unwrap(), b"shared payload");
    assert_eq!(
        std::fs::read(destination.path.join("request-files/saved/payload.bin")).unwrap(),
        b"shared payload"
    );
    let duplicate = load_collection_request(&source.path, &duplicate.id).unwrap();
    assert!(matches!(
        duplicate.body,
        SavedRequestBody::BinaryFile {
            reference: RequestFileReference::CollectionAsset { ref path },
            ..
        } if path == source_path
    ));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_duplicate_folder_copies_request_assets_without_runtime_artifacts() {
    use pocketfox_core::{
        AuthorizationDraft, RequestFileReference, SavedRequest, SavedRequestBody,
        collection_folder_request_ids, create_collection, create_collection_folder,
        load_collection_request, move_collection_request_to_folder, open_workspace,
        save_collection_request,
    };
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-duplicate-folder-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Folders").unwrap();
    let folder_id = create_collection_folder(&collection.path, None, "Uploads").unwrap();
    let asset_path = "request-files/shared/payload.bin";
    std::fs::create_dir_all(collection.path.join("request-files/shared")).unwrap();
    std::fs::write(collection.path.join(asset_path), b"folder asset").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "upload".into(),
            name: "Upload".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test/upload".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: SavedRequestBody::BinaryFile {
                reference: RequestFileReference::CollectionAsset {
                    path: asset_path.into(),
                },
                content_type: "application/octet-stream".into(),
            },
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: true,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();
    move_collection_request_to_folder(&collection.path, "upload", Some(&folder_id)).unwrap();
    let latest_response = collection
        .path
        .join("responses/upload/latest.response.json");
    std::fs::create_dir_all(latest_response.parent().unwrap()).unwrap();
    std::fs::write(&latest_response, b"latest response").unwrap();
    let history = root
        .join("runtime/history")
        .join(&collection.id)
        .join("upload/run.json");
    std::fs::create_dir_all(history.parent().unwrap()).unwrap();
    std::fs::write(&history, b"run history").unwrap();

    let output = run_cli(&[
        "workspace",
        "duplicate-folder",
        &collection.id,
        &folder_id,
        root.to_str().unwrap(),
    ]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = String::from_utf8(output.stdout).unwrap();
    let duplicate_folder_id = output
        .trim_end()
        .strip_prefix("Duplicated folder (")
        .and_then(|value| value.strip_suffix(')'))
        .expect("CLI should return the duplicate folder ID");
    let workspace = open_workspace(&root).unwrap();
    let (_, duplicated_requests) =
        collection_folder_request_ids(&workspace.collections[0].items, duplicate_folder_id)
            .unwrap();
    assert_eq!(duplicated_requests.len(), 1);
    let duplicated_request_id = &duplicated_requests[0];
    assert_ne!(duplicated_request_id, "upload");
    let duplicated = load_collection_request(&collection.path, duplicated_request_id).unwrap();
    assert!(matches!(
        duplicated.body,
        SavedRequestBody::BinaryFile {
            reference: RequestFileReference::CollectionAsset { ref path },
            ..
        } if path == &format!("request-files/{duplicated_request_id}/payload.bin")
    ));
    assert_eq!(
        std::fs::read(
            collection
                .path
                .join("request-files")
                .join(duplicated_request_id)
                .join("payload.bin")
        )
        .unwrap(),
        b"folder asset"
    );
    assert!(
        !collection
            .path
            .join("responses")
            .join(duplicated_request_id)
            .exists()
    );
    assert!(
        !root
            .join("runtime/history")
            .join(&collection.id)
            .join(duplicated_request_id)
            .exists()
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn request_header_diagnostics_are_opt_in_and_redacted() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 2048];
            let _ = stream.read(&mut request).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .unwrap();
        }
    });

    let url = format!("http://{address}/");
    let output = run_cli(&[
        "GET",
        &url,
        "--header",
        "Cookie: sid=cookie-secret; theme=dark",
        "--header",
        "Authorization: Bearer auth-secret",
        "--show-request-headers",
    ]);

    let output_path = std::env::temp_dir().join(format!(
        "pocketfox-cli-header-diagnostics-{}-{}.bin",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let output_path_text = output_path.to_str().unwrap();
    let streamed = run_cli(&[
        "GET",
        &url,
        "--header",
        "Cookie: sid=cookie-secret; theme=dark",
        "--header",
        "Authorization: Bearer auth-secret",
        "--show-request-headers",
        "--output",
        output_path_text,
    ]);
    server.join().unwrap();

    for output in [&output, &streamed] {
        assert!(output.status.success());
        let stdout = String::from_utf8(output.stdout.clone()).unwrap();
        let diagnostics = stdout.to_ascii_lowercase();
        assert!(diagnostics.contains("request headers:"));
        assert!(
            diagnostics.contains("cookie: sid=<redacted>; theme=<redacted>"),
            "stdout: {stdout}"
        );
        assert!(diagnostics.contains("authorization: <redacted>"));
        assert!(!stdout.contains("cookie-secret"));
        assert!(!stdout.contains("auth-secret"));
    }
    assert_eq!(std::fs::read(&output_path).unwrap(), b"ok");
    std::fs::remove_file(output_path).unwrap();
}

#[test]
fn top_level_help_returns_success_and_lists_command_families() {
    let output = run_cli(&["--help"]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("workspace <command>"));
    assert!(stdout.contains("codegen <target>"));
    assert!(stdout.contains("0 success, 1 internal/unclassified, 2 invalid input, 3 failed assertions, 4 HTTP transport, 130 cancelled"));
}

#[test]
fn workspace_help_returns_success_and_lists_supported_groups() {
    let output = run_cli(&["workspace", "--help"]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("run-collection"));
    assert!(stdout.contains("environments"));
    assert!(stdout.contains("list-assets"));
    assert!(stdout.contains("add-asset"));
    assert!(stdout.contains("restore-asset"));
}

#[test]
fn run_collection_help_documents_stable_selectors_and_preview() {
    let output = run_cli(&["workspace", "run-collection", "--help"]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    for option in [
        "--request-path",
        "--tag",
        "--folder",
        "--preview-selection",
        "--report-jsonl -",
    ] {
        assert!(stdout.contains(option), "missing {option} in: {stdout}");
    }
}

#[test]
fn workspace_add_asset_explicitly_copies_to_collection_relative_path() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-add-asset-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let created = run_cli(&[
        "workspace",
        "create-collection",
        "Add asset test",
        root.to_str().unwrap(),
    ]);
    assert!(created.status.success());
    let created_text = String::from_utf8(created.stdout).unwrap();
    let collection_id = created_text
        .split_once('(')
        .and_then(|(_, value)| value.split_once(')'))
        .map(|(id, _)| id)
        .unwrap();
    let collection = std::fs::read_dir(root.join("collections"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let source = root.join("private-source.bin");
    std::fs::write(&source, b"explicit collection asset").unwrap();
    let output = run_cli(&[
        "workspace",
        "add-asset",
        collection_id,
        "request-files/shared/payload.bin",
        source.to_str().unwrap(),
        root.to_str().unwrap(),
    ]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let copied = collection.join("request-files/shared/payload.bin");
    assert_eq!(std::fs::read(copied).unwrap(), b"explicit collection asset");
    assert!(std::fs::metadata(&source).is_ok());
    let inventory = run_cli(&["workspace", "list-assets", root.to_str().unwrap()]);
    let report: serde_json::Value = serde_json::from_slice(&inventory.stdout).unwrap();
    assert_eq!(
        report["assets"][0]["path"],
        "request-files/shared/payload.bin"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_list_assets_returns_collection_relative_json_inventory() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-assets-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let created = run_cli(&[
        "workspace",
        "create-collection",
        "Asset test",
        root.to_str().unwrap(),
    ]);
    assert!(created.status.success());
    let file = root.join("collections/asset-test.pfox/request-files/orphan/payload.bin");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"local bytes").unwrap();

    let output = run_cli(&["workspace", "list-assets", root.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["schema_version"], 1);
    assert_eq!(
        report["assets"][0]["path"],
        "request-files/orphan/payload.bin"
    );
    assert_eq!(report["assets"][0]["status"], "available");
    assert_eq!(report["assets"][0]["usages"], serde_json::json!([]));
    assert!(!String::from_utf8_lossy(&output.stdout).contains(root.to_str().unwrap()));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_restore_asset_copies_a_selected_file_to_a_missing_reference() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-restore-assets-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let created = run_cli(&[
        "workspace",
        "create-collection",
        "Restore test",
        root.to_str().unwrap(),
    ]);
    assert!(created.status.success());
    let created_text = String::from_utf8(created.stdout).unwrap();
    let collection_id = created_text
        .split_once('(')
        .and_then(|(_, value)| value.split_once(')'))
        .map(|(id, _)| id)
        .unwrap();
    let collection = std::fs::read_dir(root.join("collections"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let request_path = collection.join("requests/upload.json");
    std::fs::create_dir_all(request_path.parent().unwrap()).unwrap();
    std::fs::write(
        request_path,
        serde_json::to_vec(&serde_json::json!({
            "kind": "request",
            "schema_version": 1,
            "id": "upload",
            "name": "Upload",
            "request": {
                "method": "POST",
                "url": "https://example.test/upload",
                "path_params": [],
                "query_params": [],
                "headers": [],
                "body": {
                    "kind": "binary_file",
                    "reference": {
                        "kind": "collection_asset",
                        "path": "request-files/upload/payload.bin"
                    },
                    "content_type": "application/octet-stream"
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let manifest_path = collection.join("collection.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["requests"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "upload",
            "name": "Upload",
            "method": "POST",
            "file": "requests/upload.json"
        }));
    manifest["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "kind": "request",
            "id": "upload"
        }));
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let source = root.join("source.bin");
    std::fs::write(&source, b"restored bytes").unwrap();

    let output = run_cli(&[
        "workspace",
        "restore-asset",
        collection_id,
        "request-files/upload/payload.bin",
        source.to_str().unwrap(),
        root.to_str().unwrap(),
    ]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read(collection.join("request-files/upload/payload.bin")).unwrap(),
        b"restored bytes"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_command_help_returns_usage_before_reading_arguments() {
    let home = std::env::temp_dir().join(format!(
        "pocketfox-cli-workspace-help-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let binary = env!("CARGO_BIN_EXE_pocketfox-cli");

    for (command, summary) in [
        ("list", "List workspace collections and requests"),
        ("create-collection", "Create a collection"),
    ] {
        let output = Command::new(binary)
            .env("HOME", &home)
            .args(["workspace", command, "--help"])
            .output()
            .unwrap();

        assert!(output.status.success(), "command: {command}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.contains(&format!("workspace {command} [ARGS]")));
        assert!(stdout.contains(summary));
        assert!(!home.join("PocketFox").exists());
    }

    let output = Command::new(binary)
        .env("HOME", &home)
        .args(["workspace", "run-request", "--help"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("--output <path|->"));
    assert!(stdout.contains("--events-jsonl <path|->"));

    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn workspace_rejects_commands_missing_from_the_versioned_catalog() {
    let output = run_cli(&["workspace", "run-unknown"]);

    assert!(!output.status.success());
    assert_eq!(
        String::from_utf8(output.stderr).unwrap().trim(),
        "unknown workspace command `run-unknown`"
    );
}

#[test]
fn workspace_validate_emits_versioned_json_for_valid_and_invalid_workspaces() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-cli-validate-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let created = run_cli(&[
        "workspace",
        "create-collection",
        "Validation",
        root.to_str().unwrap(),
    ]);
    assert!(created.status.success());

    let valid = run_cli(&["workspace", "validate", root.to_str().unwrap()]);
    assert!(valid.status.success());
    let valid_report: serde_json::Value = serde_json::from_slice(&valid.stdout).unwrap();
    assert_eq!(valid_report["schema_version"], 1);
    assert_eq!(valid_report["valid"], true);
    assert_eq!(valid_report["issues"], serde_json::json!([]));

    let invalid_root = root.join("invalid");
    std::fs::create_dir_all(&invalid_root).unwrap();
    std::fs::write(invalid_root.join("workspace.json"), "not json").unwrap();
    std::fs::write(invalid_root.join("collections.json"), "{}").unwrap();
    let invalid = run_cli(&["workspace", "validate", invalid_root.to_str().unwrap()]);
    assert!(!invalid.status.success());
    let invalid_report: serde_json::Value = serde_json::from_slice(&invalid.stdout).unwrap();
    assert_eq!(invalid_report["schema_version"], 1);
    assert_eq!(invalid_report["valid"], false);
    assert_eq!(invalid_report["issues"][0]["code"], "invalid_workspace");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn command_help_and_missing_arguments_return_success() {
    for (args, expected) in [
        (&[][..], "PocketFox local API client"),
        (&["script", "--help"][..], "script <file.js>"),
        (&["query", "--help"][..], "<jsonpath|xpath>"),
        (&["codegen", "--help"][..], "codegen <curl|rust-reqwest"),
        (&["get", "--help"][..], "<method> <url>"),
    ] {
        let output = run_cli(args);

        assert!(output.status.success(), "args: {args:?}");
        assert!(
            String::from_utf8(output.stdout).unwrap().contains(expected),
            "args: {args:?}"
        );
    }
}

#[test]
fn non_interactive_mode_returns_actionable_errors_for_missing_input() {
    for (args, expected) in [
        (&["--non-interactive"][..], "requires a command"),
        (
            &["script", "--non-interactive"][..],
            "requires a JavaScript file path",
        ),
        (&["query", "--non-interactive"][..], "requires a language"),
        (
            &["query", "jsonpath", "--non-interactive"][..],
            "requires an expression",
        ),
        (
            &["query", "jsonpath", "$.id", "--non-interactive"][..],
            "requires a response body file",
        ),
        (&["codegen", "--non-interactive"][..], "requires a target"),
        (
            &["completions", "--non-interactive"][..],
            "requires a shell name",
        ),
        (
            &["workspace", "--non-interactive"][..],
            "requires a command",
        ),
        (&["get", "--non-interactive"][..], "requires a URL"),
    ] {
        let output = run_cli(args);

        assert_eq!(output.status.code(), Some(2), "args: {args:?}");
        assert!(
            String::from_utf8(output.stderr).unwrap().contains(expected),
            "args: {args:?}"
        );
    }

    let help = run_cli(&["--non-interactive", "--help"]);
    assert!(help.status.success());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("--non-interactive")
    );

    let duplicate = run_cli(&["--non-interactive", "--non-interactive", "--help"]);
    assert_eq!(duplicate.status.code(), Some(2));
    assert!(
        String::from_utf8(duplicate.stderr)
            .unwrap()
            .contains("may be specified only once")
    );
}

#[test]
fn completion_scripts_are_available_for_supported_shells() {
    for shell in ["bash", "zsh", "fish"] {
        let output = run_cli(&["completions", shell]);

        assert!(output.status.success(), "shell: {shell}");
        let script = String::from_utf8(output.stdout).unwrap();
        assert!(script.contains("workspace"), "shell: {shell}");
        assert!(script.contains("run-collection"), "shell: {shell}");
        assert!(script.contains("non-interactive"), "shell: {shell}");
    }

    let unsupported = run_cli(&["completions", "powershell"]);
    assert!(!unsupported.status.success());
    assert!(
        String::from_utf8(unsupported.stderr)
            .unwrap()
            .contains("supported shells: bash, zsh, fish")
    );
}

#[test]
fn codegen_uses_shared_redacted_preview_and_reports_required_inputs() {
    let output = run_cli(&[
        "codegen",
        "curl",
        "GET",
        "https://example.test/items?token=query-secret",
        "--header",
        "Authorization: Bearer header-secret",
    ]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stdout.contains("Target: cURL command profile v1"));
    assert!(stdout.contains("%3CTOKEN%3E"));
    assert!(stdout.contains("<AUTHORIZATION>"));
    assert!(stderr.contains("Required input: TOKEN"));
    assert!(stderr.contains("Required input: AUTHORIZATION"));
    assert!(!stdout.contains("query-secret"));
    assert!(!stdout.contains("header-secret"));
    assert!(!stderr.contains("query-secret"));
    assert!(!stderr.contains("header-secret"));
}

#[test]
fn query_accepts_a_charset_override_for_response_body_files() {
    let path = std::env::temp_dir().join(format!(
        "pocketfox-query-charset-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::write(&path, b"{\"name\":\"caf\xe9\"}").unwrap();

    let output = run_cli(&[
        "query",
        "jsonpath",
        "$.name",
        path.to_str().unwrap(),
        "--charset",
        "windows-1252",
    ]);
    assert!(output.status.success());
    assert!(String::from_utf8(output.stdout).unwrap().contains("café"));

    let invalid = run_cli(&[
        "query",
        "jsonpath",
        "$.name",
        path.to_str().unwrap(),
        "--charset",
        "not-a-real-charset",
    ]);
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8(invalid.stderr)
            .unwrap()
            .contains("unsupported response charset")
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn query_jsonpath_prints_match_type_path_and_value() {
    let path = std::env::temp_dir().join(format!(
        "pocketfox-query-jsonpath-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::write(&path, r#"{"users":[{"name":"Ada"},{"name":"Lin"}]}"#).unwrap();

    let output = run_cli(&[
        "query",
        "jsonpath",
        "$.users[*].name",
        path.to_str().unwrap(),
    ]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("[string] $['users'][0]['name']"));
    assert!(stdout.contains("[string] $['users'][1]['name']"));
    assert!(stdout.contains("Ada"));
    assert!(stdout.contains("Lin"));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn codegen_selects_requested_target_profile() {
    let output = run_cli(&[
        "codegen",
        "python-requests",
        "GET",
        "https://example.test/health",
    ]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("Target: Python · requests 2.x"));
    assert!(stdout.contains("import requests"));
}
