use crate::{CollectionAvailability, WorkspaceSummary};
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct WorkspaceValidationIssue {
    pub severity: String,
    pub code: String,
    pub collection_id: Option<String>,
    pub request_id: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct WorkspaceValidationReport {
    pub schema_version: u16,
    pub workspace_path: String,
    pub valid: bool,
    pub issues: Vec<WorkspaceValidationIssue>,
}

/// Checks workspace manifests and tracked request, environment, and response-example data.
/// This operation is read-only and never attempts a schema migration.
pub fn validate_workspace(root: impl AsRef<Path>) -> WorkspaceValidationReport {
    let root = root.as_ref();
    let mut report = WorkspaceValidationReport {
        schema_version: 1,
        workspace_path: root.display().to_string(),
        valid: false,
        issues: Vec::new(),
    };
    let workspace = match crate::open_workspace(root) {
        Ok(workspace) => workspace,
        Err(error) => {
            report
                .issues
                .push(issue("invalid_workspace", None, None, error));
            return report;
        }
    };
    report.workspace_path = workspace.root.display().to_string();
    validate_collections(&workspace, &mut report);
    report.valid = report.issues.is_empty();
    report
}

fn validate_collections(workspace: &WorkspaceSummary, report: &mut WorkspaceValidationReport) {
    for collection in &workspace.collections {
        if collection.availability != CollectionAvailability::Available {
            report.issues.push(issue(
                "unavailable_collection",
                Some(&collection.id),
                None,
                collection
                    .error
                    .clone()
                    .unwrap_or_else(|| "collection is unavailable".into()),
            ));
            continue;
        }

        for request in &collection.requests {
            if let Err(error) = crate::load_collection_request(&collection.path, &request.id) {
                report.issues.push(issue(
                    "invalid_request",
                    Some(&collection.id),
                    Some(&request.id),
                    error,
                ));
                continue;
            }
            match crate::list_response_examples(&collection.path, &request.id) {
                Ok(examples) => {
                    for example in examples {
                        if let Err(error) = crate::read_response_example_body(
                            &collection.path,
                            &request.id,
                            &example.id,
                        ) {
                            report.issues.push(issue(
                                "invalid_response_example",
                                Some(&collection.id),
                                Some(&request.id),
                                error,
                            ));
                        }
                    }
                }
                Err(error) => report.issues.push(issue(
                    "invalid_response_examples",
                    Some(&collection.id),
                    Some(&request.id),
                    error,
                )),
            }
        }

        if let Err(error) = crate::list_collection_environments(&collection.path) {
            report.issues.push(issue(
                "invalid_environments",
                Some(&collection.id),
                None,
                error,
            ));
        }
    }
}

fn issue(
    code: &str,
    collection_id: Option<&str>,
    request_id: Option<&str>,
    message: String,
) -> WorkspaceValidationIssue {
    WorkspaceValidationIssue {
        severity: "error".into(),
        code: code.into(),
        collection_id: collection_id.map(str::to_owned),
        request_id: request_id.map(str::to_owned),
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::validate_workspace;
    use crate::{SavedRequest, SavedRequestBody, create_collection, save_collection_request};
    use std::fs;

    fn temp_workspace() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("pocketfox-validation-{}", uuid::Uuid::new_v4()))
    }

    fn request(id: &str) -> SavedRequest {
        SavedRequest {
            id: id.into(),
            name: id.into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test".into(),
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
        }
    }

    #[test]
    fn valid_workspace_is_reported_without_modifying_tracked_files() {
        let root = temp_workspace();
        let collection = create_collection(&root, "Validation").unwrap();
        save_collection_request(&collection.path, &request("health"), None).unwrap();
        let request_path = collection.path.join("requests/health.json");
        let before = fs::read(&request_path).unwrap();

        let report = validate_workspace(&root);

        assert!(report.valid);
        assert!(report.issues.is_empty());
        assert_eq!(report.schema_version, 1);
        assert_eq!(fs::read(request_path).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn malformed_saved_request_is_reported_with_entity_identity() {
        let root = temp_workspace();
        let collection = create_collection(&root, "Validation").unwrap();
        fs::write(
            collection.path.join("requests/broken.json"),
            r#"{"kind":"request","schema_version":1,"id":"broken","name":"Broken","request":{}}"#,
        )
        .unwrap();
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(collection.path.join("collection.json")).unwrap())
                .unwrap();
        manifest["requests"] = serde_json::json!([{
            "id": "broken",
            "name": "Broken",
            "method": "GET",
            "file": "requests/broken.json"
        }]);
        manifest["items"] = serde_json::json!([{
            "kind": "request",
            "id": "broken"
        }]);
        fs::write(
            collection.path.join("collection.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        let report = validate_workspace(&root);

        assert!(!report.valid);
        assert_eq!(report.issues.len(), 1);
        assert_eq!(report.issues[0].code, "invalid_request");
        assert_eq!(
            report.issues[0].collection_id.as_deref(),
            Some("validation")
        );
        assert_eq!(report.issues[0].request_id.as_deref(), Some("broken"));
        fs::remove_dir_all(root).unwrap();
    }
}
