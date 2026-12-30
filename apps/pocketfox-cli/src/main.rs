mod command_model;
mod exit_codes;
mod help;
mod iteration_data;
mod request_args;
mod response_query;
mod workspace_commands;

use exit_codes::{CliFailure, ExitCode};
use pocketfox_core::{
    Application, ApplicationError, CollectionDataRunResult, CollectionEnvironmentMatrixCellOutput,
    CollectionEnvironmentMatrixCellPlan, CollectionEnvironmentMatrixCellPlanKind,
    CollectionEnvironmentMatrixResult, CollectionRequestSelector, CollectionRunFailurePolicy,
    CollectionRunResult, CollectionRunStatus, EnvironmentProfile, HttpRequest, HttpResponse,
    HttpResponseStreamSummary, NameValue, RequestBodyDraft, RunReportPolicy,
    SavedEnvironmentProfile, ScriptExecutionResult, ScriptLimits, ScriptStage, VariableDefinition,
    VariableScope, VariableScopes, create_collection_data_run_plan_from_source,
    create_collection_environment_matrix_plan, create_collection_run_plan_with_workspace_root,
    default_workspace_path, execute_script, list_collection_environments,
    load_collection_environment, load_collection_request, load_collection_variable_values,
    load_inherited_script_plan, load_workspace_variable_values, open_workspace,
    preflight_collection_data_run_warnings, preflight_collection_environment_matrix_warnings,
    preflight_collection_run_plan, prepare_http_request_with_variables,
    run_collection_data_plan_with_script_limits,
    run_collection_environment_matrix_plan_with_script_limits,
    run_collection_plan_with_script_limits, select_collection_data_run_rows,
    select_collection_requests,
};
use std::{
    collections::BTreeMap,
    fs,
    future::Future,
    path::{Path, PathBuf},
    time::Duration,
};
use workspace_commands::run_workspace;

#[tokio::main]
async fn main() {
    match run().await {
        Ok(()) => {}
        Err(error) if error.downcast_ref::<RequestCancelled>().is_some() => {
            eprintln!("request canceled");
            std::process::exit(exit_codes::ExitCode::Cancelled as i32);
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(process_exit_code(error.as_ref()));
        }
    }
}

fn process_exit_code(error: &(dyn std::error::Error + 'static)) -> i32 {
    if error.downcast_ref::<RequestCancelled>().is_some() {
        exit_codes::ExitCode::Cancelled as i32
    } else {
        exit_codes::classify(error) as i32
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut raw_args = std::env::args().skip(1).collect::<Vec<_>>();
    let non_interactive_count = raw_args
        .iter()
        .filter(|argument| argument.as_str() == "--non-interactive")
        .count();
    if non_interactive_count > 1 {
        return Err(CliFailure::new(
            ExitCode::InvalidInput,
            "--non-interactive may be specified only once",
        )
        .into());
    }
    let non_interactive = non_interactive_count == 1;
    if non_interactive {
        raw_args.retain(|argument| argument != "--non-interactive");
    }
    let mut args = raw_args.into_iter().peekable();
    let Some(method) = args.next() else {
        if non_interactive {
            return Err(CliFailure::new(
                ExitCode::InvalidInput,
                "--non-interactive requires a command; run `pocketfox-cli --help` to choose one",
            )
            .into());
        }
        print!("{}", help::general());
        return Ok(());
    };
    if help::is_help_argument(&method) {
        print!("{}", help::general());
        return Ok(());
    }
    if method.eq_ignore_ascii_case("script") {
        let Some(source_path) = args.next() else {
            if non_interactive {
                return Err(CliFailure::new(
                    ExitCode::InvalidInput,
                    "script requires a JavaScript file path in non-interactive mode",
                )
                .into());
            }
            println!("{}", help::SCRIPT);
            return Ok(());
        };
        if help::is_help_argument(&source_path) {
            println!("{}", help::SCRIPT);
            return Ok(());
        }
        return run_script(&source_path);
    }
    if method.eq_ignore_ascii_case("query") {
        return response_query::run(args, non_interactive);
    }
    if method.eq_ignore_ascii_case("codegen") {
        return run_code_generation(args, non_interactive);
    }
    if method.eq_ignore_ascii_case("completions") {
        let Some(shell) = args.next() else {
            if non_interactive {
                return Err(CliFailure::new(
                    ExitCode::InvalidInput,
                    "completions requires a shell name: bash, zsh, or fish",
                )
                .into());
            }
            println!("{}", help::completion_usage());
            return Ok(());
        };
        if help::is_help_argument(&shell) {
            println!("{}", help::completion_usage());
            return Ok(());
        }
        print!("{}", help::completion(&shell)?);
        return Ok(());
    }
    if method.eq_ignore_ascii_case("workspace") {
        let Some(action) = args.next() else {
            if non_interactive {
                return Err(CliFailure::new(
                    ExitCode::InvalidInput,
                    "workspace requires a command; run `pocketfox-cli workspace --help` to list commands",
                )
                .into());
            }
            print!("{}", help::workspace());
            return Ok(());
        };
        if help::is_help_argument(&action) {
            print!("{}", help::workspace());
            return Ok(());
        }
        if !command_model::is_workspace_command(&action) {
            return Err(format!("unknown workspace command `{action}`").into());
        }
        if args
            .peek()
            .is_some_and(|argument| help::is_help_argument(argument))
        {
            print!("{}", help::workspace_command(&action));
            return Ok(());
        }
        if action.eq_ignore_ascii_case("run-request") {
            return run_saved_request(args).await;
        }
        if action.eq_ignore_ascii_case("run-collection") {
            return run_saved_collection(args).await;
        }
        return run_workspace(&action, args);
    }
    let Some(url) = args.next() else {
        if non_interactive {
            return Err(CliFailure::new(
                ExitCode::InvalidInput,
                "HTTP request requires a URL in non-interactive mode",
            )
            .into());
        }
        println!("{}", help::REQUEST);
        return Ok(());
    };
    if help::is_help_argument(&url) {
        println!("{}", help::REQUEST);
        return Ok(());
    }
    let parsed = request_args::parse_request_args(method, url, args)
        .map_err(|error| CliFailure::new(ExitCode::InvalidInput, error))?;
    let output_path = parsed.output_path.clone();
    let show_request_headers = parsed.show_request_headers;
    let request = prepare_transient_http_request(parsed).map_err(CliFailure::preparation)?;

    let application = Application::new()?;
    if let Some(path) = output_path {
        if path == Path::new("-") {
            let response =
                execute_or_cancel(application.execute_http(request), interrupt_signal()).await?;
            for warning in &response.warnings {
                eprintln!("warning: {warning}");
            }
            return write_response_body_raw(&response.body);
        }
        let response = execute_http_to_output(&application, request, &path).await?;
        for warning in &response.warnings {
            eprintln!("warning: {warning}");
        }
        println!(
            "{} {} {} · {} ms · headers {:.0} ms · body {:.0} ms",
            response.version,
            response.status,
            response.reason.as_deref().unwrap_or_default(),
            response.elapsed.as_millis(),
            response.timing.response_headers.as_secs_f64() * 1000.0,
            response.timing.body_download.as_secs_f64() * 1000.0,
        );
        print_redirect_diagnostics(&response.final_url, &response.redirect_chain);
        if show_request_headers {
            print_request_headers(&response.request_headers);
        }
        for header in response.headers {
            println!(
                "{}: {}",
                header.name,
                String::from_utf8_lossy(&header.value)
            );
        }
        println!(
            "\nResponse body saved to {} ({} bytes)",
            path.display(),
            response.body_bytes_written
        );
        return Ok(());
    }
    let response = execute_or_cancel(application.execute_http(request), interrupt_signal()).await?;
    for warning in &response.warnings {
        eprintln!("warning: {warning}");
    }
    println!(
        "{} {} {} · {} ms · headers {:.0} ms · body {:.0} ms",
        response.version,
        response.status,
        response.reason.as_deref().unwrap_or_default(),
        response.elapsed.as_millis(),
        response.timing.response_headers.as_secs_f64() * 1000.0,
        response.timing.body_download.as_secs_f64() * 1000.0,
    );
    print_redirect_diagnostics(&response.final_url, &response.redirect_chain);
    if show_request_headers {
        print_request_headers(&response.request_headers);
    }
    for header in &response.headers {
        println!(
            "{}: {}",
            header.name,
            String::from_utf8_lossy(&header.value)
        );
    }
    println!();
    print!("{}", String::from_utf8_lossy(&response.body.read_all()?));
    Ok(())
}

async fn execute_http_to_output(
    application: &Application,
    request: HttpRequest,
    path: &std::path::Path,
) -> Result<HttpResponseStreamSummary, Box<dyn std::error::Error>> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    let result = execute_or_cancel(
        application.execute_http_to_writer(request, &mut file),
        interrupt_signal(),
    )
    .await;
    let response = match result {
        Ok(response) => response,
        Err(error) => {
            drop(file);
            let _ = fs::remove_file(path);
            return Err(error);
        }
    };
    if let Err(error) = file.sync_all() {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error.into());
    }
    Ok(response)
}

fn prepare_transient_http_request(
    parsed: request_args::ParsedRequestArgs,
) -> Result<pocketfox_core::HttpRequest, String> {
    Ok(prepare_transient_request_preview(parsed)?.request)
}

fn prepare_transient_request_preview(
    mut parsed: request_args::ParsedRequestArgs,
) -> Result<pocketfox_core::PreparedHttpRequest, String> {
    let transport = std::mem::take(&mut parsed.transport);
    if let Some(path) = parsed.body_file_path {
        let content_type = match &parsed.draft.body {
            RequestBodyDraft::Raw { content_type, .. } => content_type.clone(),
            _ => unreachable!("--body-file always creates a raw body draft"),
        };
        let bytes = if path == Path::new("-") {
            use std::io::Read;
            let mut bytes = Vec::new();
            std::io::stdin()
                .read_to_end(&mut bytes)
                .map_err(|error| format!("could not read request body from stdin: {error}"))?;
            bytes
        } else {
            fs::read(&path)
                .map_err(|error| format!("could not read body file {}: {error}", path.display()))?
        };
        parsed.draft.body = RequestBodyDraft::Raw {
            bytes,
            content_type,
        };
    }
    let mut prepared = prepare_http_request_with_variables(parsed.draft, &parsed.variable_scopes)?;
    report_prepared_request_warnings(&prepared);
    if let Some(timeout) = parsed.timeout {
        prepared.request.timeout = timeout;
    }
    transport.apply(&mut prepared.request);
    Ok(prepared)
}

fn run_code_generation(
    mut args: impl Iterator<Item = String>,
    non_interactive: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(target) = args.next() else {
        if non_interactive {
            return Err(CliFailure::new(
                ExitCode::InvalidInput,
                "codegen requires a target and request method/URL in non-interactive mode",
            )
            .into());
        }
        println!("{}", help::CODEGEN);
        return Ok(());
    };
    if help::is_help_argument(&target) {
        println!("{}", help::CODEGEN);
        return Ok(());
    }
    let target = target.parse::<pocketfox_core::CodeTarget>()?;
    let Some(method) = args.next() else {
        if non_interactive {
            return Err(CliFailure::new(
                ExitCode::InvalidInput,
                "codegen requires a request method and URL in non-interactive mode",
            )
            .into());
        }
        println!("{}", help::CODEGEN);
        return Ok(());
    };
    let Some(url) = args.next() else {
        if non_interactive {
            return Err(CliFailure::new(
                ExitCode::InvalidInput,
                "codegen requires a request URL in non-interactive mode",
            )
            .into());
        }
        println!("{}", help::CODEGEN);
        return Ok(());
    };
    let parsed = request_args::parse_request_args(method, url, args)
        .map_err(|error| CliFailure::new(ExitCode::InvalidInput, error))?;
    let prepared = prepare_transient_request_preview(parsed).map_err(CliFailure::preparation)?;
    let preview = pocketfox_core::RequestPreview::from_prepared(&prepared);
    let generated = pocketfox_core::generate_request_code(&preview, target);
    let comment = if matches!(
        target,
        pocketfox_core::CodeTarget::Curl | pocketfox_core::CodeTarget::PythonRequests
    ) {
        "#"
    } else {
        "//"
    };
    println!(
        "{comment} Target: {}\n{}",
        generated.profile, generated.code
    );
    for input in generated.required_inputs {
        eprintln!("Required input: {input}");
    }
    for warning in generated.warnings {
        eprintln!("Warning: {warning}");
    }
    Ok(())
}

#[cfg(test)]
mod request_body_file_tests {
    use super::prepare_transient_http_request;
    use crate::request_args::parse_request_args;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn transient_request_body_file_keeps_exact_bytes() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("pocketfox-body-{unique}.bin"));
        let bytes = [0x00, 0x41, 0xff, 0x0a];
        fs::write(&path, bytes).unwrap();
        let parsed = parse_request_args(
            "POST".into(),
            "https://example.test".into(),
            [
                "--body-file".into(),
                path.to_string_lossy().into_owned(),
                "--content-type".into(),
                "application/octet-stream".into(),
            ]
            .into_iter(),
        )
        .unwrap();
        let request = prepare_transient_http_request(parsed).unwrap();
        assert_eq!(request.body.map(|body| body.0), Some(bytes.to_vec()));
        assert!(
            request
                .headers
                .iter()
                .any(|header| header.name.eq_ignore_ascii_case("content-type")
                    && header.value == b"application/octet-stream")
        );
        fs::remove_file(path).unwrap();
    }
}

