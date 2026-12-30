use crate::{
    Application, IterationDataRow, NameValue, RequestScriptPlan, SavedRequest, ScriptLimits,
    ScriptedHttpExecution, VariableDefinition, VariableScopes, execution_history_summary,
    load_collection_request, load_inherited_script_plan, record_saved_request_execution_history,
    record_saved_request_validation_error,
};
use sha2::{Digest, Sha256};
use std::{
    future::Future,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CollectionRunFailurePolicy {
    FailFast,
    ContinueOnError,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionRunStep {
    pub request: SavedRequest,
    pub source_revision_hash: String,
    pub scripts: RequestScriptPlan,
    request_file_revisions: Vec<RequestFileRevision>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RequestFileRevision {
    reference: crate::RequestFileReference,
    sha256: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionRunPlan {
    run_id: String,
    collection_id: String,
    collection_path: PathBuf,
    steps: Vec<CollectionRunStep>,
    failure_policy: CollectionRunFailurePolicy,
    environment_id: Option<String>,
    variable_scopes: VariableScopes,
}

impl CollectionRunPlan {
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn collection_id(&self) -> &str {
        &self.collection_id
    }

    pub fn collection_path(&self) -> &Path {
        &self.collection_path
    }

    pub fn steps(&self) -> &[CollectionRunStep] {
        &self.steps
    }

    pub fn failure_policy(&self) -> CollectionRunFailurePolicy {
        self.failure_policy
    }

    pub fn with_tls_certificate_verification(mut self, verify: bool) -> Self {
        for step in &mut self.steps {
            step.request.verify_tls_certificates = Some(verify);
        }
        self
    }

    pub fn with_path_parameter_overrides(mut self, overrides: &[NameValue]) -> Self {
        for step in &mut self.steps {
            for override_value in overrides {
                if let Some(parameter) = step
                    .request
                    .path_params
                    .iter_mut()
                    .find(|parameter| parameter.name == override_value.name)
                {
                    parameter.value.clone_from(&override_value.value);
                    parameter.enabled = true;
                } else {
                    step.request.path_params.push(override_value.clone());
                }
            }
        }
        self
    }

    pub fn environment_id(&self) -> Option<&str> {
        self.environment_id.as_deref()
    }

    pub(crate) fn with_iteration_data(&self, row: &IterationDataRow) -> Self {
        let mut plan = self.clone();
        plan.variable_scopes.data.clear();
        plan.variable_scopes.data.extend(
            row.values
                .iter()
                .map(|(name, value)| (name.clone(), VariableDefinition::new(value))),
        );
        plan
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CollectionRunStatus {
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionRunStepResult {
    pub request_id: String,
    pub request_name: String,
    pub source_revision_hash: String,
    pub execution: Result<ScriptedHttpExecution, String>,
    pub failed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionRunResult {
    pub run_id: String,
    pub status: CollectionRunStatus,
    pub steps: Vec<CollectionRunStepResult>,
    pub preflight_issues: Vec<CollectionRunPreflightIssue>,
    pub large_file_warnings: Vec<crate::RequestFileWarning>,
    pub history_warnings: Vec<String>,
    pub variable_scopes: VariableScopes,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionRunPreflightIssue {
    pub request_id: String,
    pub request_name: String,
    pub message: String,
    pub deferred: bool,
    pub partial_request: Option<crate::PartialRequestPlan>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CollectionRunPreflight {
    pub issues: Vec<CollectionRunPreflightIssue>,
    pub large_file_warnings: Vec<crate::RequestFileWarning>,
}

impl CollectionRunPreflight {
    pub fn can_start(&self) -> bool {
        self.issues.iter().all(|issue| issue.deferred)
    }
}

/// Captures selected request snapshots in the exact order supplied by the caller.
pub fn create_collection_run_plan(
    collection_path: impl AsRef<Path>,
    collection_id: impl Into<String>,
    ordered_request_ids: &[String],
    failure_policy: CollectionRunFailurePolicy,
    environment_id: Option<String>,
    variable_scopes: VariableScopes,
) -> Result<CollectionRunPlan, String> {
    let collection_path = collection_path.as_ref().to_path_buf();
    let workspace_root = collection_path
        .ancestors()
        .find(|path| path.join("workspace.json").is_file())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| collection_path.clone());
    create_collection_run_plan_with_workspace_root(
        workspace_root,
        collection_path,
        collection_id,
        ordered_request_ids,
        failure_policy,
        environment_id,
        variable_scopes,
    )
}

/// Captures request snapshots and file asset revisions for an immutable run plan.
pub fn create_collection_run_plan_with_workspace_root(
    workspace_root: impl AsRef<Path>,
    collection_path: impl AsRef<Path>,
    collection_id: impl Into<String>,
    ordered_request_ids: &[String],
    failure_policy: CollectionRunFailurePolicy,
    environment_id: Option<String>,
    variable_scopes: VariableScopes,
) -> Result<CollectionRunPlan, String> {
    if ordered_request_ids.is_empty() {
        return Err("a collection run must include at least one request".into());
    }
    let collection_path = std::fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let mut seen = std::collections::BTreeSet::new();
    let mut steps = Vec::with_capacity(ordered_request_ids.len());
    for request_id in ordered_request_ids {
        if !seen.insert(request_id.as_str()) {
            return Err(format!(
                "request `{request_id}` appears more than once in the run plan"
            ));
        }
        let request = load_collection_request(&collection_path, request_id)?;
        let mut scripts = load_inherited_script_plan(&collection_path, request_id)?;
        scripts.append(
            "request",
            &request.name,
            request.pre_request_script.clone(),
            request.post_response_script.clone(),
        );
        let source_revision_hash = stable_revision_hash(request.snapshot.as_bytes());
        let request_file_revisions =
            request_file_revisions(workspace_root.as_ref(), &collection_path, &request);
        steps.push(CollectionRunStep {
            request,
            source_revision_hash,
            scripts,
            request_file_revisions,
        });
    }
    Ok(CollectionRunPlan {
        run_id: uuid::Uuid::new_v4().to_string(),
        collection_id: collection_id.into(),
        collection_path,
        steps,
        failure_policy,
        environment_id,
        variable_scopes,
    })
}

/// Runs the captured request snapshots sequentially and returns completed outcomes on failure or cancellation.
pub async fn run_collection_plan<C>(
    application: &Application,
    workspace_root: impl AsRef<Path>,
    plan: &CollectionRunPlan,
    cancel: C,
) -> CollectionRunResult
where
    C: Future<Output = ()>,
{
    run_collection_plan_with_script_limits(
        application,
        workspace_root,
        plan,
        ScriptLimits::default(),
        cancel,
    )
    .await
}

/// Runs a collection using the supplied sandbox limits for every script stage.
pub async fn run_collection_plan_with_script_limits<C>(
    application: &Application,
    workspace_root: impl AsRef<Path>,
    plan: &CollectionRunPlan,
    script_limits: ScriptLimits,
    cancel: C,
) -> CollectionRunResult
where
    C: Future<Output = ()>,
{
    let workspace_root = workspace_root.as_ref();
    let mut steps = Vec::with_capacity(plan.steps.len());
    let mut status = CollectionRunStatus::Completed;
    let mut variable_scopes = plan.variable_scopes.clone();
    let mut history_warnings = Vec::new();
    tokio::pin!(cancel);

    let preflight = preflight_collection_run_plan(plan, workspace_root);
    if !preflight.can_start() {
        let steps = preflight
            .issues
            .iter()
            .filter(|issue| !issue.deferred)
            .map(|issue| CollectionRunStepResult {
                request_id: issue.request_id.clone(),
                request_name: issue.request_name.clone(),
                source_revision_hash: plan
                    .steps
                    .iter()
                    .find(|step| step.request.id == issue.request_id)
                    .map(|step| step.source_revision_hash.clone())
                    .unwrap_or_default(),
                execution: Err(issue.message.clone()),
                failed: true,
            })
            .collect();
        return CollectionRunResult {
            run_id: plan.run_id.clone(),
            status: CollectionRunStatus::Failed,
            steps,
            preflight_issues: preflight.issues,
            large_file_warnings: preflight.large_file_warnings,
            history_warnings,
            variable_scopes,
        };
    }

    for step in &plan.steps {
        let pre_request_script = step.scripts.pre_request_source();
        let post_response_script = step.scripts.post_response_source();
        let prepared = verify_request_file_revisions(step, workspace_root, &plan.collection_path)
            .and_then(|()| {
                step.request.prepare_http_request_with_file_context(
                    &variable_scopes,
                    workspace_root,
                    &plan.collection_path,
                )
            });
        let execution = match prepared {
            Ok(prepared) if prepared.body_validation_warning.is_none() => {
                let request = prepared.request;
                tokio::select! {
                    _ = &mut cancel => {
                        status = CollectionRunStatus::Cancelled;
                        break;
                    }
                    result = application.execute_http_with_variable_scopes_and_events_in_session(
                        request,
                        &pre_request_script,
                        &post_response_script,
                        variable_scopes.clone(),
                        script_limits.clone(),
                        None,
                    ) => {
                        variable_scopes = result.variable_scopes.clone();
                        Ok(result)
                    }
                }
            }
            Ok(_) => Err(
                "request body validation failed; correct the saved JSON body before running".into(),
            ),
            Err(error) => Err(error),
        };
        if let Ok(execution) = &execution {
            let summary = execution_history_summary(execution, plan.environment_id());
            if let Err(error) = record_saved_request_execution_history(
                workspace_root,
                &plan.collection_id,
                &step.request.id,
                step.request.record_history,
                summary,
            ) {
                history_warnings.push(format!(
                    "{}: could not save execution history: {error}",
                    step.request.name
                ));
            }
        } else if let Err(error) = record_saved_request_validation_error(
            workspace_root,
            &plan.collection_id,
            &step.request.id,
            step.request.record_history,
            plan.environment_id(),
        ) {
            history_warnings.push(format!(
                "{}: could not save validation history: {error}",
                step.request.name
            ));
        }
        let failed = execution.as_ref().map_or(true, |execution| {
            execution.response.is_err()
                || execution.script_error.is_some()
                || execution.pre_request.as_ref().is_some_and(has_failed_tests)
                || execution
                    .post_response
                    .as_ref()
                    .is_some_and(has_failed_tests)
        });
        steps.push(CollectionRunStepResult {
            request_id: step.request.id.clone(),
            request_name: step.request.name.clone(),
            source_revision_hash: step.source_revision_hash.clone(),
            execution,
            failed,
        });
        if failed {
            status = CollectionRunStatus::Failed;
            if plan.failure_policy == CollectionRunFailurePolicy::FailFast {
                break;
            }
        }
    }
    CollectionRunResult {
        run_id: plan.run_id.clone(),
        status,
        steps,
        preflight_issues: preflight.issues,
        large_file_warnings: preflight.large_file_warnings,
        history_warnings,
        variable_scopes,
    }
}

/// Validates every request that can be checked before runtime scripts or network responses run.
pub fn preflight_collection_run_plan(
    plan: &CollectionRunPlan,
    workspace_root: impl AsRef<Path>,
) -> CollectionRunPreflight {
    let mut issues = Vec::new();
    let mut large_file_warnings = Vec::new();
    let mut scripts_may_define_variables = false;
    for step in &plan.steps {
        if let Err(message) =
            verify_request_file_revisions(step, workspace_root.as_ref(), &plan.collection_path)
        {
            issues.push(CollectionRunPreflightIssue {
                request_id: step.request.id.clone(),
                request_name: step.request.name.clone(),
                message,
                deferred: false,
                partial_request: Some(partial_request_plan(
                    &step.request,
                    workspace_root.as_ref(),
                    &plan.collection_path,
                )),
            });
        }
        let script_can_change_request =
            step.scripts.has_pre_request() || scripts_may_define_variables;
        match step.request.prepare_http_request_with_file_context(
            &plan.variable_scopes,
            workspace_root.as_ref(),
            &plan.collection_path,
        ) {
            Ok(prepared) => {
                for warning in prepared.large_file_warnings {
                    if !large_file_warnings.contains(&warning) {
                        large_file_warnings.push(warning);
                    }
                }
                if let Some(message) = prepared.body_validation_warning {
                    issues.push(CollectionRunPreflightIssue {
                        request_id: step.request.id.clone(),
                        request_name: step.request.name.clone(),
                        message,
                        deferred: false,
                        partial_request: Some(partial_request_plan(
                            &step.request,
                            workspace_root.as_ref(),
                            &plan.collection_path,
                        )),
                    });
                }
            }
            Err(message) => {
                let file_reference_error = message.contains("request file")
                    || message.contains("request file reference")
                    || message.contains("request body file");
                issues.push(CollectionRunPreflightIssue {
                    request_id: step.request.id.clone(),
                    request_name: step.request.name.clone(),
                    message,
                    deferred: script_can_change_request && !file_reference_error,
                    partial_request: Some(partial_request_plan(
                        &step.request,
                        workspace_root.as_ref(),
                        &plan.collection_path,
                    )),
                });
            }
        }
        scripts_may_define_variables |=
            step.scripts.has_pre_request() || !step.scripts.post_response.is_empty();
    }
    CollectionRunPreflight {
        issues,
        large_file_warnings,
    }
}

fn partial_request_plan(
    request: &SavedRequest,
    workspace_root: &Path,
    collection_path: &Path,
) -> crate::PartialRequestPlan {
    crate::PartialRequestPlan::from_draft(
        &request.to_http_request_draft(),
        &request.additional_sensitive_headers,
        false,
    )
    .with_file_checksums(workspace_root, collection_path)
}

fn request_file_revisions(
    workspace_root: &Path,
    collection_path: &Path,
    request: &SavedRequest,
) -> Vec<RequestFileRevision> {
    let references = match &request.body {
        crate::SavedRequestBody::BinaryFile { reference, .. } => vec![reference.clone()],
        crate::SavedRequestBody::Multipart(fields) => fields
            .iter()
            .filter(|field| field.enabled)
            .filter_map(|field| match &field.value {
                crate::MultipartFieldValue::File { reference, .. } => Some(reference.clone()),
                crate::MultipartFieldValue::Text(_) => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    references
        .into_iter()
        .map(|reference| {
            let sha256 = crate::resolve_request_file(workspace_root, collection_path, &reference)
                .ok()
                .and_then(|file| sha256_file(&file.path).ok());
            RequestFileRevision { reference, sha256 }
        })
        .collect()
}

fn verify_request_file_revisions(
    step: &CollectionRunStep,
    workspace_root: &Path,
    collection_path: &Path,
) -> Result<(), String> {
    for revision in &step.request_file_revisions {
        let current =
            crate::resolve_request_file(workspace_root, collection_path, &revision.reference)
                .ok()
                .and_then(|file| sha256_file(&file.path).ok());
        if current != revision.sha256 {
            return Err(format!(
                "request file changed after run plan creation for `{}`",
                step.request.name
            ));
        }
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        std::fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn has_failed_tests(result: &crate::ScriptExecutionResult) -> bool {
    result.tests.iter().any(|test| !test.passed)
}

fn stable_revision_hash(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    });
    format!("fnv1a64:{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::{
        CollectionRunFailurePolicy, CollectionRunStatus, create_collection_run_plan,
        preflight_collection_run_plan, run_collection_plan,
    };
    use crate::{
        Application, NameValue, SavedRequest, SavedRequestBody, create_collection,
        save_collection_request,
    };
    use std::time::{SystemTime, UNIX_EPOCH};

    fn request(id: &str) -> SavedRequest {
        SavedRequest {
            id: id.into(),
            name: id.into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test/".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: vec![NameValue::new("", "")],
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
        }
    }

    fn temp_path(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "pocketfox-run-plan-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn plan_preserves_requested_order_and_captures_revisions() {
        let root = temp_path("order");
        let collection = create_collection(&root, "Runner").unwrap();
        save_collection_request(&collection.path, &request("first"), None).unwrap();
        save_collection_request(&collection.path, &request("second"), None).unwrap();

        let plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["second".into(), "first".into()],
            CollectionRunFailurePolicy::ContinueOnError,
            None,
            Default::default(),
        )
        .unwrap();

        assert_eq!(plan.steps[0].request.id, "second");
        assert_eq!(plan.steps[1].request.id, "first");
        assert_ne!(
            plan.steps[0].source_revision_hash,
            plan.steps[1].source_revision_hash
        );
        assert!(plan.steps[0].source_revision_hash.starts_with("fnv1a64:"));
        assert!(
            create_collection_run_plan(
                &collection.path,
                &collection.id,
                &["first".into(), "first".into()],
                CollectionRunFailurePolicy::FailFast,
                None,
                Default::default(),
            )
            .is_err()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn preflight_rejects_a_file_asset_changed_after_plan_creation() {
        let root = temp_path("stale-file-asset");
        let collection = create_collection(&root, "Runner").unwrap();
        let asset_path = collection
            .path
            .join("request-files")
            .join("upload")
            .join("payload.bin");
        std::fs::create_dir_all(asset_path.parent().unwrap()).unwrap();
        std::fs::write(&asset_path, b"before").unwrap();
        let mut upload = request("upload");
        upload.headers.clear();
        upload.body = SavedRequestBody::BinaryFile {
            reference: crate::RequestFileReference::CollectionAsset {
                path: "request-files/upload/payload.bin".into(),
            },
            content_type: "application/octet-stream".into(),
        };
        save_collection_request(&collection.path, &upload, None).unwrap();
        let plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["upload".into()],
            CollectionRunFailurePolicy::FailFast,
            None,
            Default::default(),
        )
        .unwrap();
        std::fs::write(&asset_path, b"changed after planning").unwrap();

        let preflight = preflight_collection_run_plan(&plan, &root);

        assert!(!preflight.can_start());
        assert!(preflight.issues.iter().any(|issue| {
            issue.request_id == "upload"
                && issue
                    .message
                    .contains("request file changed after run plan creation")
                && !issue.deferred
        }));

        let mut late_file = request("late-file");
        late_file.headers.clear();
        late_file.body = SavedRequestBody::BinaryFile {
            reference: crate::RequestFileReference::CollectionAsset {
                path: "request-files/late-file/payload.bin".into(),
            },
            content_type: "application/octet-stream".into(),
        };
        save_collection_request(&collection.path, &late_file, None).unwrap();
        let late_plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["late-file".into()],
            CollectionRunFailurePolicy::FailFast,
            None,
            Default::default(),
        )
        .unwrap();
        let late_asset_path = collection
            .path
            .join("request-files")
            .join("late-file")
            .join("payload.bin");
        std::fs::create_dir_all(late_asset_path.parent().unwrap()).unwrap();
        std::fs::write(&late_asset_path, b"appeared after planning").unwrap();
        let late_preflight = preflight_collection_run_plan(&late_plan, &root);
        assert!(!late_preflight.can_start());
        assert!(late_preflight.issues.iter().any(|issue| {
            issue.request_id == "late-file"
                && issue
                    .message
                    .contains("request file changed after run plan creation")
                && !issue.deferred
        }));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn preflight_preparation_failure_includes_a_redacted_partial_request_plan() {
        let root = temp_path("partial-preview");
        let collection = create_collection(&root, "Runner").unwrap();
        let mut invalid = request("invalid");
        invalid.url = "https://example.test/{{missing}}".into();
        invalid.query_params = vec![NameValue::new("token", "query-secret")];
        invalid.headers = vec![NameValue::new("X-Private", "header-secret")];
        invalid.additional_sensitive_headers = vec!["X-Private".into()];
        save_collection_request(&collection.path, &invalid, None).unwrap();
        let plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["invalid".into()],
            CollectionRunFailurePolicy::FailFast,
            None,
            Default::default(),
        )
        .unwrap();

        let preflight = preflight_collection_run_plan(&plan, &root);
        let issue = preflight.issues.first().unwrap();
        let partial = issue.partial_request.as_ref().unwrap();

        assert_eq!(partial.query[0].value, "••••••");
        assert_eq!(partial.headers[0].value, "••••••");
        assert!(!format!("{partial:?}").contains("query-secret"));
        assert!(!format!("{partial:?}").contains("header-secret"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cancellation_returns_a_partial_result_without_starting_a_request() {
        let root = temp_path("cancel");
        let collection = create_collection(&root, "Runner").unwrap();
        save_collection_request(&collection.path, &request("first"), None).unwrap();
        let plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["first".into()],
            CollectionRunFailurePolicy::FailFast,
            None,
            Default::default(),
        )
        .unwrap();
        let application = Application::new().unwrap();

        let result = run_collection_plan(&application, &root, &plan, async {}).await;

        assert_eq!(result.status, CollectionRunStatus::Cancelled);
        assert!(result.steps.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn failure_policy_controls_whether_later_script_errors_are_reported() {
        let root = temp_path("failure-policy");
        let collection = create_collection(&root, "Runner").unwrap();
        let mut first = request("first");
        first.pre_request_script = "throw new Error('first failed')".into();
        let mut second = request("second");
        second.pre_request_script = "throw new Error('second failed')".into();
        save_collection_request(&collection.path, &first, None).unwrap();
        save_collection_request(&collection.path, &second, None).unwrap();
        let application = Application::new().unwrap();

        let fail_fast = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["first".into(), "second".into()],
            CollectionRunFailurePolicy::FailFast,
            None,
            Default::default(),
        )
        .unwrap();
        let failed =
            run_collection_plan(&application, &root, &fail_fast, std::future::pending()).await;
        assert_eq!(failed.status, CollectionRunStatus::Failed);
        assert_eq!(failed.steps.len(), 1);
        assert_eq!(
            crate::list_execution_history(&root, Some(&collection.id), Some("first"))
                .unwrap()
                .len(),
            1
        );

        let continue_on_error = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["first".into(), "second".into()],
            CollectionRunFailurePolicy::ContinueOnError,
            None,
            Default::default(),
        )
        .unwrap();
        let continued = run_collection_plan(
            &application,
            &root,
            &continue_on_error,
            std::future::pending(),
        )
        .await;
        assert_eq!(continued.status, CollectionRunStatus::Failed);
        assert_eq!(continued.steps.len(), 2);
        assert_eq!(
            crate::list_execution_history(&root, Some(&collection.id), None)
                .unwrap()
                .len(),
            3
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn preflight_reports_all_static_request_errors_before_execution() {
        let root = temp_path("preflight");
        let collection = create_collection(&root, "Runner").unwrap();
        let mut first = request("first");
        first.url = "{{missing}}".into();
        let mut second = request("second");
        second.url = "{{missing}}".into();
        save_collection_request(&collection.path, &first, None).unwrap();
        save_collection_request(&collection.path, &second, None).unwrap();
        let plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["first".into(), "second".into()],
            CollectionRunFailurePolicy::FailFast,
            None,
            Default::default(),
        )
        .unwrap();

        let preflight = preflight_collection_run_plan(&plan, &root);

        assert!(!preflight.can_start());
        assert_eq!(preflight.issues.len(), 2);
        assert!(preflight.issues.iter().all(|issue| !issue.deferred));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn preflight_blocks_missing_collection_assets_and_runtime_file_references() {
        let root = temp_path("missing-request-files");
        let collection = create_collection(&root, "Runner").unwrap();
        let mut collection_asset = request("missing-collection-file");
        collection_asset.headers.clear();
        collection_asset.body = SavedRequestBody::BinaryFile {
            reference: crate::RequestFileReference::CollectionAsset {
                path: "request-files/missing-collection-file/payload.bin".into(),
            },
            content_type: "application/octet-stream".into(),
        };
        let mut runtime_file = request("missing-runtime-file");
        runtime_file.headers.clear();
        runtime_file.body = SavedRequestBody::BinaryFile {
            reference: crate::RequestFileReference::Runtime {
                id: "deadbeef".into(),
            },
            content_type: "application/octet-stream".into(),
        };
        save_collection_request(&collection.path, &collection_asset, None).unwrap();
        save_collection_request(&collection.path, &runtime_file, None).unwrap();
        let plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &[
                "missing-collection-file".into(),
                "missing-runtime-file".into(),
            ],
            CollectionRunFailurePolicy::FailFast,
            None,
            Default::default(),
        )
        .unwrap();

        let preflight = preflight_collection_run_plan(&plan, &root);

        assert!(!preflight.can_start());
        let collection_issue = preflight
            .issues
            .iter()
            .find(|issue| issue.request_id == "missing-collection-file")
            .unwrap();
        assert!(
            collection_issue
                .message
                .contains("request-files/missing-collection-file/payload.bin")
        );
        assert!(!collection_issue.deferred);
        let runtime_issue = preflight
            .issues
            .iter()
            .find(|issue| issue.request_id == "missing-runtime-file")
            .unwrap();
        assert!(
            runtime_issue
                .message
                .contains("local request file reference is missing")
        );
        assert!(!runtime_issue.deferred);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn deferred_request_validation_failure_is_saved_to_history() {
        let root = temp_path("deferred-validation-history");
        let collection = create_collection(&root, "Runner").unwrap();
        let mut invalid = request("invalid");
        invalid.url = "{{missing}}".into();
        invalid.pre_request_script = "pm.variables.set('later', 'value')".into();
        save_collection_request(&collection.path, &invalid, None).unwrap();
        let plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["invalid".into()],
            CollectionRunFailurePolicy::ContinueOnError,
            None,
            Default::default(),
        )
        .unwrap();

        let result = run_collection_plan(
            &Application::new().unwrap(),
            &root,
            &plan,
            std::future::pending(),
        )
        .await;

        assert_eq!(result.steps.len(), 1);
        assert!(result.steps[0].execution.is_err());
        let history =
            crate::list_execution_history(&root, Some(&collection.id), Some("invalid")).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(
            history[0].result,
            crate::ExecutionHistoryResult::ValidationError
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn request_history_setting_is_respected_by_collection_runner() {
        let root = temp_path("request-history-opt-out");
        let collection = create_collection(&root, "Runner").unwrap();
        let mut disabled = request("no-history");
        disabled.url = "{{missing}}".into();
        disabled.record_history = false;
        save_collection_request(&collection.path, &disabled, None).unwrap();
        let plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["no-history".into()],
            CollectionRunFailurePolicy::ContinueOnError,
            None,
            Default::default(),
        )
        .unwrap();

        let result = run_collection_plan(
            &Application::new().unwrap(),
            &root,
            &plan,
            std::future::pending(),
        )
        .await;

        assert_eq!(result.steps.len(), 1);
        assert!(result.steps[0].execution.is_err());
        assert!(
            crate::list_execution_history(&root, Some(&collection.id), Some("no-history"))
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