fn report_response_example_secret_findings(
    draft: &pocketfox_core::ResponseExampleDraft,
    request: &HttpRequest,
    response: &HttpResponse,
    strict: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let findings =
        pocketfox_core::scan_response_example_secret_leaks(draft, request, response, &[])?;
    if findings.is_empty() {
        return Ok(());
    }
    let locations = findings
        .iter()
        .map(|finding| {
            format!(
                "{} {} bytes {}–{}",
                finding.rule_id, finding.path, finding.start, finding.end
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    if strict {
        return Err(
            format!("strict write blocked by possible secret findings: {locations}").into(),
        );
    }
    eprintln!("warning: possible secret findings in response example: {locations}");
    Ok(())
}

async fn run_saved_request(
    args: impl Iterator<Item = String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut args = args.collect::<Vec<_>>().into_iter();
    let collection_id = args.next().ok_or(
        "usage: pocketfox-cli workspace run-request <collection-id> <request-id> [workspace-path] [--environment <id|name|path>] [--path-var name=value] [--env-var name=value] [--global-var name=value] [--insecure] [--show-request-headers] [--save-example <name>|--update-example <id> --confirm-response-body-secrets] [--strict-write] [--example-name text] [--example-description text] [--example-variant success|error] [--example-default] [--events-stderr] [--events-jsonl path]",
    )?;
    let request_id = args.next().ok_or(
        "usage: pocketfox-cli workspace run-request <collection-id> <request-id> [workspace-path] [--environment <id|name|path>] [--path-var name=value] [--env-var name=value] [--global-var name=value] [--insecure] [--show-request-headers] [--save-example <name>|--update-example <id> --confirm-response-body-secrets] [--strict-write] [--example-name text] [--example-description text] [--example-variant success|error] [--example-default] [--events-stderr] [--events-jsonl path]",
    )?;
    let mut options = args.collect::<Vec<_>>();
    let show_request_headers = take_flag(&mut options, "--show-request-headers")?;
    let output_path = take_option_value(&mut options, "--output")?.map(PathBuf::from);
    let example_name = take_option_value(&mut options, "--save-example")?;
    let update_example_id = take_option_value(&mut options, "--update-example")?;
    let update_example_name = take_option_value(&mut options, "--example-name")?;
    let example_description = take_option_value(&mut options, "--example-description")?;
    let example_variant = take_option_value(&mut options, "--example-variant")?;
    let make_example_default = take_flag(&mut options, "--example-default")?;
    let strict_example_write = take_flag(&mut options, "--strict-write")?;
    let acknowledge_response_body_secrets =
        take_flag(&mut options, "--confirm-response-body-secrets")?;
    if example_name.is_some() && update_example_id.is_some() {
        return Err("use either --save-example or --update-example, not both".into());
    }
    let has_example_action = example_name.is_some() || update_example_id.is_some();
    if has_example_action != acknowledge_response_body_secrets {
        return Err(
            "--save-example or --update-example must be used with --confirm-response-body-secrets"
                .into(),
        );
    }
    if strict_example_write && !has_example_action {
        return Err("--strict-write requires --save-example or --update-example".into());
    }
    if !has_example_action
        && (update_example_name.is_some()
            || example_description.is_some()
            || example_variant.is_some()
            || make_example_default)
    {
        return Err("example options require --save-example or --update-example".into());
    }
    if update_example_id.is_none() && update_example_name.is_some() {
        return Err("--example-name requires --update-example <id>".into());
    }
    let variant_override = match example_variant.as_deref() {
        Some("success") => Some(pocketfox_core::ResponseExampleVariant::Success),
        Some("error") => Some(pocketfox_core::ResponseExampleVariant::Error),
        Some(_) => return Err("--example-variant must be `success` or `error`".into()),
        None => None,
    };
    let events_path = take_option_value(&mut options, "--events-jsonl")?.map(PathBuf::from);
    let events_stderr = take_flag(&mut options, "--events-stderr")?;
    let events_stdout = events_path.as_deref() == Some(Path::new("-"));
    if events_stdout && output_path.is_some() {
        return Err("--events-jsonl - cannot be combined with --output".into());
    }
    let script_limits = take_script_limits(&mut options)?;
    let cookie_domains = take_repeated_option_values(&mut options, "--allow-cookie-domain")?;
    let SavedRequestOptions {
        workspace_path,
        environment_id,
        mut scopes,
        transport,
        path_parameters,
    } = parse_saved_request_options(options.into_iter())
        .map_err(|error| CliFailure::new(ExitCode::InvalidInput, error))?;
    let root = workspace_path
        .or_else(default_workspace_path)
        .ok_or("home directory is unavailable")?;
    let workspace = open_workspace(root)?;
    let collection = workspace
        .collections
        .iter()
        .find(|collection| collection.id == collection_id)
        .ok_or_else(|| format!("collection `{collection_id}` is not in this workspace"))?;
    apply_persisted_variable_values(
        &mut scopes,
        load_workspace_variable_values(&workspace.root)?.variables,
        VariableScope::Workspace,
        "workspace",
    );
    apply_persisted_variable_values(
        &mut scopes,
        load_collection_variable_values(&collection.path)?.variables,
        VariableScope::Collection,
        &format!("collection {}", collection.name),
    );
    if let Some(environment_id) = &environment_id {
        let environment = load_selected_environment(&collection.path, environment_id)?;
        apply_environment_profile(&mut scopes, &environment.profile);
    }
    let mut saved = load_collection_request(&collection.path, &request_id)?;
    apply_saved_path_parameter_overrides(&mut saved, &path_parameters)?;
    let mut script_plan = load_inherited_script_plan(&collection.path, &request_id)?;
    script_plan.append(
        "request",
        &saved.name,
        saved.pre_request_script.clone(),
        saved.post_response_script.clone(),
    );
    let pre_request_script = script_plan.pre_request_source();
    let post_response_script = script_plan.post_response_source();
    let prepared = match saved.prepare_http_request_with_file_context(
        &scopes,
        &workspace.root,
        &collection.path,
    ) {
        Ok(prepared) => prepared,
        Err(error) => {
            record_validation_history_warning(
                &workspace.root,
                &collection.id,
                &saved.id,
                saved.record_history,
                environment_id.as_deref(),
            );
            return Err(Box::new(CliFailure::preparation(error)));
        }
    };
    report_prepared_request_warnings(&prepared);
    if prepared.body_validation_warning.is_some() {
        record_validation_history_warning(
            &workspace.root,
            &collection.id,
            &saved.id,
            saved.record_history,
            environment_id.as_deref(),
        );
        return Err(Box::new(CliFailure::new(
            ExitCode::InvalidInput,
            "saved request has invalid JSON; CLI will not execute it silently",
        )));
    }
    let mut request = prepared.request;
    transport.apply(&mut request);
    let application = Application::new()?;
    for domain in &cookie_domains {
        application.allow_cookie_script_domain(domain).await?;
    }
    let mut event_file = events_path
        .filter(|path| path != Path::new("-"))
        .map(|path| create_network_event_file(&path))
        .transpose()?;
    let (event_sender, mut event_receiver) = tokio::sync::mpsc::unbounded_channel();
    let history_event_sender = event_sender.clone();
    let mut execution_future = Box::pin(
        application.execute_http_with_variable_scopes_and_events_in_session(
            request,
            &pre_request_script,
            &post_response_script,
            scopes,
            script_limits,
            Some(event_sender),
        ),
    );
    let interrupt = interrupt_signal();
    tokio::pin!(interrupt);
    let execution = loop {
        tokio::select! {
            execution = &mut execution_future => break execution,
            event = event_receiver.recv() => {
                if let Some(event) = event {
                    emit_network_event(&event, events_stderr, events_stdout, event_file.as_mut())?;
                }
            }
            interrupt = &mut interrupt => {
                interrupt?;
                return Err(Box::new(RequestCancelled));
            }
        }
    };
    while let Ok(event) = event_receiver.try_recv() {
        emit_network_event(&event, events_stderr, events_stdout, event_file.as_mut())?;
    }
    if let Err(error) = pocketfox_core::record_saved_request_execution_history_with_events(
        &workspace.root,
        &collection.id,
        &saved.id,
        saved.record_history,
        pocketfox_core::execution_history_summary(&execution, environment_id.as_deref()),
        Some(&history_event_sender),
    ) {
        eprintln!("warning: execution history was not saved: {error}");
    }
    while let Ok(event) = event_receiver.try_recv() {
        emit_network_event(&event, events_stderr, events_stdout, event_file.as_mut())?;
    }
    let raw_output = output_path.is_some() || events_stdout;
    let failed_pre_tests =
        print_script_result("Pre-request", execution.pre_request.as_ref(), raw_output);
    let failed_post_tests = print_script_result(
        "Post-response",
        execution.post_response.as_ref(),
        raw_output,
    );
    let failed_tests = failed_pre_tests || failed_post_tests;
    let script_error = execution.script_error.as_ref().map(|error| {
        let stage = match error.stage {
            ScriptStage::PreRequest => "pre-request",
            ScriptStage::PostResponse => "post-response",
        };
        format!("{stage} script failed: {}", error.error)
    });
    let response = execution
        .response
        .clone()
        .map_err(|error| error.to_owned())?;
    let is_graphql_request = matches!(
        &saved.body,
        pocketfox_core::SavedRequestBody::Graphql { .. }
    );
    if let Some(name) = example_name {
        if let Some(warning) = pocketfox_core::response_example_size_warning(
            &workspace.root,
            &saved.id,
            &saved.name,
            response.body.len() as u64,
        )? {
            eprintln!("warning: {warning}");
        }
        let draft = pocketfox_core::ResponseExampleDraft {
            name,
            description: example_description.unwrap_or_default(),
            tags: Vec::new(),
            variant: variant_override.unwrap_or(pocketfox_core::ResponseExampleVariant::Success),
            environment_id: environment_id.clone(),
            make_default: make_example_default,
            acknowledge_response_body_secrets,
        };
        report_response_example_secret_findings(
            &draft,
            &execution.request,
            &response,
            strict_example_write,
        )?;
        let example = pocketfox_core::save_response_example(
            &collection.path,
            &saved.id,
            &draft,
            &execution.request,
            &response,
        )?;
        eprintln!("Saved response example `{}` ({})", example.name, example.id);
    } else if let Some(example_id) = update_example_id {
        if let Some(warning) = pocketfox_core::response_example_size_warning(
            &workspace.root,
            &saved.id,
            &saved.name,
            response.body.len() as u64,
        )? {
            eprintln!("warning: {warning}");
        }
        let existing =
            pocketfox_core::load_response_example(&collection.path, &saved.id, &example_id)?;
        let draft = pocketfox_core::ResponseExampleDraft {
            name: update_example_name.unwrap_or(existing.name),
            description: example_description.unwrap_or(existing.description),
            tags: existing.tags.clone(),
            variant: variant_override.unwrap_or(existing.variant),
            environment_id: environment_id.or(existing.environment_id),
            make_default: make_example_default || existing.is_default,
            acknowledge_response_body_secrets,
        };
        report_response_example_secret_findings(
            &draft,
            &execution.request,
            &response,
            strict_example_write,
        )?;
        let example = pocketfox_core::update_response_example(
            &collection.path,
            &saved.id,
            &example_id,
            &draft,
            &execution.request,
            &response,
        )?;
        eprintln!(
            "Updated response example `{}` ({})",
            example.name, example.id
        );
    }
    if output_path.is_some() || events_stdout {
        for warning in &response.warnings {
            eprintln!("warning: {warning}");
        }
    }
    if let Some(path) = output_path {
        if path == Path::new("-") {
            write_response_body_raw(&response.body)?;
        } else {
            write_response_body_file(&path, &response.body)?;
        }
    } else if !events_stdout {
        print_response(&response, show_request_headers);
    }
    if is_graphql_request {
        print_graphql_response_errors(&response.body.read_all()?, raw_output);
    }
    if let Some(error) = script_error {
        return Err(error.into());
    }
    if failed_tests {
        return Err(Box::new(CliFailure::new(
            ExitCode::FailedAssertions,
            "one or more script tests failed",
        )));
    }
    Ok(())
}

fn record_validation_history_warning(
    workspace_root: &Path,
    collection_id: &str,
    request_id: &str,
    record_history: bool,
    environment_id: Option<&str>,
) {
    if let Err(error) = pocketfox_core::record_saved_request_validation_error(
        workspace_root,
        collection_id,
        request_id,
        record_history,
        environment_id,
    ) {
        eprintln!("warning: validation failure was not saved to history: {error}");
    }
}

async fn run_saved_collection(
    args: impl Iterator<Item = String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut args = args.collect::<Vec<_>>().into_iter();
    let collection_id = args.next().ok_or(
        "usage: pocketfox-cli workspace run-collection <collection-id> [workspace-path] [--request <id> ...] [--request-path <collection-relative-path> ...] [--tag <tag> ...] [--folder <id>] [--preview-selection] [run options]",
    )?;
    let mut options = args.collect::<Vec<_>>();
    let script_limits = take_script_limits(&mut options)?;
    let data_input = iteration_data::take_input(&mut options)?;
    let selected_iterations = iteration_data::take_iteration_selection(&mut options)?;
    if selected_iterations.is_some() && data_input.is_none() {
        return Err("--iteration requires --data-file".into());
    }
    let report_json = take_option_value(&mut options, "--report-json")?;
    let report_jsonl = take_option_value(&mut options, "--report-jsonl")?;
    let report_jsonl_stdout = report_jsonl.as_deref() == Some("-");
    let report_junit = take_option_value(&mut options, "--report-junit")?;
    let report_html = take_option_value(&mut options, "--report-html")?;
    let include_request_body = take_flag(&mut options, "--report-include-request-body")?;
    let include_response_body = take_flag(&mut options, "--report-include-response-body")?;
    let include_headers = take_flag(&mut options, "--report-include-headers")?;
    let excluded_headers = take_repeated_option_values(&mut options, "--report-exclude-header")?;
    let include_variables = take_flag(&mut options, "--report-include-variables")?;
    let reveal_sensitive = take_flag(&mut options, "--report-reveal-sensitive")?;
    let report_policy = RunReportPolicy {
        include_request_body,
        include_response_body,
        include_headers,
        excluded_headers,
        include_variables,
        reveal_sensitive,
    };
    report_policy.validate()?;
    let large_file_preflight_json = take_flag(&mut options, "--large-file-preflight-json")?;
    if [
        report_json.is_some(),
        report_jsonl.is_some(),
        report_junit.is_some(),
        report_html.is_some(),
    ]
    .into_iter()
    .filter(|provided| *provided)
    .count()
        > 1
    {
        return Err("choose only one report format option".into());
    }
    if large_file_preflight_json
        && [
            report_json.is_some(),
            report_jsonl.is_some(),
            report_junit.is_some(),
            report_html.is_some(),
        ]
        .into_iter()
        .any(|provided| provided)
    {
        return Err(
            "--large-file-preflight-json cannot be combined with run report options".into(),
        );
    }
    let report_selected = [
        report_json.is_some(),
        report_jsonl.is_some(),
        report_junit.is_some(),
        report_html.is_some(),
    ]
    .into_iter()
    .any(|provided| provided);
    let report_policy_requested = report_policy.includes_sensitive_data() || reveal_sensitive;
    if report_policy_requested && !report_selected {
        return Err("report data options require a --report-* output option".into());
    }
    if !report_policy.excluded_headers.is_empty() && !include_headers {
        return Err("--report-exclude-header requires --report-include-headers".into());
    }
    if report_policy.includes_sensitive_data() {
        eprintln!(
            "WARNING: the report will include selected request/response data and may contain secrets"
        );
    }
    let workspace_path = if options
        .first()
        .is_some_and(|argument| !argument.starts_with("--"))
    {
        Some(PathBuf::from(options.remove(0)))
    } else {
        None
    };
    let mut request_ids = Vec::new();
    let mut request_paths = Vec::new();
    let mut request_tags = Vec::new();
    let mut folder_id = None;
    let mut runner_options = Vec::new();
    let mut preview_selection = false;
    let mut failure_policy = CollectionRunFailurePolicy::FailFast;
    let mut index = 0;
    while index < options.len() {
        match options[index].as_str() {
            "--request" => {
                let id = options
                    .get(index + 1)
                    .ok_or("--request requires a request ID")?;
                request_ids.push(id.clone());
                index += 2;
            }
            "--request-path" => {
                let path = options
                    .get(index + 1)
                    .ok_or("--request-path requires a collection-relative path")?;
                request_paths.push(path.clone());
                index += 2;
            }
            "--tag" => {
                let tag = options
                    .get(index + 1)
                    .ok_or("--tag requires a request tag")?;
                request_tags.push(tag.clone());
                index += 2;
            }
            "--preview-selection" => {
                if preview_selection {
                    return Err("--preview-selection may be provided only once".into());
                }
                preview_selection = true;
                index += 1;
            }
            "--folder" => {
                let id = options
                    .get(index + 1)
                    .ok_or("--folder requires a folder ID")?;
                if folder_id.replace(id.clone()).is_some() {
                    return Err("--folder may be provided only once".into());
                }
                index += 2;
            }
            "--on-error" => {
                failure_policy = match options.get(index + 1).map(String::as_str) {
                    Some("fail-fast") => CollectionRunFailurePolicy::FailFast,
                    Some("continue") => CollectionRunFailurePolicy::ContinueOnError,
                    Some(value) => {
                        return Err(format!("unsupported --on-error policy `{value}`").into());
                    }
                    None => return Err("--on-error requires fail-fast or continue".into()),
                };
                index += 2;
            }
            _ => {
                runner_options.push(options[index].clone());
                index += 1;
            }
        }
    }
    if folder_id.is_some()
        && (!request_ids.is_empty() || !request_paths.is_empty() || !request_tags.is_empty())
    {
        return Err("--folder cannot be combined with request selectors".into());
    }
    if preview_selection && !runner_options.is_empty() {
        return Err("--preview-selection cannot be combined with run options".into());
    }
    if preview_selection && data_input.is_some() {
        return Err("--preview-selection cannot be combined with data-run options".into());
    }
    let cookie_domains = take_repeated_option_values(&mut runner_options, "--allow-cookie-domain")?;
    let mut environment_selectors =
        take_repeated_option_values(&mut runner_options, "--environment")?;
    let SavedRequestOptions {
        workspace_path: parsed_workspace_path,
        environment_id,
        mut scopes,
        transport,
        path_parameters,
    } = parse_saved_request_options(runner_options.into_iter())
        .map_err(|error| CliFailure::new(ExitCode::InvalidInput, error))?;
    if let Some(environment_id) = environment_id {
        environment_selectors.push(environment_id);
    }
    let root = workspace_path
        .or(parsed_workspace_path)
        .or_else(default_workspace_path)
        .ok_or("home directory is unavailable")?;
    let workspace = open_workspace(&root)?;
    let collection = workspace
        .collections
        .iter()
        .find(|collection| collection.id == collection_id)
        .ok_or_else(|| format!("collection `{collection_id}` is not in this workspace"))?;
    apply_persisted_variable_values(
        &mut scopes,
        load_workspace_variable_values(&workspace.root)?.variables,
        VariableScope::Workspace,
        "workspace",
    );
    apply_persisted_variable_values(
        &mut scopes,
        load_collection_variable_values(&collection.path)?.variables,
        VariableScope::Collection,
        &format!("collection {}", collection.name),
    );
    let selected_folder_id = folder_id.clone();
    let selected_requests = select_collection_requests(
        &collection.path,
        &collection.items,
        &CollectionRequestSelector {
            request_ids,
            relative_paths: request_paths,
            tags: request_tags,
            folder_id,
        },
    )?;
    if selected_requests.is_empty() {
        if let Some(folder_id) = selected_folder_id {
            return Err(format!("folder `{folder_id}` contains no saved requests").into());
        }
        return Err("request selection is empty".into());
    }
    if preview_selection {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "schema_version": 1,
                "collection_id": collection.id,
                "requests": selected_requests,
            }))?
        );
        return Ok(());
    }
    let request_ids = selected_requests
        .into_iter()
        .map(|request| request.id)
        .collect::<Vec<_>>();
    let mut environments = environment_selectors
        .iter()
        .map(|selector| load_selected_environment(&collection.path, selector))
        .collect::<Result<Vec<_>, _>>()?;
    let mut unique_environment_ids = std::collections::BTreeSet::new();
    for environment in &environments {
        if !unique_environment_ids.insert(environment.profile.id.as_str()) {
            return Err(format!(
                "environment `{}` was selected more than once",
                environment.profile.name
            )
            .into());
        }
    }
    if environments.len() > 1 {
        let rows = data_input
            .as_ref()
            .map(iteration_data::load_source)
            .transpose()?;
        let row_count = rows.as_ref().map(|source| source.row_count());
        let application = Application::new()?;
        for domain in &cookie_domains {
            application.allow_cookie_script_domain(domain).await?;
        }
        let mut cells = Vec::with_capacity(environments.len());
        for environment in environments.drain(..) {
            let mut environment_scopes = scopes.clone();
            apply_environment_profile(&mut environment_scopes, &environment.profile);
            let plan = create_collection_run_plan_with_workspace_root(
                &workspace.root,
                &collection.path,
                &collection.id,
                &request_ids,
                failure_policy,
                Some(environment.profile.id.clone()),
                environment_scopes,
            )?;
            let plan = plan.with_path_parameter_overrides(&path_parameters);
            let plan = if let Some(verify) = transport.tls_verification_override() {
                plan.with_tls_certificate_verification(verify)
            } else {
                plan
            };
            let matrix_plan = if let Some(rows) = &rows {
                let mut data_plan =
                    create_collection_data_run_plan_from_source(plan, rows.clone())?;
                if let Some(selected) = &selected_iterations {
                    data_plan = select_collection_data_run_rows(&data_plan, selected)?;
                }
                CollectionEnvironmentMatrixCellPlanKind::Data(data_plan)
            } else {
                CollectionEnvironmentMatrixCellPlanKind::Single(plan)
            };
            cells.push(CollectionEnvironmentMatrixCellPlan {
                environment_id: Some(environment.profile.id.clone()),
                environment_name: environment.profile.name.clone(),
                plan: matrix_plan,
            });
        }
        let matrix = create_collection_environment_matrix_plan(cells, failure_policy)?;
        let warnings = preflight_collection_environment_matrix_warnings(&matrix, &workspace.root);
        if large_file_preflight_json {
            print_large_file_preflight_json(&warnings)?;
            return Ok(());
        }
        for warning in warnings {
            eprintln!("warning: {}", warning.message());
        }
        eprintln!(
            "Running {} requests from {} in {} environments{} ({:?})",
            request_ids.len(),
            collection.name,
            matrix.cells().len(),
            row_count.map_or_else(String::new, |count| format!(
                " over {} of {} data rows",
                match &matrix.cells()[0].plan {
                    CollectionEnvironmentMatrixCellPlanKind::Data(plan) =>
                        plan.selected_row_count(),
                    CollectionEnvironmentMatrixCellPlanKind::Single(_) => count,
                },
                count
            )),
            failure_policy
        );
        let result = run_collection_environment_matrix_plan_with_script_limits(
            &application,
            &workspace.root,
            &matrix,
            script_limits.clone(),
            async {
                let _ = interrupt_signal().await;
            },
        )
        .await;
        if !report_jsonl_stdout {
            for cell in &result.cells {
                match &cell.result {
                    CollectionEnvironmentMatrixCellOutput::Single(run) => {
                        println!("Environment {} · {:?}", cell.environment_name, run.status);
                        print_collection_run_result(run, None);
                    }
                    CollectionEnvironmentMatrixCellOutput::Data(run) => {
                        println!("Environment {} · {:?}", cell.environment_name, run.status);
                        print_collection_data_run_result(run);
                    }
                }
            }
        }
        for issue in &result.preflight_issues {
            eprintln!(
                "preflight [{}] {} · {}: {}",
                issue.environment_name,
                issue.iteration_index.map_or_else(
                    || "request".to_owned(),
                    |index| format!("iteration {index}")
                ),
                issue.issue.request_name,
                issue.issue.message
            );
            print_partial_request_plan(issue.issue.partial_request.as_ref());
        }
        if let Some(path) = report_json {
            write_new_output_file(
                Path::new(&path),
                pocketfox_core::collection_environment_matrix_json_report_with_policy(
                    &result,
                    &report_policy,
                )?
                .as_bytes(),
            )?;
            eprintln!("wrote environment-matrix JSON report to {path}");
        }
        if let Some(path) = report_jsonl {
            write_report_output(
                &path,
                pocketfox_core::collection_environment_matrix_jsonl_report_with_policy(
                    &result,
                    &report_policy,
                )?
                .as_bytes(),
            )?;
            if path != "-" {
                eprintln!("wrote environment-matrix JSONL report to {path}");
            }
        }
        if let Some(path) = report_junit {
            write_new_output_file(
                Path::new(&path),
                pocketfox_core::collection_environment_matrix_junit_report_with_policy(
                    &result,
                    &report_policy,
                )?
                .as_bytes(),
            )?;
            eprintln!("wrote environment-matrix JUnit report to {path}");
        }
        if let Some(path) = report_html {
            write_new_output_file(
                Path::new(&path),
                pocketfox_core::collection_environment_matrix_html_report_with_policy(
                    &result,
                    &report_policy,
                )?
                .as_bytes(),
            )?;
            eprintln!("wrote environment-matrix HTML report to {path}");
        }
        return collection_matrix_run_status_result(&result);
    }
    let environment_id = environments
        .first()
        .map(|environment| environment.profile.id.clone());
    if let Some(environment) = environments.first() {
        apply_environment_profile(&mut scopes, &environment.profile);
    }
    let plan = create_collection_run_plan_with_workspace_root(
        &workspace.root,
        &collection.path,
        &collection.id,
        &request_ids,
        failure_policy,
        environment_id.clone(),
        scopes,
    )?;
    let plan = plan.with_path_parameter_overrides(&path_parameters);
    let plan = if let Some(verify) = transport.tls_verification_override() {
        plan.with_tls_certificate_verification(verify)
    } else {
        plan
    };
    let application = Application::new()?;
    for domain in &cookie_domains {
        application.allow_cookie_script_domain(domain).await?;
    }
    if let Some(data_input) = data_input {
        let source = iteration_data::load_source(&data_input)?;
        let row_count = source.row_count();
        let request_count = plan.steps().len();
        let mut data_plan = create_collection_data_run_plan_from_source(plan, source)?;
        if let Some(selected) = &selected_iterations {
            data_plan = select_collection_data_run_rows(&data_plan, selected)?;
        }
        let warnings = preflight_collection_data_run_warnings(&data_plan, &workspace.root);
        if large_file_preflight_json {
            print_large_file_preflight_json(&warnings)?;
            return Ok(());
        }
        for warning in warnings {
            eprintln!("warning: {}", warning.message());
        }
        eprintln!(
            "Running {} requests from {} over {} of {} data rows ({:?})",
            request_count,
            collection.name,
            data_plan.selected_row_count(),
            row_count,
            failure_policy
        );
        let result = run_collection_data_plan_with_script_limits(
            &application,
            &workspace.root,
            &data_plan,
            script_limits.clone(),
            async {
                let _ = interrupt_signal().await;
            },
        )
        .await;
        if !report_jsonl_stdout {
            print_collection_data_run_result(&result);
        } else {
            for issue in &result.preflight_issues {
                eprintln!(
                    "preflight [iteration {}] [{}] {}: {}",
                    issue.iteration_index,
                    issue.issue.request_id,
                    issue.issue.request_name,
                    issue.issue.message
                );
                print_partial_request_plan(issue.issue.partial_request.as_ref());
            }
        }
        if let Some(path) = report_json {
            write_new_output_file(
                Path::new(&path),
                pocketfox_core::collection_data_run_json_report_with_policy(
                    &result,
                    &report_policy,
                )?
                .as_bytes(),
            )?;
            eprintln!("wrote data-run JSON report to {path}");
        }
        if let Some(path) = report_jsonl {
            write_report_output(
                &path,
                pocketfox_core::collection_data_run_jsonl_report_with_policy(
                    &result,
                    &report_policy,
                )?
                .as_bytes(),
            )?;
            if path != "-" {
                eprintln!("wrote data-run JSONL report to {path}");
            }
        }
        if let Some(path) = report_junit {
            write_new_output_file(
                Path::new(&path),
                pocketfox_core::collection_data_run_junit_report_with_policy(
                    &result,
                    &report_policy,
                )?
                .as_bytes(),
            )?;
            eprintln!("wrote data-run JUnit report to {path}");
        }
        if let Some(path) = report_html {
            write_new_output_file(
                Path::new(&path),
                pocketfox_core::collection_data_run_html_report_with_policy(
                    &result,
                    &report_policy,
                )?
                .as_bytes(),
            )?;
            eprintln!("wrote data-run HTML report to {path}");
        }
        return collection_data_run_status_result(&result);
    }
    eprintln!(
        "Running {} requests from {} ({:?})",
        plan.steps().len(),
        collection.name,
        plan.failure_policy()
    );
    let preflight = preflight_collection_run_plan(&plan, &workspace.root);
    if large_file_preflight_json {
        print_large_file_preflight_json(&preflight.large_file_warnings)?;
        return Ok(());
    }
    for warning in &preflight.large_file_warnings {
        eprintln!("warning: {}", warning.message());
    }
    let result = run_collection_plan_with_script_limits(
        &application,
        &workspace.root,
        &plan,
        script_limits,
        async {
            let _ = interrupt_signal().await;
        },
    )
    .await;
    if let Some(path) = report_json {
        let report =
            pocketfox_core::collection_run_json_report_with_policy(&result, &report_policy)?;
        write_new_output_file(Path::new(&path), report.as_bytes())?;
        eprintln!("wrote JSON run report to {path}");
    }
    if let Some(path) = report_jsonl {
        let report =
            pocketfox_core::collection_run_jsonl_report_with_policy(&result, &report_policy)?;
        write_report_output(&path, report.as_bytes())?;
        if path != "-" {
            eprintln!("wrote JSONL run report to {path}");
        }
    }
    if let Some(path) = report_junit {
        let report =
            pocketfox_core::collection_run_junit_report_with_policy(&result, &report_policy)?;
        write_new_output_file(Path::new(&path), report.as_bytes())?;
        eprintln!("wrote JUnit run report to {path}");
    }
    if let Some(path) = report_html {
        let report =
            pocketfox_core::collection_run_html_report_with_policy(&result, &report_policy)?;
        write_new_output_file(Path::new(&path), report.as_bytes())?;
        eprintln!("wrote HTML run report to {path}");
    }
    if !report_jsonl_stdout {
        print_collection_run_result(&result, None);
    } else {
        for issue in &result.preflight_issues {
            eprintln!(
                "preflight [{}] {}: {}",
                issue.request_id, issue.request_name, issue.message
            );
            print_partial_request_plan(issue.partial_request.as_ref());
        }
    }
    collection_run_result_status(&result)
}

fn print_collection_data_run_result(result: &CollectionDataRunResult) {
    println!(
        "{}",
        collection_data_run_summary_line(
            &result.status,
            result.iterations.len(),
            result.selected_rows,
            result.total_rows,
        )
    );
    for iteration in &result.iterations {
        for warning in &iteration.result.large_file_warnings {
            eprintln!("warning: {}", warning.message());
        }
    }
    for issue in &result.preflight_issues {
        let timing = if issue.issue.deferred {
            "deferred"
        } else {
            "preflight"
        };
        eprintln!(
            "{timing} [iteration {}] [{}] {}: {}",
            issue.iteration_index,
            issue.issue.request_id,
            issue.issue.request_name,
            issue.issue.message
        );
        print_partial_request_plan(issue.issue.partial_request.as_ref());
    }
    for iteration in &result.iterations {
        print_collection_run_result(&iteration.result, Some(iteration.index));
    }
}

fn print_large_file_preflight_json(
    warnings: &[pocketfox_core::RequestFileWarning],
) -> Result<(), serde_json::Error> {
    println!("{}", large_file_preflight_json(warnings)?);
    Ok(())
}

fn large_file_preflight_json(
    warnings: &[pocketfox_core::RequestFileWarning],
) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(&serde_json::json!({
        "schema_version": 1,
        "warnings": warnings,
    }))
}

fn collection_data_run_summary_line(
    status: &CollectionRunStatus,
    processed_rows: usize,
    selected_rows: usize,
    total_rows: usize,
) -> String {
    format!(
        "{status:?} · {processed_rows} of {selected_rows} selected rows processed ({total_rows} total)"
    )
}

fn print_collection_run_result(result: &CollectionRunResult, iteration_index: Option<usize>) {
    if let Some(index) = iteration_index {
        println!("Iteration {index} · {:?}", result.status);
    }
    for warning in &result.large_file_warnings {
        eprintln!("warning: {}", warning.message());
    }
    for issue in &result.preflight_issues {
        let timing = if issue.deferred {
            "deferred"
        } else {
            "preflight"
        };
        eprintln!(
            "{timing} [{}] {}: {}",
            issue.request_id, issue.request_name, issue.message
        );
        print_partial_request_plan(issue.partial_request.as_ref());
    }
    for warning in &result.history_warnings {
        eprintln!("warning: {warning}");
    }
    for (index, step) in result.steps.iter().enumerate() {
        println!(
            "[{}] {} ({})",
            index + 1,
            step.request_name,
            step.request_id
        );
        match &step.execution {
            Err(error) => eprintln!("  ERROR: {error}"),
            Ok(execution) => {
                let failed_tests =
                    print_script_result("Pre-request", execution.pre_request.as_ref(), false)
                        | print_script_result(
                            "Post-response",
                            execution.post_response.as_ref(),
                            false,
                        );
                match &execution.response {
                    Ok(response) => print_response(response, false),
                    Err(error) => eprintln!("  ERROR: {error}"),
                }
                if failed_tests || step.failed {
                    eprintln!("  request failed; see script and transport results above");
                }
            }
        }
    }
}

fn print_partial_request_plan(plan: Option<&pocketfox_core::PartialRequestPlan>) {
    if let Some(plan) = plan {
        eprintln!("partial request plan (values masked):\n{plan}");
    }
}

fn collection_run_status_result(
    status: &CollectionRunStatus,
) -> Result<(), Box<dyn std::error::Error>> {
    match status {
        CollectionRunStatus::Completed => Ok(()),
        CollectionRunStatus::Failed => Err(Box::new(CliFailure::new(
            ExitCode::FailedAssertions,
            "collection run failed",
        ))),
        CollectionRunStatus::Cancelled => Err(Box::new(RequestCancelled)),
    }
}

fn collection_run_result_status(
    result: &CollectionRunResult,
) -> Result<(), Box<dyn std::error::Error>> {
    if result.status != CollectionRunStatus::Failed {
        return collection_run_status_result(&result.status);
    }
    if let Some(code) = blocking_preflight_exit_code(
        result
            .preflight_issues
            .iter()
            .filter(|issue| !issue.deferred)
            .map(|issue| issue.message.as_str()),
    ) {
        return Err(Box::new(CliFailure::new(
            code,
            "collection run failed preflight",
        )));
    }
    for step in &result.steps {
        if !step.failed {
            continue;
        }
        let code = match &step.execution {
            Err(_) => ExitCode::InvalidInput,
            Ok(execution) if execution.script_error.is_some() => ExitCode::InternalError,
            Ok(execution) if execution.response.is_err() => ExitCode::TransportError,
            Ok(execution)
                if execution
                    .pre_request
                    .as_ref()
                    .is_some_and(script_result_has_failures)
                    || execution
                        .post_response
                        .as_ref()
                        .is_some_and(script_result_has_failures) =>
            {
                ExitCode::FailedAssertions
            }
            Ok(_) => ExitCode::InternalError,
        };
        return Err(Box::new(CliFailure::new(code, "collection run failed")));
    }
    Err(Box::new(CliFailure::new(
        ExitCode::InternalError,
        "collection run failed",
    )))
}

fn collection_data_run_status_result(
    result: &CollectionDataRunResult,
) -> Result<(), Box<dyn std::error::Error>> {
    if result.status != CollectionRunStatus::Failed {
        return collection_run_status_result(&result.status);
    }
    if let Some(iteration) = result
        .iterations
        .iter()
        .find(|iteration| iteration.result.status == CollectionRunStatus::Failed)
    {
        return collection_run_result_status(&iteration.result);
    }
    let code = blocking_preflight_exit_code(
        result
            .preflight_issues
            .iter()
            .filter(|issue| !issue.issue.deferred)
            .map(|issue| issue.issue.message.as_str()),
    )
    .unwrap_or(ExitCode::InternalError);
    Err(Box::new(CliFailure::new(code, "collection run failed")))
}

fn collection_matrix_run_status_result(
    result: &CollectionEnvironmentMatrixResult,
) -> Result<(), Box<dyn std::error::Error>> {
    if result.status != CollectionRunStatus::Failed {
        return collection_run_status_result(&result.status);
    }
    for cell in &result.cells {
        match &cell.result {
            CollectionEnvironmentMatrixCellOutput::Single(run)
                if run.status == CollectionRunStatus::Failed =>
            {
                return collection_run_result_status(run);
            }
            CollectionEnvironmentMatrixCellOutput::Data(run)
                if run.status == CollectionRunStatus::Failed =>
            {
                return collection_data_run_status_result(run);
            }
            _ => {}
        }
    }
    let code = blocking_preflight_exit_code(
        result
            .preflight_issues
            .iter()
            .filter(|issue| !issue.issue.deferred)
            .map(|issue| issue.issue.message.as_str()),
    )
    .unwrap_or(ExitCode::InternalError);
    Err(Box::new(CliFailure::new(code, "collection run failed")))
}

fn blocking_preflight_exit_code<'a>(
    messages: impl IntoIterator<Item = &'a str>,
) -> Option<ExitCode> {
    let mut found_blocker = false;
    let mut found_variable_error = false;
    for message in messages {
        found_blocker = true;
        found_variable_error |= message.contains("variable resolution failed:");
    }
    found_blocker.then_some(if found_variable_error {
        ExitCode::VariableResolutionError
    } else {
        ExitCode::InvalidInput
    })
}

fn script_result_has_failures(result: &ScriptExecutionResult) -> bool {
    result.tests.iter().any(|test| !test.passed)
}

fn write_new_output_file(path: &Path, bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error.into());
    }
    Ok(())
}

fn write_response_body_file(
    path: &Path,
    body: &pocketfox_core::ResponseBody,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    if let Err(error) = body.write_to(&mut file).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error.into());
    }
    Ok(())
}

fn write_report_output(path: &str, bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    if path != "-" {
        return write_new_output_file(Path::new(path), bytes);
    }
    use std::io::Write;
    match std::io::stdout().lock().write_all(bytes) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn take_flag(args: &mut Vec<String>, flag: &str) -> Result<bool, String> {
    let matches = args
        .iter()
        .filter(|argument| argument.as_str() == flag)
        .count();
    if matches > 1 {
        return Err(format!("{flag} may be provided only once"));
    }
    if let Some(index) = args.iter().position(|argument| argument == flag) {
        args.remove(index);
        Ok(true)
    } else {
        Ok(false)
    }
}

fn take_repeated_option_values(
    args: &mut Vec<String>,
    option: &str,
) -> Result<Vec<String>, String> {
    let mut values = Vec::new();
    while let Some(index) = args.iter().position(|argument| argument == option) {
        if index + 1 >= args.len() || args[index + 1].starts_with("--") {
            return Err(format!("{option} requires a value"));
        }
        let value = args.remove(index + 1);
        args.remove(index);
        values.push(value);
    }
    Ok(values)
}

fn take_option_value(args: &mut Vec<String>, option: &str) -> Result<Option<String>, String> {
    let indexes = args
        .iter()
        .enumerate()
        .filter_map(|(index, argument)| (argument == option).then_some(index))
        .collect::<Vec<_>>();
    if indexes.len() > 1 {
        return Err(format!("{option} may be provided only once"));
    }
    let Some(index) = indexes.first().copied() else {
        return Ok(None);
    };
    if index + 1 >= args.len() || args[index + 1].starts_with("--") {
        return Err(format!("{option} requires a value"));
    }
    args.remove(index);
    Ok(Some(args.remove(index)))
}

fn take_script_limits(args: &mut Vec<String>) -> Result<ScriptLimits, String> {
    let mut limits = ScriptLimits::default();
    if let Some(value) = take_option_value(args, "--script-timeout-ms")? {
        let milliseconds = value
            .parse::<u64>()
            .map_err(|_| "--script-timeout-ms requires a positive integer".to_owned())?;
        if milliseconds == 0 {
            return Err("--script-timeout-ms must be greater than zero".into());
        }
        limits.timeout = Duration::from_millis(milliseconds);
    }
    if let Some(value) = take_option_value(args, "--script-memory-bytes")? {
        limits.memory_bytes = parse_positive_limit("--script-memory-bytes", &value)?;
    }
    if let Some(value) = take_option_value(args, "--script-stack-bytes")? {
        limits.stack_bytes = parse_positive_limit("--script-stack-bytes", &value)?;
    }
    if let Some(value) = take_option_value(args, "--script-output-bytes")? {
        limits.output_bytes = parse_positive_limit("--script-output-bytes", &value)?;
    }
    Ok(limits)
}

fn parse_positive_limit(option: &str, value: &str) -> Result<usize, String> {
    let parsed = value
        .parse::<usize>()
        .map_err(|_| format!("{option} requires a positive integer"))?;
    if parsed == 0 {
        return Err(format!("{option} must be greater than zero"));
    }
    Ok(parsed)
}

#[cfg(test)]
fn write_network_events_jsonl(
    path: &Path,
    events: &[pocketfox_core::NetworkEvent],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut file = create_network_event_file(path)?;
    for event in events {
        write_network_event_jsonl_line(&mut file, event)?;
    }
    Ok(())
}

fn create_network_event_file(path: &Path) -> std::io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

fn emit_network_event(
    event: &pocketfox_core::NetworkEvent,
    stderr: bool,
    stdout: bool,
    jsonl_file: Option<&mut fs::File>,
) -> Result<(), Box<dyn std::error::Error>> {
    if stderr {
        eprintln!("{}", event.to_json());
    }
    if let Some(file) = jsonl_file {
        write_network_event_jsonl_line(file, event)?;
    }
    if stdout {
        write_network_event_jsonl_stdout_line(event)?;
    }
    Ok(())
}

fn write_network_event_jsonl_stdout_line(
    event: &pocketfox_core::NetworkEvent,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    let stdout = std::io::stdout();
    let mut output = stdout.lock();
    let mut line = serde_json::to_vec(&event.to_json())?;
    line.push(b'\n');
    match output.write_all(&line).and_then(|()| output.flush()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn write_network_event_jsonl_line(
    file: &mut fs::File,
    event: &pocketfox_core::NetworkEvent,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    serde_json::to_writer(&mut *file, &event.to_json())?;
    file.write_all(b"\n")?;
    file.flush()?;
    Ok(())
}

fn load_selected_environment(
    collection_path: &Path,
    selector: &str,
) -> Result<SavedEnvironmentProfile, String> {
    if let Ok(environment) = load_collection_environment(collection_path, selector) {
        return Ok(environment);
    }
    if let Some(environment) = list_collection_environments(collection_path)?
        .into_iter()
        .find(|environment| environment.name.eq_ignore_ascii_case(selector))
    {
        return load_collection_environment(collection_path, &environment.id);
    }

    let supplied_path = Path::new(selector);
    let candidate = if supplied_path.is_absolute() {
        supplied_path.to_path_buf()
    } else {
        collection_path.join(supplied_path)
    };
    let collection_root = fs::canonicalize(collection_path)
        .map_err(|error| format!("{}: {error}", collection_path.display()))?;
    let environment_root = fs::canonicalize(collection_root.join("environments"))
        .map_err(|_| format!("environment `{selector}` was not found in this collection"))?;
    let candidate = fs::canonicalize(&candidate).map_err(|error| {
        format!("environment `{selector}` was not found in this collection: {error}")
    })?;
    if candidate.parent() != Some(environment_root.as_path())
        || candidate
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("json")
    {
        return Err(format!(
            "environment path `{selector}` must point to a JSON file directly inside the collection's environments folder"
        ));
    }
    let id = candidate
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| format!("environment path `{selector}` has no valid ID"))?;
    load_collection_environment(collection_root, id)
}

struct SavedRequestOptions {
    workspace_path: Option<PathBuf>,
    environment_id: Option<String>,
    scopes: VariableScopes,
    transport: request_args::TransportOverrides,
    path_parameters: Vec<NameValue>,
}

fn parse_saved_request_options(
    args: impl Iterator<Item = String>,
) -> Result<SavedRequestOptions, String> {
    let mut args = args.collect::<Vec<_>>().into_iter().peekable();
    let workspace_path = if args
        .peek()
        .is_some_and(|argument| !argument.starts_with("--"))
    {
        args.next().map(PathBuf::from)
    } else {
        None
    };
    let mut scopes = VariableScopes::default();
    let mut environment_id = None;
    let mut transport = request_args::TransportOverrides::default();
    let mut path_params = Vec::new();
    while let Some(option) = args.next() {
        if request_args::parse_transport_option(&option, &mut args, &mut transport)? {
            continue;
        }
        if option == "--environment" {
            environment_id = Some(
                args.next()
                    .ok_or("--environment requires an environment ID")?,
            );
            continue;
        }
        if option == "--path-var" {
            let assignment = args.next().ok_or("--path-var requires name=value")?;
            let (name, value) = assignment
                .split_once('=')
                .ok_or("--path-var requires name=value")?;
            let name = name.trim();
            if name.is_empty() {
                return Err("--path-var name cannot be empty".into());
            }
            if path_params
                .iter()
                .any(|field: &NameValue| field.name == name)
            {
                return Err(format!("path variable `{name}` can only be specified once"));
            }
            path_params.push(NameValue::new(name, value));
            continue;
        }
        let scope = match option.as_str() {
            "--env-var" => VariableScope::Environment,
            "--global-var" => VariableScope::Workspace,
            _ => return Err(format!("unknown saved-request option `{option}`")),
        };
        let assignment = args
            .next()
            .ok_or_else(|| format!("{option} requires name=value"))?;
        let (name, value) = assignment
            .split_once('=')
            .ok_or_else(|| format!("{option} requires name=value"))?;
        let name = name.trim();
        if name.is_empty() {
            return Err(format!("{option} variable name cannot be empty"));
        }
        let definition = VariableDefinition::from_source(value, format!("CLI {option}"));
        match scope {
            VariableScope::Environment => scopes.environment.insert(name.to_owned(), definition),
            VariableScope::Workspace => scopes.workspace.insert(name.to_owned(), definition),
            _ => unreachable!("only CLI environment and global scopes are accepted"),
        };
    }
    Ok(SavedRequestOptions {
        workspace_path,
        environment_id,
        scopes,
        transport,
        path_parameters: path_params,
    })
}

pub(crate) fn apply_saved_path_parameter_overrides(
    request: &mut pocketfox_core::SavedRequest,
    overrides: &[NameValue],
) -> Result<(), String> {
    for override_value in overrides {
        if let Some(parameter) = request
            .path_params
            .iter_mut()
            .find(|parameter| parameter.name == override_value.name)
        {
            parameter.value = override_value.value.clone();
            parameter.enabled = true;
        } else {
            request.path_params.push(override_value.clone());
        }
    }
    Ok(())
}

fn apply_environment_profile(scopes: &mut VariableScopes, profile: &EnvironmentProfile) {
    for variable in &profile.variables {
        if variable.enabled {
            scopes
                .environment
                .entry(variable.name.clone())
                .or_insert_with(|| {
                    VariableDefinition::from_source(
                        &variable.value,
                        format!("environment {}", profile.name),
                    )
                });
        }
    }
}

fn apply_persisted_variable_values(
    scopes: &mut VariableScopes,
    variables: Vec<NameValue>,
    scope: VariableScope,
    source: &str,
) {
    let target = match scope {
        VariableScope::Collection => &mut scopes.collection,
        VariableScope::Workspace => &mut scopes.workspace,
        _ => return,
    };
    for variable in variables.into_iter().filter(|variable| variable.enabled) {
        target
            .entry(variable.name)
            .or_insert_with(|| VariableDefinition::from_source(variable.value, source.to_owned()));
    }
}

#[cfg(test)]
fn prepare_saved_http_request_with_variables(
    saved: pocketfox_core::SavedRequest,
    scopes: &VariableScopes,
) -> Result<pocketfox_core::HttpRequest, String> {
    let prepared = saved.prepare_http_request_with_variables(scopes)?;
    report_prepared_request_warnings(&prepared);
    if prepared.body_validation_warning.is_some() {
        return Err("saved request has invalid JSON; CLI will not execute it silently".into());
    }
    Ok(prepared.request)
}

fn report_prepared_request_warnings(prepared: &pocketfox_core::PreparedHttpRequest) {
    for warning in prepared_request_warning_lines(prepared) {
        eprintln!("{warning}");
    }
}

fn prepared_request_warning_lines(prepared: &pocketfox_core::PreparedHttpRequest) -> Vec<String> {
    let mut lines: Vec<String> = prepared
        .content_type_warning
        .iter()
        .map(|warning| format!("warning: {warning}"))
        .collect();
    lines.extend(
        prepared
            .large_file_warnings
            .iter()
            .map(|warning| format!("warning: {}", warning.message())),
    );
    lines
}

fn print_script_result(
    stage: &str,
    result: Option<&ScriptExecutionResult>,
    diagnostics_to_stderr: bool,
) -> bool {
    let Some(result) = result else {
        return false;
    };
    let mut failed = false;
    for line in &result.console {
        if diagnostics_to_stderr {
            eprintln!("[{stage}] {line}");
        } else {
            println!("[{stage}] {line}");
        }
    }
    for test in &result.tests {
        failed |= !test.passed;
        let line = format!(
            "{} [{stage}] {}",
            if test.passed { "PASS" } else { "FAIL" },
            test.name
        );
        if diagnostics_to_stderr {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
        if let Some(error) = &test.error {
            if diagnostics_to_stderr {
                eprintln!("  {error}");
            } else {
                println!("  {error}");
            }
        }
    }
    failed
}

fn print_response(response: &HttpResponse, show_request_headers: bool) {
    for warning in &response.warnings {
        eprintln!("warning: {warning}");
    }
    println!(
        "{} {} {} · {} ms",
        response.version,
        response.status,
        response.reason.as_deref().unwrap_or_default(),
        response.elapsed.as_millis()
    );
    print_redirect_diagnostics(&response.final_url, &response.redirect_chain);
    if show_request_headers {
        print_request_headers(&response.request_headers);
    }
    for header in &response.headers {
        println!(
            "{}: {}",
            header.name,
            String::from_utf8_lossy(&header.value)
        );
    }
    println!();
    match response.body.read_all() {
        Ok(body) => print!("{}", String::from_utf8_lossy(&body)),
        Err(error) => eprintln!("Could not read response body: {error}"),
    }
}

fn print_graphql_response_errors(body: &[u8], diagnostics_to_stderr: bool) {
    if body.is_empty() {
        return;
    }
    match pocketfox_core::graphql_response_errors(body) {
        Ok(errors) => {
            if errors.is_empty() {
                return;
            }
            let header = format!("GraphQL errors ({}):", errors.len());
            if diagnostics_to_stderr {
                eprintln!("{header}");
            } else {
                println!("{header}");
            }
            for error in errors {
                if diagnostics_to_stderr {
                    eprintln!("- {}", error.message);
                } else {
                    println!("- {}", error.message);
                }
                if let Some(path) = error.path {
                    let line = format!(
                        "  path: {}",
                        path.iter()
                            .map(serde_json::Value::to_string)
                            .collect::<Vec<_>>()
                            .join(" → ")
                    );
                    if diagnostics_to_stderr {
                        eprintln!("{line}");
                    } else {
                        println!("{line}");
                    }
                }
            }
        }
        Err(error) => eprintln!("warning: could not inspect GraphQL errors: {error}"),
    }
}

fn write_response_body_raw(
    body: &pocketfox_core::ResponseBody,
) -> Result<(), Box<dyn std::error::Error>> {
    match body.write_to(&mut std::io::stdout().lock()) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
fn write_raw_body_to(writer: &mut impl std::io::Write, body: &[u8]) -> std::io::Result<()> {
    match writer.write_all(body) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(error),
    }
}

fn print_request_headers(headers: &[pocketfox_core::HttpHeader]) {
    println!("Request headers:");
    for line in request_header_lines(headers) {
        println!("{line}");
    }
}

fn request_header_lines(headers: &[pocketfox_core::HttpHeader]) -> Vec<String> {
    headers
        .iter()
        .map(|header| {
            format!(
                "{}: {}",
                header.name,
                String::from_utf8_lossy(&header.value)
            )
        })
        .collect()
}

fn print_redirect_diagnostics(final_url: &str, redirect_chain: &[String]) {
    for line in redirect_diagnostic_lines(final_url, redirect_chain) {
        println!("{line}");
    }
}

fn redirect_diagnostic_lines(final_url: &str, redirect_chain: &[String]) -> Vec<String> {
    if redirect_chain.len() < 2 {
        return Vec::new();
    }
    std::iter::once(format!("Final URL: {final_url}"))
        .chain(
            redirect_chain
                .iter()
                .enumerate()
                .map(|(index, url)| format!("  {}. {url}", index + 1)),
        )
        .collect()
}

#[derive(Debug)]
struct RequestCancelled;

async fn interrupt_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(windows)]
    {
        let mut ctrl_break = tokio::signal::windows::ctrl_break()?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = ctrl_break.recv() => Ok(()),
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        tokio::signal::ctrl_c().await
    }
}

impl std::fmt::Display for RequestCancelled {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("request canceled")
    }
}

impl std::error::Error for RequestCancelled {}

async fn execute_or_cancel<T, F, C>(
    request: F,
    interrupt: C,
) -> Result<T, Box<dyn std::error::Error>>
where
    F: Future<Output = Result<T, ApplicationError>>,
    C: Future<Output = std::io::Result<()>>,
{
    tokio::select! {
        result = request => result.map_err(|error| Box::new(error) as Box<dyn std::error::Error>),
        interrupt_result = interrupt => match interrupt_result {
            Ok(()) => Err(Box::new(RequestCancelled)),
            Err(error) => Err(Box::new(error)),
        },
    }
}

fn run_script(source_path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let source = fs::read_to_string(source_path)?;
    let result = execute_script(&source, BTreeMap::new(), ScriptLimits::default())?;
    for line in result.console {
        println!("{line}");
    }
    let mut failed = false;
    for test in result.tests {
        if test.passed {
            println!("PASS {}", test.name);
        } else {
            failed = true;
            println!("FAIL {}", test.name);
            if let Some(error) = test.error {
                println!("  {error}");
            }
        }
    }
    if failed {
        return Err(Box::new(CliFailure::new(
            ExitCode::FailedAssertions,
            "one or more script tests failed",
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::workspace_commands::workspace_listing;
    use super::{
        EnvironmentProfile, RequestCancelled, SavedRequestOptions, apply_environment_profile,
        blocking_preflight_exit_code, collection_data_run_summary_line, execute_http_to_output,
        execute_or_cancel, large_file_preflight_json, load_selected_environment,
        parse_saved_request_options, prepare_saved_http_request_with_variables,
        prepare_transient_http_request, prepared_request_warning_lines, process_exit_code,
        redirect_diagnostic_lines, request_header_lines, run_saved_collection, run_saved_request,
        run_script, run_workspace, take_flag, take_option_value, take_repeated_option_values,
        take_script_limits, write_network_events_jsonl, write_new_output_file, write_raw_body_to,
    };
    use pocketfox_core::{
        Application, ApplicationError, CollectionItemSummary, HttpMethod, HttpRequest,
        HttpResponse, NameValue, PreparedHttpRequest, SavedRequest, SavedRequestBody,
        VariableDefinition, VariableScopes, create_collection, load_collection_request,
        open_workspace, save_collection_request,
    };
    use std::{
        collections::BTreeMap,
        fs,
        future::Future,
        io::{self, Read, Write},
        net::TcpListener,
        path::PathBuf,
        pin::Pin,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        task::{Context, Poll},
        thread,
        time::Duration,
    };

    #[test]
    fn raw_body_writer_treats_broken_pipe_as_success() {
        struct ClosedPipe;

        impl Write for ClosedPipe {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed"))
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        assert!(write_raw_body_to(&mut ClosedPipe, b"response").is_ok());
    }

    #[test]
    fn cancelled_requests_keep_the_shell_cancellation_code() {
        let error = RequestCancelled;
        assert_eq!(process_exit_code(&error), 130);
    }

    #[test]
    fn data_run_summary_reports_processed_selected_and_total_rows() {
        assert_eq!(
            collection_data_run_summary_line(
                &pocketfox_core::CollectionRunStatus::Cancelled,
                2,
                5,
                12
            ),
            "Cancelled · 2 of 5 selected rows processed (12 total)"
        );
    }

    #[test]
    fn cli_request_header_lines_preserve_core_redaction() {
        let lines = request_header_lines(&[
            pocketfox_core::HttpHeader::new("Cookie", b"sid=<redacted>; theme=<redacted>".to_vec()),
            pocketfox_core::HttpHeader::new("Authorization", b"Bearer <redacted>".to_vec()),
        ]);

        assert_eq!(lines[0], "Cookie: sid=<redacted>; theme=<redacted>");
        assert_eq!(lines[1], "Authorization: Bearer <redacted>");
        assert!(!lines.iter().any(|line| line.contains("secret-value")));
    }

    struct DropTrackedRequest(Arc<AtomicBool>);

    impl Future for DropTrackedRequest {
        type Output = Result<HttpResponse, ApplicationError>;

        fn poll(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
            Poll::Pending
        }
    }

    impl Drop for DropTrackedRequest {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn script_resource_limits_accept_positive_cli_overrides() {
        let mut args = [
            "--script-timeout-ms",
            "25",
            "--script-memory-bytes",
            "65536",
            "--script-stack-bytes",
            "8192",
            "--script-output-bytes",
            "2048",
        ]
        .map(str::to_owned)
        .to_vec();
        let limits = take_script_limits(&mut args).unwrap();
        assert!(args.is_empty());
        assert_eq!(limits.timeout, std::time::Duration::from_millis(25));
        assert_eq!(limits.memory_bytes, 65536);
        assert_eq!(limits.stack_bytes, 8192);
        assert_eq!(limits.output_bytes, 2048);
    }

    #[test]
    fn script_resource_limits_reject_zero_invalid_and_duplicate_values() {
        for args in [
            vec!["--script-timeout-ms".into(), "0".into()],
            vec!["--script-memory-bytes".into(), "nope".into()],
            vec![
                "--script-output-bytes".into(),
                "100".into(),
                "--script-output-bytes".into(),
                "200".into(),
            ],
        ] {
            let mut args = args;
            assert!(take_script_limits(&mut args).is_err());
        }
    }

    #[test]
    fn transient_cli_timeout_is_applied_to_the_shared_core_request() {
        let parsed = super::request_args::parse_request_args(
            "GET".into(),
            "https://example.test".into(),
            ["--timeout-ms".into(), "2500".into()].into_iter(),
        )
        .unwrap();
        let request = prepare_transient_http_request(parsed).unwrap();
        assert_eq!(request.timeout, std::time::Duration::from_millis(2500));
    }

    #[test]
    fn run_report_options_are_single_use_and_require_paths() {
        let mut args = vec!["--report-json".into(), "run.json".into()];
        assert_eq!(
            take_option_value(&mut args, "--report-json").unwrap(),
            Some("run.json".into())
        );
        let mut duplicate = vec![
            "--report-jsonl".into(),
            "one.jsonl".into(),
            "--report-jsonl".into(),
            "two.jsonl".into(),
        ];
        assert!(take_option_value(&mut duplicate, "--report-jsonl").is_err());
        let mut missing = vec!["--report-json".into(), "--on-error".into()];
        assert!(take_option_value(&mut missing, "--report-json").is_err());
    }

    #[test]
    fn report_file_creation_never_overwrites_existing_data() {
        let path = std::env::temp_dir().join(format!(
            "pocketfox-cli-report-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        write_new_output_file(&path, b"report").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"report");
        assert!(write_new_output_file(&path, b"overwrite").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"report");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn transient_cli_variables_use_the_shared_request_resolver() {
        let parsed = super::request_args::parse_request_args(
            "GET".into(),
            "https://{{host}}/items/{{id}}".into(),
            [
                "--env-var".into(),
                "host=api.example.test".into(),
                "--global-var".into(),
                "id=42".into(),
            ]
            .into_iter(),
        )
        .unwrap();

        let request = prepare_transient_http_request(parsed).unwrap();
        assert_eq!(request.url, "https://api.example.test/items/42");
    }

    #[test]
    fn transient_cli_request_reports_all_missing_variables_before_transport() {
        let parsed = super::request_args::parse_request_args(
            "GET".into(),
            "https://{{missing_host}}/{{missing_id}}".into(),
            std::iter::empty(),
        )
        .unwrap();

        let error = prepare_transient_http_request(parsed).unwrap_err();

        assert!(error.contains("unresolved variable `missing_host`"));
        assert!(error.contains("unresolved variable `missing_id`"));
        assert_eq!(
            process_exit_code(&super::CliFailure::preparation(error)),
            super::ExitCode::VariableResolutionError as i32
        );
    }

    #[test]
    fn collection_preflight_uses_the_variable_resolution_exit_category() {
        assert_eq!(
            blocking_preflight_exit_code([
                "invalid request URL",
                "variable resolution failed:\n- url: unresolved variable `host`",
            ]),
            Some(super::ExitCode::VariableResolutionError)
        );
        assert_eq!(
            blocking_preflight_exit_code(["invalid request URL"]),
            Some(super::ExitCode::InvalidInput)
        );
        assert_eq!(blocking_preflight_exit_code(std::iter::empty()), None);
    }

    #[test]
    fn content_type_warning_is_formatted_for_cli_stderr() {
        let prepared = PreparedHttpRequest {
            request: HttpRequest::new(pocketfox_core::HttpMethod::Post, "https://example.test"),
            header_origins: Vec::new(),
            url_template: "https://example.test".into(),
            body_validation_warning: None,
            content_type_warning: Some("text/plain differs from application/json".into()),
            large_file_warnings: Vec::new(),
        };
        assert_eq!(
            prepared_request_warning_lines(&prepared),
            ["warning: text/plain differs from application/json"]
        );
    }

    #[tokio::test]
    async fn cli_streams_response_bytes_to_a_new_file_and_refuses_overwrite() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let address = listener.local_addr().expect("read test server address");
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept request");
            let mut request = [0; 1024];
            let _ = stream.read(&mut request).expect("read request");
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\n\0A\xff\n",
                )
                .expect("write response");
        });
        let path = std::env::temp_dir().join(format!(
            "pocketfox-cli-stream-{}-{}.bin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/download"));
        let response = execute_http_to_output(
            &Application::new().expect("create application"),
            request,
            &path,
        )
        .await
        .expect("save streamed response");
        server.join().expect("join test server");
        assert_eq!(response.body_bytes_written, 4);
        assert_eq!(std::fs::read(&path).unwrap(), [0x00, b'A', 0xff, b'\n']);

        let broken_listener = TcpListener::bind("127.0.0.1:0").expect("bind broken server");
        let broken_address = broken_listener
            .local_addr()
            .expect("read broken server address");
        let broken_server = thread::spawn(move || {
            let (mut stream, _) = broken_listener.accept().expect("accept request");
            let mut request = [0; 1024];
            let _ = stream.read(&mut request).expect("read request");
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\nConnection: close\r\n\r\npartial",
                )
                .expect("write incomplete response");
        });
        let partial_path = std::env::temp_dir().join(format!(
            "pocketfox-cli-partial-{}-{}.bin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _error = execute_http_to_output(
            &Application::new().expect("create application"),
            HttpRequest::new(HttpMethod::Get, format!("http://{broken_address}/broken")),
            &partial_path,
        )
        .await
        .expect_err("incomplete response must fail");
        broken_server.join().expect("join broken server");
        assert!(!partial_path.exists());

        let existing_path = std::env::temp_dir().join(format!(
            "pocketfox-cli-existing-{}-{}.bin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&existing_path, b"keep").unwrap();
        let error = execute_http_to_output(
            &Application::new().expect("create application"),
            HttpRequest::new(HttpMethod::Get, "http://127.0.0.1:1/unused"),
            &existing_path,
        )
        .await
        .expect_err("existing output must not be overwritten");
        assert!(error.to_string().contains("exists"));
        assert_eq!(std::fs::read(&existing_path).unwrap(), b"keep");
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(existing_path).unwrap();
    }

    fn with_script(source: &str, test: impl FnOnce(&str)) {
        let path = std::env::temp_dir().join(format!(
            "pocketfox-cli-script-{}-{}.js",
            std::process::id(),
            source.len()
        ));
        std::fs::write(&path, source).expect("temporary script should be written");
        test(path.to_str().expect("temporary path should be UTF-8"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn cli_runs_a_script_file() {
        with_script("pm.test('works', () => {});", |path| {
            assert!(run_script(path).is_ok());
        });
    }

    #[test]
    fn cli_returns_failure_when_a_script_test_fails() {
        with_script(
            "pm.test('fails', () => { throw new Error('no'); });",
            |path| {
                assert!(run_script(path).is_err());
            },
        );
    }

    #[test]
    fn workspace_listing_uses_core_collection_and_request_index() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-workspace-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("collections/demo.pfox")).unwrap();
        std::fs::write(
            root.join("workspace.json"),
            r#"{"kind":"workspace","name":"Test"}"#,
        )
        .unwrap();
        let missing_path = root.join("collections/missing.pfox");
        std::fs::write(root.join("collections.json"), format!(r#"{{"kind":"workspace_collections","collections":[{{"id":"demo","name":"Demo","path":"collections/demo.pfox","path_kind":"workspace_relative"}},{{"id":"lost","name":"Lost collection","path":"{}","path_kind":"absolute","storage":"linked"}}]}}"#, missing_path.display())).unwrap();
        std::fs::write(root.join("collections/demo.pfox/collection.json"), r#"{"kind":"collection","id":"demo","name":"Demo API","requests":[{"id":"health","name":"Health","method":"GET","file":"requests/health.json"}]}"#).unwrap();

        let listing = workspace_listing(&open_workspace(&root).unwrap());
        assert!(listing.contains("Demo API (1 requests)"));
        assert!(listing.contains("GET     Health"));
        assert!(listing.contains("Lost collection · Missing (0 requests)"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn workspace_commands_manage_nested_collection_folders() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-folders-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = create_collection(&root, "CLI Demo").unwrap();
        let collection = open_workspace(&root).unwrap().collections.remove(0);
        run_workspace(
            "create-folder",
            vec![
                collection.id.clone(),
                "Auth".into(),
                "root".into(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        let folder_id = match &open_workspace(&root).unwrap().collections[0].items[0] {
            CollectionItemSummary::Folder(folder) => folder.id.clone(),
            _ => panic!("folder was not added to the collection tree"),
        };
        run_workspace(
            "create-folder",
            vec![
                collection.id.clone(),
                "Login".into(),
                folder_id.clone(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        run_workspace(
            "rename-folder",
            vec![
                collection.id.clone(),
                folder_id.clone(),
                "Security".into(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        run_workspace(
            "create-folder",
            vec![
                collection.id.clone(),
                "Services".into(),
                "root".into(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        let destination_id = match &open_workspace(&root).unwrap().collections[0].items[1] {
            CollectionItemSummary::Folder(folder) => folder.id.clone(),
            _ => panic!("second folder was not added to the collection tree"),
        };
        run_workspace(
            "move-folder",
            vec![
                collection.id.clone(),
                folder_id,
                destination_id.clone(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        let listing = workspace_listing(&open_workspace(&root).unwrap());
        assert!(listing.contains("Security/"));
        assert!(listing.contains("Login/"));
        let collection_after_move = &open_workspace(&root).unwrap().collections[0];
        assert!(matches!(
            &collection_after_move.items[0],
            CollectionItemSummary::Folder(folder)
                if folder.name == "Services"
                    && matches!(&folder.items[0], CollectionItemSummary::Folder(child) if child.name == "Security")
        ));
        let delete_args = || {
            vec![
                collection.id.clone(),
                destination_id.clone(),
                root.to_string_lossy().into_owned(),
            ]
        };
        assert!(run_workspace("delete-folder", delete_args().into_iter()).is_err());
        assert!(
            !open_workspace(&root).unwrap().collections[0]
                .items
                .is_empty()
        );
        let mut confirmed_delete = delete_args();
        confirmed_delete.push("--yes".into());
        run_workspace("delete-folder", confirmed_delete.into_iter()).unwrap();
        assert!(
            open_workspace(&root).unwrap().collections[0]
                .items
                .is_empty()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn workspace_command_creates_a_collection_through_core() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-create-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        run_workspace(
            "create-collection",
            vec!["CLI Demo".to_owned(), root.to_string_lossy().into_owned()].into_iter(),
        )
        .unwrap();
        let workspace = open_workspace(&root).unwrap();
        assert_eq!(workspace.collections[0].name, "CLI Demo");
        run_workspace(
            "rename-collection",
            vec![
                "cli-demo".to_owned(),
                "Renamed CLI Demo".to_owned(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        let workspace = open_workspace(&root).unwrap();
        assert_eq!(workspace.collections[0].id, "cli-demo");
        assert_eq!(workspace.collections[0].name, "Renamed CLI Demo");
        let collection = &workspace.collections[0];
        let request = SavedRequest {
            id: "health-check".into(),
            name: "Health check".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test/health".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        run_workspace(
            "rename-request",
            vec![
                "cli-demo".into(),
                "health-check".into(),
                "Service health".into(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        let renamed = load_collection_request(&collection.path, "health-check").unwrap();
        assert_eq!(renamed.id, "health-check");
        assert_eq!(renamed.name, "Service health");
        run_workspace(
            "duplicate-request",
            vec![
                "cli-demo".into(),
                "health-check".into(),
                "Service health copy".into(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        let duplicate = load_collection_request(&collection.path, "service-health-copy").unwrap();
        assert_eq!(duplicate.name, "Service health copy");
        assert_eq!(duplicate.method, "GET");
        let mut another = request.clone();
        another.id = "another-health".into();
        another.name = "Another health".into();
        save_collection_request(&collection.path, &another, None).unwrap();
        run_workspace(
            "reorder-request",
            vec![
                "cli-demo".into(),
                "service-health-copy".into(),
                "3".into(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        let reordered = open_workspace(&root).unwrap();
        assert_eq!(
            reordered.collections[0]
                .requests
                .iter()
                .map(|request| request.id.as_str())
                .collect::<Vec<_>>(),
            ["health-check", "another-health", "service-health-copy"]
        );
        run_workspace(
            "create-collection",
            vec![
                "CLI Destination".into(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        run_workspace(
            "move-request",
            vec![
                "cli-demo".into(),
                "service-health-copy".into(),
                "cli-destination".into(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        let workspace = open_workspace(&root).unwrap();
        let destination = workspace
            .collections
            .iter()
            .find(|item| item.id == "cli-destination")
            .unwrap();
        assert_eq!(
            load_collection_request(&destination.path, "service-health-copy")
                .unwrap()
                .name,
            "Service health copy"
        );
        assert!(load_collection_request(&collection.path, "service-health-copy").is_err());
        let owned_child = destination
            .path
            .join("history/service-health-copy/run.json");
        std::fs::create_dir_all(owned_child.parent().unwrap()).unwrap();
        std::fs::write(&owned_child, "{}").unwrap();
        assert!(
            run_workspace(
                "delete-request",
                [
                    "cli-destination",
                    "service-health-copy",
                    root.to_str().unwrap()
                ]
                .into_iter()
                .map(str::to_owned),
            )
            .is_err()
        );
        assert!(load_collection_request(&destination.path, "service-health-copy").is_ok());
        run_workspace(
            "delete-request",
            [
                "cli-destination",
                "service-health-copy",
                root.to_str().unwrap(),
                "--yes",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();
        assert!(load_collection_request(&destination.path, "service-health-copy").is_err());
        assert!(!owned_child.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn run_collection_command_accepts_an_ordered_selection_and_failure_policy() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-run-collection-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Runner CLI").unwrap();
        let mut request = SavedRequest {
            id: "invalid-json".into(),
            name: "Invalid JSON".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Raw {
                text: "{".into(),
                content_type: "application/json".into(),
            },
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        request.id = "second-invalid-json".into();
        request.name = "Second invalid JSON".into();
        save_collection_request(&collection.path, &request, None).unwrap();

        let report_path = root.join("run-report.json");

        let result = run_saved_collection(
            [
                collection.id.as_str(),
                root.to_str().unwrap(),
                "--request",
                "second-invalid-json",
                "--request",
                "invalid-json",
                "--on-error",
                "continue",
                "--report-json",
                report_path.to_str().unwrap(),
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .await;
        assert_eq!(result.unwrap_err().to_string(), "collection run failed");
        let report = fs::read_to_string(&report_path).unwrap();
        let report: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(report["schema_version"], "pocketfox.run-report.v1");
        assert_eq!(report["iteration"]["steps"].as_array().unwrap().len(), 2);
        assert!(!report.to_string().contains("Invalid JSON"));
        assert!(load_collection_request(&collection.path, "invalid-json").is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn run_collection_data_file_uses_shared_preflight_for_every_row() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-data-run-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Data run CLI").unwrap();
        let request = SavedRequest {
            id: "needs-data".into(),
            name: "Needs data".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test/{{required}}".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        let data_path = root.join("rows.jsonl");
        fs::write(&data_path, "{\"required\":\"present\"}\n{}\n").unwrap();
        let report_path = root.join("data-run.json");

        let error = run_saved_collection(
            [
                collection.id.as_str(),
                root.to_str().unwrap(),
                "--data-file",
                data_path.to_str().unwrap(),
                "--iteration",
                "2",
                "--report-json",
                report_path.to_str().unwrap(),
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .await
        .unwrap_err();

        assert_eq!(error.to_string(), "collection run failed");
        let report = fs::read_to_string(&report_path).unwrap();
        let report: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(report["schema_version"], "pocketfox.data-run-report.v1");
        assert!(
            report["source_hash"]
                .as_str()
                .unwrap()
                .starts_with("fnv1a64:")
        );
        assert_eq!(report["total_rows"], 2);
        assert_eq!(report["selected_rows"], 1);
        assert_eq!(report["processed_rows"], 0);
        assert_eq!(report["preflight_issues"][0]["iteration_index"], 2);
        assert!(!report.to_string().contains("required"));
        assert!(!report.to_string().contains("present"));
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn run_collection_accepts_multiple_environments_and_reports_each_cell() {
        let listeners = [
            TcpListener::bind("127.0.0.1:0").unwrap(),
            TcpListener::bind("127.0.0.1:0").unwrap(),
        ];
        let addresses = listeners
            .iter()
            .map(|listener| listener.local_addr().unwrap())
            .collect::<Vec<_>>();
        let server = thread::spawn(move || {
            listeners
                .into_iter()
                .map(|listener| {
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
                            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .unwrap();
                    String::from_utf8_lossy(&request)
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .to_owned()
                })
                .collect::<Vec<_>>()
        });
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-matrix-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Environment matrix CLI").unwrap();
        let request = SavedRequest {
            id: "resource".into(),
            name: "Resource".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "http://{{host}}/{{prefix}}/{{id}}".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        for (index, (name, prefix)) in [("First", "first"), ("Second", "second")]
            .into_iter()
            .enumerate()
        {
            let mut environment =
                pocketfox_core::create_collection_environment(&collection.path, name).unwrap();
            environment.profile.variables = vec![
                NameValue::new("host", addresses[index].to_string()),
                NameValue::new("prefix", prefix),
            ];
            pocketfox_core::save_collection_environment(
                &collection.path,
                &environment.profile,
                &environment.snapshot,
            )
            .unwrap();
        }
        let rows_path = root.join("rows.json");
        fs::write(&rows_path, r#"[{"id":"item"}]"#).unwrap();
        let report_path = root.join("matrix.json");

        let run_result = run_saved_collection(
            [
                collection.id.as_str(),
                root.to_str().unwrap(),
                "--environment",
                "First",
                "--environment",
                "Second",
                "--data-file",
                rows_path.to_str().unwrap(),
                "--report-json",
                report_path.to_str().unwrap(),
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .await;
        let requests = server.join().unwrap();
        assert!(run_result.is_ok(), "matrix run failed: {run_result:?}");

        assert_eq!(
            requests,
            ["GET /first/item HTTP/1.1", "GET /second/item HTTP/1.1"]
        );
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(&report_path).unwrap()).unwrap();
        assert_eq!(
            report["schema_version"],
            "pocketfox.environment-matrix-report.v1"
        );
        assert_eq!(report["environments"].as_array().unwrap().len(), 2);
        assert_eq!(report["environments"][0]["name"], "First");
        assert_eq!(report["environments"][1]["name"], "Second");
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn run_collection_accepts_multiple_environments_without_iteration_data() {
        let listeners = [
            TcpListener::bind("127.0.0.1:0").unwrap(),
            TcpListener::bind("127.0.0.1:0").unwrap(),
        ];
        let addresses = listeners
            .iter()
            .map(|listener| listener.local_addr().unwrap())
            .collect::<Vec<_>>();
        let server = thread::spawn(move || {
            listeners
                .into_iter()
                .map(|listener| {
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
                            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .unwrap();
                    String::from_utf8_lossy(&request)
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .to_owned()
                })
                .collect::<Vec<_>>()
        });
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-matrix-single-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Environment matrix without data").unwrap();
        let request = SavedRequest {
            id: "resource".into(),
            name: "Resource".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "http://{{host}}/resource".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        for (index, name) in ["First", "Second"].into_iter().enumerate() {
            let mut environment =
                pocketfox_core::create_collection_environment(&collection.path, name).unwrap();
            environment.profile.variables =
                vec![NameValue::new("host", addresses[index].to_string())];
            pocketfox_core::save_collection_environment(
                &collection.path,
                &environment.profile,
                &environment.snapshot,
            )
            .unwrap();
        }
        let report_path = root.join("matrix.json");

        run_saved_collection(
            [
                collection.id.as_str(),
                root.to_str().unwrap(),
                "--environment",
                "First",
                "--environment",
                "Second",
                "--report-json",
                report_path.to_str().unwrap(),
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .await
        .unwrap();

        assert_eq!(
            server.join().unwrap(),
            ["GET /resource HTTP/1.1", "GET /resource HTTP/1.1"]
        );
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(&report_path).unwrap()).unwrap();
        assert_eq!(report["environments"].as_array().unwrap().len(), 2);
        assert_eq!(
            report["environments"][0]["run"]["schema_version"],
            "pocketfox.run-report.v1"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn run_collection_data_file_accepts_report_options() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-data-reports-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let collection = create_collection(&root, "Data report CLI").unwrap();
        save_collection_request(
            &collection.path,
            &SavedRequest {
                id: "report-request".into(),
                name: "Report request".into(),
                description: String::new(),
                tags: Vec::new(),
                method: "GET".into(),
                url: format!("http://{address}/"),
                query_params: Vec::new(),
                path_params: Vec::new(),
                headers: Vec::new(),
                body: SavedRequestBody::Empty,
                pre_request_script: String::new(),
                post_response_script: String::new(),
                timeout_ms: None,
                follow_redirects: None,
                max_redirects: None,
                verify_tls_certificates: None,
                strip_sensitive_headers_on_cross_origin: None,
                additional_sensitive_headers: Vec::new(),
                authorization: Default::default(),
                record_history: false,
                snapshot: String::new(),
            },
            None,
        )
        .unwrap();
        let data_path = root.join("rows.json");
        fs::write(&data_path, r#"[{"iteration":"one"}]"#).unwrap();
        let server = thread::spawn(move || {
            (0..4)
                .map(|_| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut bytes = Vec::new();
                    let mut chunk = [0; 1024];
                    loop {
                        let read = stream.read(&mut chunk).unwrap();
                        bytes.extend_from_slice(&chunk[..read]);
                        if read == 0 || bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                            break;
                        }
                    }
                    stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        )
                        .unwrap();
                    String::from_utf8_lossy(&bytes).into_owned()
                })
                .collect::<Vec<_>>()
        });

        for (flag, extension) in [
            ("--report-json", "json"),
            ("--report-jsonl", "jsonl"),
            ("--report-junit", "xml"),
            ("--report-html", "html"),
        ] {
            let report_path = root.join(format!("run.{extension}"));
            run_saved_collection(
                [
                    collection.id.as_str(),
                    root.to_str().unwrap(),
                    "--data-file",
                    data_path.to_str().unwrap(),
                    flag,
                    report_path.to_str().unwrap(),
                ]
                .into_iter()
                .map(str::to_owned),
            )
            .await
            .unwrap();

            let report = fs::read_to_string(&report_path).unwrap();
            assert!(!report.is_empty());
            match extension {
                "json" => {
                    let value: serde_json::Value = serde_json::from_str(&report).unwrap();
                    assert_eq!(value["schema_version"], "pocketfox.data-run-report.v1");
                    assert_eq!(value["processed_rows"], 1);
                }
                "jsonl" => {
                    let first: serde_json::Value =
                        serde_json::from_str(report.lines().next().unwrap()).unwrap();
                    assert_eq!(first["schema_version"], "pocketfox.data-run-report.v1");
                }
                "xml" => assert!(report.contains("<testsuite")),
                "html" => assert!(report.contains("Data-driven collection run")),
                _ => unreachable!(),
            }
        }
        assert!(
            server
                .join()
                .unwrap()
                .iter()
                .all(|request| request.starts_with("GET / HTTP/1.1"))
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn run_collection_writes_a_junit_report_for_a_preflight_failure() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-junit-report-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "JUnit report").unwrap();
        let request = SavedRequest {
            id: "broken-json".into(),
            name: "Private request title".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Raw {
                text: "{".into(),
                content_type: "application/json".into(),
            },
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        let report_path = root.join("run-report.xml");
        let result = run_saved_collection(
            [
                collection.id.as_str(),
                root.to_str().unwrap(),
                "--request",
                request.id.as_str(),
                "--report-junit",
                report_path.to_str().unwrap(),
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .await;
        assert_eq!(result.unwrap_err().to_string(), "collection run failed");
        let report = fs::read_to_string(&report_path).unwrap();
        assert!(report.contains("<testsuites"));
        assert!(report.contains("request_id\" value=\"broken-json\""));
        assert!(!report.contains("Private request title"));
        assert!(!report.contains("request body validation failed"));
        let html_path = root.join("run-report.html");
        let html_result = run_saved_collection(
            [
                collection.id.as_str(),
                root.to_str().unwrap(),
                "--request",
                request.id.as_str(),
                "--report-html",
                html_path.to_str().unwrap(),
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .await;
        assert_eq!(
            html_result.unwrap_err().to_string(),
            "collection run failed"
        );
        let html = fs::read_to_string(&html_path).unwrap();
        assert!(html.starts_with("<!doctype html>"));
        assert!(!html.contains("<script"));
        assert!(!html.contains("Private request title"));
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn run_collection_rejects_combining_folder_and_request_selection() {
        let error = run_saved_collection(
            ["example", "--request", "request-1", "--folder", "folder-1"]
                .into_iter()
                .map(str::to_owned),
        )
        .await
        .unwrap_err();

        assert_eq!(
            error.to_string(),
            "--folder cannot be combined with request selectors"
        );
    }

    #[tokio::test]
    async fn run_collection_requires_a_single_report_format() {
        let error = run_saved_collection(
            [
                "example",
                "--report-json",
                "one.json",
                "--report-html",
                "two.html",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .await
        .unwrap_err();
        assert_eq!(error.to_string(), "choose only one report format option");
    }

    #[tokio::test]
    async fn report_reveal_requires_an_output_and_explicit_confirmation_before_execution() {
        let error = run_saved_collection(
            [
                "example",
                "--report-json",
                "report.json",
                "--report-include-response-body",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .await
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "including sensitive report data requires explicit reveal_sensitive permission"
        );

        let error = run_saved_collection(
            ["example", "--report-reveal-sensitive"]
                .into_iter()
                .map(str::to_owned),
        )
        .await
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "report data options require a --report-* output option"
        );
    }

    #[tokio::test]
    async fn cli_report_policy_exports_selected_data_only_after_explicit_reveal() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-report-policy-{}-{}",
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
            let mut bytes = Vec::new();
            let mut chunk = [0; 1024];
            loop {
                let read = stream.read(&mut chunk).unwrap();
                bytes.extend_from_slice(&chunk[..read]);
                if read == 0 || bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\nresponse-secret")
                .unwrap();
        });
        let collection = create_collection(&root, "Report policy").unwrap();
        let request = SavedRequest {
            id: "report-request".into(),
            name: "Report request".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: format!("http://{address}/report"),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: vec![NameValue::new("X-Trace", "header-secret")],
            body: SavedRequestBody::Raw {
                text: "request-secret".into(),
                content_type: "text/plain".into(),
            },
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: false,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        let report_path = root.join("revealed.json");

        run_saved_collection(
            [
                collection.id.as_str(),
                root.to_str().unwrap(),
                "--request",
                request.id.as_str(),
                "--env-var",
                "sample=variable-secret",
                "--report-json",
                report_path.to_str().unwrap(),
                "--report-include-request-body",
                "--report-include-response-body",
                "--report-include-headers",
                "--report-exclude-header",
                "authorization",
                "--report-include-variables",
                "--report-reveal-sensitive",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .await
        .unwrap();
        server.join().unwrap();

        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(&report_path).unwrap()).unwrap();
        let step = &report["iteration"]["steps"][0];
        let sensitive = &step["sensitive_data"];
        assert_eq!(sensitive["request_body_base64"], "cmVxdWVzdC1zZWNyZXQ=");
        assert_eq!(sensitive["response_body_base64"], "cmVzcG9uc2Utc2VjcmV0");
        assert_eq!(sensitive["variables"]["sample"], "variable-secret");
        assert!(
            sensitive["request_headers"]
                .to_string()
                .contains("aGVhZGVyLXNlY3JldA==")
        );
        assert_eq!(report["policy"]["reveal_sensitive"], true);
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn run_collection_rejects_an_empty_folder_scope_before_execution() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-empty-folder-run-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = pocketfox_core::create_collection(&root, "Runner CLI").unwrap();
        let folder_id =
            pocketfox_core::create_collection_folder(&collection.path, None, "Empty").unwrap();

        let error = run_saved_collection(
            [
                collection.id.as_str(),
                root.to_str().unwrap(),
                "--folder",
                folder_id.as_str(),
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .await
        .unwrap_err();

        assert_eq!(
            error.to_string(),
            format!("folder `{folder_id}` contains no saved requests")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn workspace_command_links_an_existing_collection_without_copying_it() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("pocketfox-cli-link-{}-{stamp}", std::process::id()));
        let collection = root.join("project/.pocketfox/api");
        let workspace = root.join("workspace");
        std::fs::create_dir_all(&collection).unwrap();
        std::fs::write(
            collection.join("collection.json"),
            r#"{"kind":"collection","schema_version":1,"id":"project-api","name":"Project API","requests":[]}"#,
        )
        .unwrap();
        let original = std::fs::read(collection.join("collection.json")).unwrap();

        run_workspace(
            "link-collection",
            [
                collection.display().to_string(),
                workspace.display().to_string(),
            ]
            .into_iter(),
        )
        .unwrap();
        let registered = open_workspace(&workspace).unwrap();
        assert_eq!(registered.collections.len(), 1);
        assert_eq!(registered.collections[0].id, "project-api");
        assert_eq!(
            registered.collections[0].path,
            std::fs::canonicalize(&collection).unwrap()
        );
        assert_eq!(
            registered.collections[0].availability,
            pocketfox_core::CollectionAvailability::Available
        );
        assert_eq!(
            std::fs::read(collection.join("collection.json")).unwrap(),
            original
        );
        assert!(
            run_workspace(
                "link-collection",
                [
                    collection.display().to_string(),
                    workspace.display().to_string()
                ]
                .into_iter(),
            )
            .is_err()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn workspace_commands_manage_collection_environments_through_core() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-environments-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        run_workspace(
            "create-collection",
            ["API".into(), root.display().to_string()].into_iter(),
        )
        .unwrap();
        run_workspace(
            "create-environment",
            ["api".into(), "Staging".into(), root.display().to_string()].into_iter(),
        )
        .unwrap();
        let environment =
            pocketfox_core::list_collection_environments(root.join("collections/api.pfox"))
                .unwrap()
                .remove(0);
        run_workspace(
            "set-environment-variable",
            [
                "api".into(),
                environment.id.clone(),
                "base_url".into(),
                "https://staging.example.test".into(),
                root.display().to_string(),
            ]
            .into_iter(),
        )
        .unwrap();
        let loaded = pocketfox_core::load_collection_environment(
            root.join("collections/api.pfox"),
            &environment.id,
        )
        .unwrap();
        assert_eq!(
            loaded.profile.variables[0].value,
            "https://staging.example.test"
        );
        run_workspace(
            "delete-environment",
            ["api".into(), environment.id, root.display().to_string()].into_iter(),
        )
        .unwrap();
        assert!(
            pocketfox_core::list_collection_environments(root.join("collections/api.pfox"))
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn workspace_command_updates_request_description_and_tags_through_core() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-request-metadata-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        run_workspace(
            "create-collection",
            ["API".into(), root.display().to_string()].into_iter(),
        )
        .unwrap();
        let collection = root.join("collections/api.pfox");
        let request = SavedRequest {
            id: "health".into(),
            name: "Health check".into(),
            description: "Old description".into(),
            tags: vec!["old".into()],
            method: "GET".into(),
            url: "https://api.example.test/health".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection, &request, None).unwrap();

        run_workspace(
            "set-request-metadata",
            [
                "api".into(),
                "health".into(),
                root.display().to_string(),
                "--description".into(),
                "Returns API status.".into(),
                "--tag".into(),
                "health".into(),
                "--tag".into(),
                " smoke ".into(),
                "--tag".into(),
                "HEALTH".into(),
                "--record-history".into(),
                "false".into(),
            ]
            .into_iter(),
        )
        .unwrap();
        let loaded = load_collection_request(&collection, "health").unwrap();
        assert_eq!(loaded.description, "Returns API status.");
        assert_eq!(loaded.tags, ["health", "smoke"]);
        assert!(!loaded.record_history);

        let strict_error = run_workspace(
            "set-request-metadata",
            [
                "api".into(),
                "health".into(),
                root.display().to_string(),
                "--description".into(),
                "mongodb://pocketfox:long-password@db.example.test/app".into(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .unwrap_err()
        .to_string();
        assert!(strict_error.contains("strict write blocked"));
        assert!(strict_error.contains("$/description"));
        assert!(!strict_error.contains("long-password"));
        assert_eq!(
            load_collection_request(&collection, "health")
                .unwrap()
                .description,
            "Returns API status."
        );

        run_workspace(
            "set-request-metadata",
            [
                "api".into(),
                "health".into(),
                root.display().to_string(),
                "--clear-tags".into(),
            ]
            .into_iter(),
        )
        .unwrap();
        assert!(
            load_collection_request(&collection, "health")
                .unwrap()
                .tags
                .is_empty()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn workspace_command_updates_collection_and_folder_metadata_through_core() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-collection-metadata-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        run_workspace(
            "create-collection",
            ["API".into(), root.display().to_string()].into_iter(),
        )
        .unwrap();
        let collection = root.join("collections/api.pfox");
        let folder_id =
            pocketfox_core::create_collection_folder(&collection, None, "Auth").unwrap();
        run_workspace(
            "set-collection-metadata",
            [
                "api".into(),
                root.display().to_string(),
                "--description".into(),
                "Shared API notes".into(),
                "--tag".into(),
                "internal".into(),
            ]
            .into_iter(),
        )
        .unwrap();
        let collection_metadata =
            pocketfox_core::load_collection_entity_metadata(&collection, None).unwrap();
        assert_eq!(collection_metadata.description, "Shared API notes");
        assert_eq!(collection_metadata.tags, ["internal"]);

        run_workspace(
            "set-collection-metadata",
            [
                "api".into(),
                root.display().to_string(),
                "--folder".into(),
                folder_id.clone(),
                "--description".into(),
                "Authorization endpoints".into(),
                "--tag".into(),
                "security".into(),
            ]
            .into_iter(),
        )
        .unwrap();
        let folder_metadata =
            pocketfox_core::load_collection_entity_metadata(&collection, Some(&folder_id)).unwrap();
        assert_eq!(folder_metadata.description, "Authorization endpoints");
        assert_eq!(folder_metadata.tags, ["security"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn edit_tags_shows_preview_and_requires_confirmation_before_writing() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-tag-preview-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        run_workspace(
            "create-collection",
            ["API".into(), root.display().to_string()].into_iter(),
        )
        .unwrap();
        let collection = root.join("collections/api.pfox");
        let request = SavedRequest {
            id: "health".into(),
            name: "Health".into(),
            description: String::new(),
            tags: vec!["old".into()],
            method: "GET".into(),
            url: "https://api.example.test/health".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection, &request, None).unwrap();
        let preview_args = || {
            [
                root.display().to_string(),
                "--collection".into(),
                "api".into(),
                "--type".into(),
                "request".into(),
                "--remove".into(),
                "old".into(),
                "--add".into(),
                "smoke".into(),
            ]
        };
        run_workspace("edit-tags", preview_args().into_iter()).unwrap();
        assert_eq!(
            load_collection_request(&collection, "health").unwrap().tags,
            ["old"]
        );
        run_workspace(
            "edit-tags",
            preview_args().into_iter().chain(["--yes".into()]),
        )
        .unwrap();
        assert_eq!(
            load_collection_request(&collection, "health").unwrap().tags,
            ["smoke"]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn saved_request_uses_shared_core_preparation() {
        let saved = SavedRequest {
            id: "create-item".into(),
            name: "Create item".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test/items".into(),
            query_params: vec![NameValue::new("source", "cli")],
            path_params: Vec::new(),
            headers: vec![NameValue::new("X-Client", "PocketFox")],
            body: SavedRequestBody::Raw {
                text: "{\"name\":\"fox\"}".into(),
                content_type: "application/json".into(),
            },
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: Some(4_000),
            follow_redirects: Some(false),
            max_redirects: Some(3),
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: Some(false),
            additional_sensitive_headers: vec!["X-Private".into()],
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        let request =
            prepare_saved_http_request_with_variables(saved, &VariableScopes::default()).unwrap();
        assert_eq!(request.method, pocketfox_core::HttpMethod::Post);
        assert_eq!(request.timeout, std::time::Duration::from_millis(4_000));
        assert!(!request.follow_redirects);
        assert_eq!(request.max_redirects, 3);
        assert!(!request.strip_sensitive_headers_on_cross_origin);
        assert!(request.sensitive_headers.contains(&"X-Private".into()));
        assert_eq!(request.query[0].value, "cli");
        assert_eq!(request.body.unwrap().0, br#"{"name":"fox"}"#);
        assert!(request.headers.iter().any(|header| {
            header.name == "Content-Type" && header.value == b"application/json"
        }));
    }

    #[test]
    fn saved_graphql_request_uses_shared_core_preparation() {
        let saved = SavedRequest {
            id: "lookup-user".into(),
            name: "Lookup user".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test/graphql".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Graphql {
                document: "query Lookup($id: ID!) { user(id: $id) { id } }".into(),
                variables: r#"{"id":"{{user_id}}"}"#.into(),
                operation_name: Some("Lookup".into()),
            },
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        let mut scopes = VariableScopes::default();
        scopes.environment.insert(
            "user_id".into(),
            VariableDefinition::from_source("42", "test environment"),
        );
        let request = prepare_saved_http_request_with_variables(saved, &scopes).unwrap();
        assert_eq!(request.method, pocketfox_core::HttpMethod::Post);
        let payload: serde_json::Value = serde_json::from_slice(&request.body.unwrap().0).unwrap();
        assert_eq!(
            payload["query"],
            "query Lookup($id: ID!) { user(id: $id) { id } }"
        );
        assert_eq!(payload["variables"]["id"], "42");
        assert_eq!(payload["operationName"], "Lookup");
        assert!(request.headers.iter().any(|header| {
            header.name == "Content-Type" && header.value == b"application/json"
        }));
    }

    #[tokio::test]
    async fn invalid_saved_request_records_validation_history_without_error_text() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-validation-history-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Validation").unwrap();
        save_collection_request(
            &collection.path,
            &SavedRequest {
                id: "invalid-request".into(),
                name: "Invalid request".into(),
                description: String::new(),
                tags: Vec::new(),
                method: "GET".into(),
                url: "not a URL".into(),
                query_params: Vec::new(),
                path_params: Vec::new(),
                headers: Vec::new(),
                body: SavedRequestBody::Empty,
                pre_request_script: String::new(),
                post_response_script: String::new(),
                timeout_ms: None,
                follow_redirects: None,
                max_redirects: None,
                verify_tls_certificates: None,
                strip_sensitive_headers_on_cross_origin: None,
                additional_sensitive_headers: Vec::new(),
                authorization: Default::default(),
                record_history: true,
                snapshot: String::new(),
            },
            None,
        )
        .unwrap();

        assert!(
            run_saved_request(
                [
                    collection.id.as_str(),
                    "invalid-request",
                    root.to_str().unwrap(),
                ]
                .into_iter()
                .map(str::to_owned),
            )
            .await
            .is_err()
        );
        let history = pocketfox_core::list_execution_history(
            &root,
            Some(&collection.id),
            Some("invalid-request"),
        )
        .unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(
            history[0].result,
            pocketfox_core::ExecutionHistoryResult::ValidationError
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn unresolved_saved_request_returns_variable_exit_category_before_transport() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-variable-preflight-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Variables").unwrap();
        save_collection_request(
            &collection.path,
            &SavedRequest {
                id: "missing-vars".into(),
                name: "Missing variables".into(),
                description: String::new(),
                tags: Vec::new(),
                method: "GET".into(),
                url: "http://{{missing_host}}/items/{{missing_id}}".into(),
                query_params: Vec::new(),
                path_params: Vec::new(),
                headers: Vec::new(),
                body: SavedRequestBody::Empty,
                pre_request_script: String::new(),
                post_response_script: String::new(),
                timeout_ms: None,
                follow_redirects: None,
                max_redirects: None,
                verify_tls_certificates: None,
                strip_sensitive_headers_on_cross_origin: None,
                additional_sensitive_headers: Vec::new(),
                authorization: Default::default(),
                record_history: false,
                snapshot: String::new(),
            },
            None,
        )
        .unwrap();

        let error = run_saved_request(
            [
                collection.id.as_str(),
                "missing-vars",
                root.to_str().unwrap(),
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .await
        .unwrap_err();

        assert!(error.to_string().contains("missing_host"));
        assert!(error.to_string().contains("missing_id"));
        assert_eq!(
            process_exit_code(error.as_ref()),
            super::ExitCode::VariableResolutionError as i32
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn event_output_options_are_removed_before_saved_request_option_parsing() {
        let mut args = vec![
            "--events-stderr".into(),
            "--events-jsonl".into(),
            "events.jsonl".into(),
            "--environment".into(),
            "dev".into(),
        ];
        assert!(take_flag(&mut args, "--events-stderr").unwrap());
        assert_eq!(
            take_option_value(&mut args, "--events-jsonl").unwrap(),
            Some("events.jsonl".into())
        );
        assert_eq!(args, ["--environment", "dev"]);
    }

    #[test]
    fn large_file_preflight_json_flag_is_consumed_without_affecting_other_options() {
        let mut args = vec![
            "--large-file-preflight-json".into(),
            "--request".into(),
            "request-1".into(),
        ];
        assert!(take_flag(&mut args, "--large-file-preflight-json").unwrap());
        assert_eq!(args, ["--request", "request-1"]);
    }

    #[tokio::test]
    async fn large_file_preflight_json_returns_before_sending_request() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-large-file-preflight-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Large file preflight").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let body_path = root.join("large-payload.bin");
        fs::File::create(&body_path)
            .unwrap()
            .set_len(10 * 1024 * 1024)
            .unwrap();
        let reference = pocketfox_core::register_local_request_file(&root, &body_path).unwrap();
        let request = SavedRequest {
            id: "upload".into(),
            name: "Upload".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: format!("http://{}/upload", listener.local_addr().unwrap()),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            authorization: Default::default(),
            body: SavedRequestBody::BinaryFile {
                reference,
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

        run_saved_collection(
            [
                collection.id.as_str(),
                root.to_str().unwrap(),
                "--request",
                "upload",
                "--large-file-preflight-json",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .await
        .unwrap();

        assert!(matches!(
            listener.accept(),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock
        ));
        let warning = pocketfox_core::RequestFileWarning {
            request_id: Some("upload".into()),
            request_name: Some("Upload".into()),
            field_name: None,
            reference_path: body_path.display().to_string(),
            file_name: "large-payload.bin".into(),
            size_bytes: 10 * 1024 * 1024,
            threshold_mib: 10,
            exceeds_github_warning: false,
            exceeds_github_limit: false,
        };
        let output = large_file_preflight_json(&[warning]).unwrap();
        let output: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(output["schema_version"], 1);
        assert_eq!(output["warnings"][0]["request_id"], "upload");
        assert_eq!(output["warnings"][0]["size_bytes"], 10 * 1024 * 1024);
        assert_eq!(
            output["warnings"][0]["reference_path"],
            body_path.display().to_string()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn jsonl_event_export_writes_one_versioned_event_per_line() {
        let path = std::env::temp_dir().join(format!(
            "pocketfox-events-{}-{}.jsonl",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let event = pocketfox_core::NetworkEvent {
            timestamp_unix_ms: 123,
            correlation_id: "execution-1".into(),
            level: pocketfox_core::NetworkEventLevel::Info,
            component: pocketfox_core::NetworkEventComponent::Transport,
            message: "HTTP response received".into(),
            fields: BTreeMap::from([("status".into(), "200".into())]),
        };
        write_network_events_jsonl(&path, &[event]).unwrap();
        let contents = fs::read_to_string(&path).unwrap();
        assert_eq!(contents.lines().count(), 1);
        assert!(contents.contains("\"schema_version\":1"));
        assert!(contents.contains("\"correlation_id\":\"execution-1\""));
        assert!(!contents.contains("body"));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn jsonl_event_export_refuses_to_overwrite_existing_file() {
        let path = std::env::temp_dir().join(format!(
            "pocketfox-events-existing-{}-{}.jsonl",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let existing_contents = b"keep existing diagnostics\n";
        fs::write(&path, existing_contents).unwrap();

        assert!(write_network_events_jsonl(&path, &[]).is_err());
        assert_eq!(fs::read(&path).unwrap(), existing_contents);

        fs::remove_file(path).unwrap();
    }

    #[test]
    fn transient_cli_text_uses_shared_content_type_charset() {
        let parsed = super::request_args::parse_request_args(
            "POST".into(),
            "https://example.test/items".into(),
            [
                "--body".into(),
                "café".into(),
                "--content-type".into(),
                "text/plain; charset=windows-1252".into(),
            ]
            .into_iter(),
        )
        .unwrap();

        let request = super::prepare_transient_http_request(parsed).unwrap();
        assert_eq!(request.body.unwrap().0, b"caf\xe9");
    }

    #[test]
    fn saved_request_overrides_parse_into_environment_and_workspace_scopes() {
        let SavedRequestOptions {
            workspace_path: path,
            environment_id,
            scopes,
            ..
        } = parse_saved_request_options(
            [
                "--env-var".into(),
                "base=https://env.test?a=b".into(),
                "--global-var".into(),
                "base=https://global.test".into(),
                "--env-var".into(),
                "token=last".into(),
            ]
            .into_iter(),
        )
        .unwrap();

        assert_eq!(path, None);
        assert_eq!(environment_id, None);
        assert_eq!(scopes.environment["base"].value, "https://env.test?a=b");
        assert_eq!(scopes.workspace["base"].value, "https://global.test");
        assert_eq!(scopes.environment["token"].value, "last");
        assert_eq!(
            scopes.environment["base"].source.as_deref(),
            Some("CLI --env-var")
        );
    }

    #[test]
    fn saved_request_override_parser_accepts_workspace_path_before_flags() {
        let SavedRequestOptions {
            workspace_path: path,
            environment_id,
            scopes,
            ..
        } = parse_saved_request_options(
            [
                "./workspace".into(),
                "--env-var".into(),
                "host=api.example.test".into(),
            ]
            .into_iter(),
        )
        .unwrap();

        assert_eq!(path, Some(PathBuf::from("./workspace")));
        assert_eq!(environment_id, None);
        assert_eq!(scopes.environment["host"].value, "api.example.test");
    }

    #[test]
    fn selected_environment_profile_is_loaded_before_cli_overrides() {
        let mut scopes = VariableScopes::default();
        let profile = EnvironmentProfile {
            id: "staging".into(),
            name: "Staging".into(),
            variables: vec![
                NameValue::new("host", "staging.example.test"),
                NameValue {
                    name: "disabled".into(),
                    value: "ignored".into(),
                    description: String::new(),
                    enabled: false,
                },
            ],
        };
        apply_environment_profile(&mut scopes, &profile);
        scopes.environment.insert(
            "host".into(),
            VariableDefinition::from_source("override.example.test", "CLI --env-var"),
        );
        assert_eq!(scopes.environment["host"].value, "override.example.test");
        assert!(!scopes.environment.contains_key("disabled"));
    }

    #[test]
    fn saved_request_parser_accepts_selected_environment() {
        let SavedRequestOptions {
            workspace_path: path,
            environment_id,
            scopes,
            ..
        } = parse_saved_request_options(
            [
                "--environment".into(),
                "staging".into(),
                "--env-var".into(),
                "host=override.test".into(),
            ]
            .into_iter(),
        )
        .unwrap();
        assert_eq!(path, None);
        assert_eq!(environment_id.as_deref(), Some("staging"));
        assert_eq!(scopes.environment["host"].value, "override.test");
    }

    #[test]
    fn repeated_environment_options_are_removed_in_order() {
        let mut args = vec![
            "--environment".into(),
            "staging".into(),
            "--env-var".into(),
            "token=override".into(),
            "--allow-cookie-domain".into(),
            "example.com".into(),
            "--environment".into(),
            "production".into(),
            "--allow-cookie-domain".into(),
            "api.example.net".into(),
        ];
        assert_eq!(
            take_repeated_option_values(&mut args, "--environment").unwrap(),
            ["staging", "production"]
        );
        assert_eq!(
            take_repeated_option_values(&mut args, "--allow-cookie-domain").unwrap(),
            ["example.com", "api.example.net"]
        );
        assert_eq!(args, ["--env-var", "token=override"]);
        assert!(
            take_repeated_option_values(&mut vec!["--environment".into()], "--environment")
                .is_err()
        );
    }

    #[test]
    fn saved_request_parser_applies_redirect_overrides() {
        let SavedRequestOptions { transport, .. } = parse_saved_request_options(
            [
                "--no-follow-redirects".into(),
                "--max-redirects".into(),
                "2".into(),
                "--insecure".into(),
                "--sensitive-header".into(),
                "X-Api-Key".into(),
            ]
            .into_iter(),
        )
        .unwrap();
        let mut request = HttpRequest::new(HttpMethod::Get, "https://example.test");
        transport.apply(&mut request);

        assert!(!request.follow_redirects);
        assert!(!request.verify_tls_certificates);
        assert_eq!(request.max_redirects, 2);
        assert!(
            request
                .sensitive_headers
                .iter()
                .any(|name| name == "X-Api-Key")
        );
    }

    #[test]
    fn redirect_diagnostics_show_final_url_and_each_requested_url() {
        assert_eq!(
            redirect_diagnostic_lines(
                "https://api.example.test/final",
                &[
                    "http://api.example.test/start".into(),
                    "https://api.example.test/final".into(),
                ]
            ),
            [
                "Final URL: https://api.example.test/final",
                "  1. http://api.example.test/start",
                "  2. https://api.example.test/final",
            ]
        );
        assert!(redirect_diagnostic_lines("https://api.example.test", &[]).is_empty());
    }

    #[test]
    fn saved_request_override_parser_rejects_invalid_assignments() {
        assert!(
            parse_saved_request_options(["--env-var".into(), "=empty".into()].into_iter()).is_err()
        );
        assert!(
            parse_saved_request_options(
                ["--global-var".into(), "missing-equals".into()].into_iter()
            )
            .is_err()
        );
    }

    #[test]
    fn saved_request_preparation_resolves_cli_scopes_before_url_parsing() {
        let saved = SavedRequest {
            id: "templated".into(),
            name: "Templated".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://{{host}}/items".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        let mut scopes = VariableScopes::default();
        scopes
            .environment
            .insert("host".into(), VariableDefinition::new("api.example.test"));

        let request = prepare_saved_http_request_with_variables(saved, &scopes).unwrap();
        assert_eq!(request.url, "https://api.example.test/items");
    }

    #[test]
    fn saved_request_preparation_allows_scripts_for_the_shared_runner() {
        let saved = SavedRequest {
            id: "scripted".into(),
            name: "Scripted".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Empty,
            pre_request_script: "pm.test('x', () => {});".into(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        assert_eq!(
            prepare_saved_http_request_with_variables(saved, &VariableScopes::default())
                .unwrap()
                .method,
            pocketfox_core::HttpMethod::Get
        );
    }

    #[tokio::test]
    async fn strict_response_example_write_blocks_detected_secret_before_example_creation() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            thread,
            time::{SystemTime, UNIX_EPOCH},
        };

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let response_body = b"mongodb://pocketfox:long-password@db.example.test/app".to_vec();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 2048];
            let _ = stream.read(&mut request).unwrap();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                response_body.len()
            )
            .unwrap();
            stream.write_all(&response_body).unwrap();
        });

        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-strict-example-write-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let workspace = pocketfox_core::open_or_create_workspace(&root).unwrap();
        let collection =
            pocketfox_core::create_collection(&workspace.root, "Strict examples").unwrap();
        let request = pocketfox_core::SavedRequest {
            id: "response".into(),
            name: "Response".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: format!("http://{address}/"),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: pocketfox_core::SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: false,
            snapshot: String::new(),
        };
        pocketfox_core::save_collection_request(&collection.path, &request, None).unwrap();

        let error = run_saved_request(
            [
                collection.id.clone(),
                request.id.clone(),
                root.to_string_lossy().into_owned(),
                "--save-example".into(),
                "Response".into(),
                "--confirm-response-body-secrets".into(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("strict write blocked"), "{error}");
        assert!(error.contains("$/response/body"));
        assert!(!error.contains("long-password"));
        assert!(
            pocketfox_core::list_response_examples(&collection.path, &request.id)
                .unwrap()
                .is_empty()
        );
        server.join().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cli_loads_and_executes_a_saved_collection_request() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            thread,
        };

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
                stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .unwrap();
                requests.push(request);
            }
            requests
        });

        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-run-request-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = root.join("collections/demo.pfox");
        std::fs::create_dir_all(collection.join("requests")).unwrap();
        std::fs::write(
            root.join("workspace.json"),
            r#"{"kind":"workspace","name":"Test"}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("collections.json"),
            r#"{"kind":"workspace_collections","collections":[{"id":"demo","name":"Demo","path":"collections/demo.pfox","path_kind":"workspace_relative"}]}"#,
        )
        .unwrap();
        std::fs::write(
            collection.join("collection.json"),
            r#"{"kind":"collection","id":"demo","name":"Demo","requests":[{"id":"health","name":"Health","file":"requests/health.json"}]}"#,
        )
        .unwrap();
        let saved_request = r#"{"kind":"request","schema_version":1,"id":"health","name":"Health","request":{"method":"GET","url":"http://{{host}}/health","query_params":[{"name":"full","value":"{{full}}","enabled":true}],"headers":[],"body":{"kind":"empty"},"settings":{"timeout_ms":120000},"scripts":{"pre_request":"pm.request.headers.add({ key: 'X-Script', value: 'yes' });","post_response":"pm.test('response status', () => { if (pm.response.code !== 200) throw new Error('wrong status'); if (pm.response.text() !== 'ok') throw new Error('wrong body'); });"}}}"#.to_owned();
        let request_file = collection.join("requests/health.json");
        std::fs::write(&request_file, &saved_request).unwrap();
        let saved_request_bytes = std::fs::read(&request_file).unwrap();
        let mut environment =
            pocketfox_core::create_collection_environment(&collection, "Staging").unwrap();
        environment.profile.variables = vec![
            NameValue::new("host", address.to_string()),
            NameValue::new("full", "true"),
        ];
        pocketfox_core::save_collection_environment(
            &collection,
            &environment.profile,
            &environment.snapshot,
        )
        .unwrap();
        assert_eq!(
            load_selected_environment(&collection, "staging")
                .unwrap()
                .profile
                .id,
            "staging"
        );
        assert_eq!(
            load_selected_environment(&collection, "Staging")
                .unwrap()
                .profile
                .id,
            "staging"
        );
        assert_eq!(
            load_selected_environment(&collection, "environments/staging.json")
                .unwrap()
                .profile
                .id,
            "staging"
        );

        let run_args = vec![
            "demo".into(),
            "health".into(),
            root.to_string_lossy().into_owned(),
            "--environment".into(),
            collection
                .join("environments/staging.json")
                .to_string_lossy()
                .into_owned(),
            "--global-var".into(),
            "host=127.0.0.1:1".into(),
            "--env-var".into(),
            "full=false".into(),
        ];
        let mut save_args = run_args.clone();
        save_args.extend([
            "--save-example".into(),
            "Initial".into(),
            "--confirm-response-body-secrets".into(),
            "--events-jsonl".into(),
            root.join("events.jsonl").to_string_lossy().into_owned(),
        ]);
        run_saved_request(save_args.into_iter()).await.unwrap();
        let events = std::fs::read_to_string(root.join("events.jsonl")).unwrap();
        assert!(events.lines().any(|line| {
            let event: serde_json::Value = serde_json::from_str(line).unwrap();
            event["component"] == "storage"
                && event["fields"]["operation"] == "record_execution_history"
                && event["fields"]["outcome"] == "recorded"
        }));
        let examples = pocketfox_core::list_response_examples(&collection, "health").unwrap();
        assert_eq!(examples.len(), 1);
        let example_id = examples[0].id.clone();
        let mut update_args = run_args;
        update_args.extend([
            "--update-example".into(),
            example_id.clone(),
            "--example-name".into(),
            "Updated".into(),
            "--example-description".into(),
            "Refreshed from the current response".into(),
            "--confirm-response-body-secrets".into(),
        ]);
        run_saved_request(update_args.into_iter()).await.unwrap();
        assert_eq!(std::fs::read(&request_file).unwrap(), saved_request_bytes);
        let sent_requests = server.join().unwrap();
        assert_eq!(sent_requests.len(), 2);
        let sent_request = String::from_utf8_lossy(&sent_requests[0]).to_ascii_lowercase();
        assert!(sent_request.starts_with("get /health?full=false http/1.1"));
        assert!(sent_request.contains("x-script: yes"));
        let updated = pocketfox_core::list_response_examples(&collection, "health").unwrap();
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].id, example_id);
        assert_eq!(updated[0].name, "Updated");
        assert_eq!(
            updated[0].description,
            "Refreshed from the current response"
        );
        assert_eq!(
            pocketfox_core::list_execution_history(&root, Some("demo"), Some("health"))
                .unwrap()
                .len(),
            2
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cli_interrupt_drops_the_in_flight_request() {
        let (interrupt_sender, interrupt_receiver) = tokio::sync::oneshot::channel();
        let request_dropped = Arc::new(AtomicBool::new(false));
        let request = DropTrackedRequest(Arc::clone(&request_dropped));
        let interrupt = async move {
            interrupt_receiver
                .await
                .map_err(|error| io::Error::other(error.to_string()))
        };

        interrupt_sender
            .send(())
            .expect("interrupt should be delivered");
        let error = execute_or_cancel(request, interrupt)
            .await
            .expect_err("interrupt should cancel the request");
        assert!(error.downcast_ref::<RequestCancelled>().is_some());
        assert!(request_dropped.load(Ordering::SeqCst));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn sigterm_cancels_stream_and_removes_partial_output() {
        const CHILD_MARKER: &str = "POCKETFOX_SIGTERM_TEST_CHILD";
        if std::env::var_os(CHILD_MARKER).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::sigterm_cancels_stream_and_removes_partial_output",
                    "--nocapture",
                ])
                .env(CHILD_MARKER, "1")
                .output()
                .expect("run isolated SIGTERM test process");
            assert!(
                output.status.success(),
                "isolated SIGTERM test failed:\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let address = listener.local_addr().expect("read test server address");
        let (headers_sent, headers_received) = tokio::sync::oneshot::channel();
        let (release_server, server_released) = std::sync::mpsc::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept request");
            let mut request = [0; 1024];
            let _ = stream.read(&mut request).expect("read request");
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\nConnection: close\r\n\r\npartial")
                .expect("write partial response");
            headers_sent.send(()).expect("notify that response started");
            let _ = server_released.recv();
        });
        let path = std::env::temp_dir().join(format!(
            "pocketfox-cli-cancelled-{}-{}.bin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let application = Application::new().expect("create application");
        let output_path = path.clone();
        let request = HttpRequest::new(HttpMethod::Get, format!("http://{address}/download"));
        let result = tokio::task::LocalSet::new()
            .run_until(async {
                let execution = tokio::task::spawn_local(async move {
                    execute_http_to_output(&application, request, &output_path).await
                });
                tokio::time::timeout(Duration::from_secs(30), headers_received)
                    .await
                    .expect("request should receive partial response headers")
                    .expect("test server should report response headers");
                tokio::time::timeout(Duration::from_secs(30), async {
                    while std::fs::metadata(&path)
                        .map(|metadata| metadata.len())
                        .unwrap_or_default()
                        == 0
                    {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await
                .expect("partial bytes should be written before cancellation");
                let signal = std::process::Command::new("kill")
                    .args(["-TERM", &std::process::id().to_string()])
                    .status()
                    .expect("send SIGTERM to the test process");
                assert!(signal.success());
                execution.await.expect("join request task")
            })
            .await;
        release_server.send(()).expect("release test server");
        server.join().expect("join test server");

        let error = result.expect_err("SIGTERM should cancel the streamed request");
        assert!(error.downcast_ref::<RequestCancelled>().is_some());
        assert!(
            !path.exists(),
            "partial output must be removed after cancellation"
        );
    }
}
