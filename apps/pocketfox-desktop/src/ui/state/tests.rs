use std::sync::mpsc;

use super::{
    EnvironmentProfile, RequestDocument, RequestTab, WorkbenchState,
    invalid_body_confirmation_required, run_until_cancel,
};
use eframe::egui;
use pocketfox_core::{
    Application, HttpMethod, HttpRequest, HttpResponse, HttpResponseTiming, NameValue,
    NetworkEvent, NetworkEventComponent, NetworkEventLevel, RequestBodyMode, create_collection,
    load_collection_request, open_or_create_workspace, open_workspace,
};

fn state() -> WorkbenchState {
    WorkbenchState::new(Application::new().expect("application should initialize"))
}

#[test]
fn failed_collection_edit_keeps_scripts_and_documentation_in_the_dialog() {
    let mut state = state();
    let scripts = super::CollectionScriptsDialog {
        collection_id: "missing".into(),
        folder_id: None,
        target_name: "Missing".into(),
        pre_request: "console.log('draft');".into(),
        post_response: "pm.test('draft', () => {});".into(),
    };
    state.save_scripts_editor(&scripts);
    assert_eq!(
        state
            .collection_scripts_dialog
            .as_ref()
            .unwrap()
            .pre_request,
        scripts.pre_request
    );
    assert!(state.workspace_error.is_some());

    let metadata = super::CollectionMetadataDialog {
        collection_id: "missing".into(),
        folder_id: None,
        target_name: "Missing".into(),
        description: "Draft description".into(),
        tags: "draft".into(),
    };
    state.save_collection_metadata_editor(&metadata);
    assert_eq!(
        state
            .collection_metadata_dialog
            .as_ref()
            .unwrap()
            .description,
        metadata.description
    );
    assert!(state.workspace_error.is_some());
}

#[test]
fn network_console_merges_events_from_open_request_tabs() {
    let mut state = state();
    state.active_document_mut().title = "Login".into();
    state
        .active_document_mut()
        .network_events
        .push(NetworkEvent {
            timestamp_unix_ms: 2,
            correlation_id: "login-run".into(),
            level: NetworkEventLevel::Info,
            component: NetworkEventComponent::Transport,
            message: "login sent".into(),
            fields: Default::default(),
        });
    let application = state.active_document_mut().application.clone();
    let mut second = RequestDocument::new(2, application);
    second.title = "Refresh".into();
    let second_id = second.id;
    second.network_events.push(NetworkEvent {
        timestamp_unix_ms: 1,
        correlation_id: "refresh-run".into(),
        level: NetworkEventLevel::Warning,
        component: NetworkEventComponent::Runner,
        message: "refresh retried".into(),
        fields: Default::default(),
    });
    state.documents.push(second);

    let events = state.network_console_events();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].1, "Login");
    assert_eq!(events[1].1, "Refresh");
    assert_eq!(events[1].0, second_id);
    state.select_document(events[1].0);
    assert_eq!(state.documents[state.active_document].title, "Refresh");
}

#[test]
fn collection_and_folder_metadata_editors_save_through_core_and_refresh_workspace() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-desktop-metadata-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let workspace = open_or_create_workspace(&root).unwrap();
    let created = create_collection(&workspace.root, "Metadata").unwrap();
    let folder_id =
        pocketfox_core::create_collection_folder(&created.path, None, "Folder").unwrap();
    let application = Application::new().unwrap();
    let mut state = WorkbenchState::with_workspace(application, open_workspace(&workspace.root));

    state.open_collection_metadata_editor("metadata", None, "Metadata");
    let mut dialog = state.collection_metadata_dialog.clone().unwrap();
    dialog.description = "Markdown **description**".into();
    dialog.tags = " internal \nInternal\napi ".into();
    state.save_collection_metadata_editor(&dialog);

    let collection = state
        .workspace
        .as_ref()
        .unwrap()
        .collections
        .iter()
        .find(|collection| collection.id == "metadata")
        .unwrap();
    assert_eq!(collection.description, "Markdown **description**");
    assert_eq!(collection.tags, ["internal", "api"]);
    assert!(state.collection_metadata_dialog.is_none());

    state.open_collection_metadata_editor("metadata", Some(&folder_id), "Folder");
    let mut dialog = state.collection_metadata_dialog.clone().unwrap();
    dialog.description = "Folder **documentation**".into();
    dialog.tags = " auth \nAUTH\nsmoke ".into();
    state.save_collection_metadata_editor(&dialog);

    let folder_metadata =
        pocketfox_core::load_collection_entity_metadata(&created.path, Some(&folder_id)).unwrap();
    assert_eq!(folder_metadata.description, "Folder **documentation**");
    assert_eq!(folder_metadata.tags, ["auth", "smoke"]);
    assert!(state.collection_metadata_dialog.is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn collection_metadata_secret_review_blocks_until_every_finding_is_confirmed() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-desktop-metadata-secret-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let workspace = open_or_create_workspace(&root).unwrap();
    let created = create_collection(&workspace.root, "Metadata review").unwrap();
    let mut state = WorkbenchState::with_workspace(
        Application::new().unwrap(),
        open_workspace(&workspace.root),
    );
    state.open_collection_metadata_editor(&created.id, None, "Metadata review");
    let mut dialog = state.collection_metadata_dialog.clone().unwrap();
    dialog.description = "mongodb://admin:long-password@db.example.test/app".into();
    dialog.tags = "mongodb://cache:another-password@cache.example.test/app".into();

    state.save_collection_metadata_editor(&dialog);

    let review = state.collection_metadata_secret_review.as_ref().unwrap();
    assert_eq!(review.findings.len(), 2);
    let serialized_findings = format!("{:?}", review.findings);
    assert!(!serialized_findings.contains("long-password"));
    assert!(!serialized_findings.contains("another-password"));
    let stored = pocketfox_core::load_collection_entity_metadata(&created.path, None).unwrap();
    assert!(stored.description.is_empty());
    assert!(stored.tags.is_empty());

    state
        .collection_metadata_secret_review
        .as_mut()
        .unwrap()
        .confirmed_false_positives[0] = true;
    state.save_collection_metadata_editor(&dialog);
    assert!(state.collection_metadata_secret_review.is_some());
    let stored = pocketfox_core::load_collection_entity_metadata(&created.path, None).unwrap();
    assert!(stored.description.is_empty());
    assert!(stored.tags.is_empty());

    state
        .collection_metadata_secret_review
        .as_mut()
        .unwrap()
        .confirmed_false_positives[1] = true;
    state.save_collection_metadata_editor(&dialog);
    let stored = pocketfox_core::load_collection_entity_metadata(&created.path, None).unwrap();
    assert_eq!(stored.description, dialog.description);
    assert_eq!(stored.tags.len(), 1);
    assert!(state.collection_metadata_secret_review.is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn response_example_metadata_editor_round_trips_and_preserves_snapshot() {
    use pocketfox_core::{
        AuthorizationDraft, ManualExampleResponseDraft, ResponseExampleDraft,
        ResponseExampleVariant, SavedRequest, SavedRequestBody,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-desktop-example-metadata-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let workspace = open_or_create_workspace(&root).unwrap();
    let collection = create_collection(&workspace.root, "Examples").unwrap();
    let saved_request = SavedRequest {
        id: "request-one".into(),
        name: "Get account".into(),
        description: String::new(),
        tags: Vec::new(),
        method: "GET".into(),
        url: "https://example.test/users".into(),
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
        authorization: AuthorizationDraft::None,
        record_history: true,
        snapshot: String::new(),
    };
    pocketfox_core::save_collection_request(&collection.path, &saved_request, None).unwrap();
    let effective_request = HttpRequest::new(HttpMethod::Get, "https://example.test/users");
    let original = pocketfox_core::create_manual_response_example(
        &collection.path,
        &saved_request.id,
        &ResponseExampleDraft {
            name: "Original".into(),
            description: "Original description".into(),
            tags: vec!["old".into()],
            variant: ResponseExampleVariant::Success,
            environment_id: None,
            make_default: true,
            acknowledge_response_body_secrets: true,
        },
        &effective_request,
        &ManualExampleResponseDraft {
            status: 200,
            reason: Some("OK".into()),
            version: "HTTP/1.1".into(),
            headers: Vec::new(),
            body: b"{\"ok\":true}".to_vec(),
        },
    )
    .unwrap();

    let mut state = state();
    let document = state.active_document_mut();
    document.collection_path = Some(collection.path.clone());
    document.saved_request_id = Some(saved_request.id);
    document.prepare_response_example_editor(&original, true);
    assert_eq!(document.response_example_name, "Original");
    assert_eq!(
        document.response_example_description,
        "Original description"
    );
    assert_eq!(document.response_example_tags, "old");
    assert!(document.response_example_metadata_edit);
    assert!(!document.response_example_secret_reviewed);
    document.response_example_name = "Updated".into();
    document.response_example_description = "Updated **description**".into();
    document.response_example_tags = " smoke \nSmoke\n docs ".into();
    document.response_example_is_error = true;
    let updated = document.save_response_example_metadata().unwrap();

    assert_eq!(updated.id, original.id);
    assert_eq!(updated.name, "Updated");
    assert_eq!(updated.description, "Updated **description**");
    assert_eq!(updated.tags, ["smoke", "docs"]);
    assert_eq!(updated.variant, ResponseExampleVariant::Error);
    assert_eq!(updated.request, original.request);
    assert_eq!(updated.response, original.response);

    document.prepare_response_example_editor(&updated, false);
    assert_eq!(document.response_example_name, "Updated");
    assert_eq!(
        document.response_example_description,
        "Updated **description**"
    );
    assert_eq!(document.response_example_tags, "smoke\ndocs");
    assert!(document.response_example_is_error);
    assert!(!document.response_example_metadata_edit);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn creating_requests_from_sidebar_selects_their_folder_and_uses_unique_names() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-create-request-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let workspace = open_or_create_workspace(&root).unwrap();
    let collection = create_collection(&workspace.root, "Requests").unwrap();
    let folder =
        pocketfox_core::create_collection_folder(&collection.path, None, "Folder").unwrap();
    let mut state =
        WorkbenchState::with_workspace(Application::new().unwrap(), open_workspace(&root));

    state.sidebar_search = "unrelated".into();
    state.create_request_in_collection(&collection.id, Some(&folder));
    assert!(state.workspace_error.is_none());
    assert!(state.sidebar_reveal_selection);
    assert!(state.sidebar_search.is_empty());
    let first_id = state
        .active_document_mut()
        .saved_request_id
        .clone()
        .unwrap();
    state.create_request_in_collection(&collection.id, Some(&folder));
    assert!(state.workspace_error.is_none());
    let second_id = state
        .active_document_mut()
        .saved_request_id
        .clone()
        .unwrap();
    assert_ne!(first_id, second_id);
    let items = &state
        .workspace
        .as_ref()
        .unwrap()
        .collections
        .iter()
        .find(|item| item.id == collection.id)
        .unwrap()
        .items;
    let (_, ids) = pocketfox_core::collection_folder_request_ids(items, &folder).unwrap();
    assert!(ids.contains(&first_id) && ids.contains(&second_id));
    let first = load_collection_request(&collection.path, &first_id).unwrap();
    let second = load_collection_request(&collection.path, &second_id).unwrap();
    assert_eq!(first.name, "New Request");
    assert_eq!(second.name, "New Request 2");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn duplicating_folder_from_sidebar_refreshes_the_tree_with_new_request_ids() {
    use pocketfox_core::{
        AuthorizationDraft, SavedRequest, SavedRequestBody, collection_folder_request_ids,
        create_collection_folder, move_collection_request_to_folder, save_collection_request,
    };
    let root = std::env::temp_dir().join(format!(
        "pocketfox-desktop-duplicate-folder-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let workspace = open_or_create_workspace(&root).unwrap();
    let collection = create_collection(&workspace.root, "Folders").unwrap();
    let folder_id = create_collection_folder(&collection.path, None, "Uploads").unwrap();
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
    move_collection_request_to_folder(&collection.path, "upload", Some(&folder_id)).unwrap();
    let mut state = WorkbenchState::with_workspace(
        Application::new().unwrap(),
        open_workspace(&workspace.root),
    );

    state.duplicate_folder_from_sidebar(&collection.id, &folder_id);

    assert!(state.workspace_error.is_none());
    assert_eq!(
        state.save_notice.as_deref(),
        Some("Duplicated folder with its requests and examples")
    );
    let workspace = state.workspace.as_ref().unwrap();
    let folder_ids = workspace.collections[0]
        .items
        .iter()
        .filter_map(|item| match item {
            pocketfox_core::CollectionItemSummary::Folder(folder) => Some(folder.id.as_str()),
            pocketfox_core::CollectionItemSummary::Request(_) => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(folder_ids.len(), 2);
    let duplicate_folder_id = folder_ids
        .into_iter()
        .find(|id| *id != folder_id)
        .expect("sidebar state should expose the duplicated folder");
    let (_, duplicate_requests) =
        collection_folder_request_ids(&workspace.collections[0].items, duplicate_folder_id)
            .unwrap();
    assert_eq!(duplicate_requests.len(), 1);
    assert_ne!(duplicate_requests[0], "upload");
    assert!(load_collection_request(&collection.path, &duplicate_requests[0]).is_ok());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn new_request_tabs_inherit_the_network_console_retention_limit() {
    let mut state = state();
    state.set_network_retention_limit(250);

    state.new_document();

    assert_eq!(state.network_retention_limit, 250);
    assert_eq!(state.documents[1].network_retention_limit, 250);
}

#[test]
fn large_media_network_warning_is_shown_above_the_response() {
    let mut state = state();
    state
        .active_document_mut()
        .record_network_event(NetworkEvent {
            timestamp_unix_ms: 1,
            correlation_id: "media-run".into(),
            level: NetworkEventLevel::Warning,
            component: NetworkEventComponent::Transport,
            message: "large media response exceeds the inline preview warning threshold".into(),
            fields: [
                ("body_size_bytes".into(), (9 * 1024 * 1024).to_string()),
                (
                    "warning_threshold_bytes".into(),
                    (8 * 1024 * 1024).to_string(),
                ),
            ]
            .into_iter()
            .collect(),
        });

    let warning = state
        .active_document_mut()
        .last_request_warning
        .clone()
        .unwrap();
    assert!(warning.contains("8 MiB"));
    assert!(warning.contains("buffers the response in memory"));
}

#[test]
fn sending_large_file_stops_for_confirmation_before_starting_transport() {
    use std::{fs, time::SystemTime};

    let suffix = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "pocketfox-desktop-large-file-send-{}-{suffix}",
        std::process::id()
    ));
    fs::create_dir_all(&root).unwrap();
    let source = root.join("large-fixture.bin");
    fs::File::create(&source)
        .unwrap()
        .set_len(10 * 1024 * 1024)
        .unwrap();
    let reference = pocketfox_core::register_local_request_file(&root, &source).unwrap();

    let mut state = state();
    let document = state.active_document_mut();
    document.workspace_root = Some(root.clone());
    document.url_input = "http://127.0.0.1:1/upload".into();
    document.body_mode = RequestBodyMode::Binary;
    document.binary_file = Some(reference);
    document.send();

    assert!(document.pending.is_none());
    assert_eq!(document.pending_large_file_warnings.len(), 1);
    assert!(
        document
            .last_request_warning
            .as_deref()
            .unwrap()
            .contains("10 MiB")
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn open_request_detects_external_edits_and_requires_confirmation_before_reload() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, open_workspace, save_collection_request,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-external-request-edit-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "External edit test").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "health".into(),
            name: "Health".into(),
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
            timeout_ms: Some(30_000),
            follow_redirects: Some(true),
            max_redirects: Some(10),
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: Some(true),
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();

    let mut state = state();
    state.workspace = open_workspace(&root);
    state.open_saved_request(&collection.id, "health");
    state.active_document_mut().title = "Local draft".into();
    let mut external = load_collection_request(&collection.path, "health").unwrap();
    external.name = "Disk version".into();
    save_collection_request(&collection.path, &external, Some(&external.snapshot)).unwrap();

    state.external_change_checked_at =
        std::time::Instant::now() - std::time::Duration::from_secs(1);
    state.poll_external_request_changes(&egui::Context::default());
    assert!(matches!(
        state.active_document_mut().external_change,
        Some(super::ExternalRequestChange::Modified)
    ));
    state.open_active_external_comparison();
    let comparison = state
        .active_document_mut()
        .external_comparison
        .as_ref()
        .unwrap();
    assert_eq!(comparison.base.name, "Health");
    assert_eq!(comparison.local.as_ref().unwrap().name, "Local draft");
    assert_eq!(comparison.disk.as_ref().unwrap().name, "Disk version");

    let mut changed_again = load_collection_request(&collection.path, "health").unwrap();
    changed_again.name = "New disk version".into();
    save_collection_request(
        &collection.path,
        &changed_again,
        Some(&changed_again.snapshot),
    )
    .unwrap();
    state.external_change_checked_at =
        std::time::Instant::now() - std::time::Duration::from_secs(1);
    state.poll_external_request_changes(&egui::Context::default());
    assert!(state.active_document_mut().external_comparison.is_none());

    state.reload_active_request_from_disk();
    assert_eq!(state.active_document_mut().title, "Local draft");
    assert!(state.active_document_mut().confirm_external_reload);

    state.active_document_mut().confirm_external_reload = true;
    state.reload_active_request_from_disk();
    assert_eq!(state.active_document_mut().title, "New disk version");
    assert!(!state.active_document_mut().is_dirty());
    assert!(state.active_document_mut().external_change.is_none());
    assert!(state.active_document_mut().external_comparison.is_none());

    let mut next_external = load_collection_request(&collection.path, "health").unwrap();
    next_external.name = "Clean disk version".into();
    save_collection_request(
        &collection.path,
        &next_external,
        Some(&next_external.snapshot),
    )
    .unwrap();
    state.external_change_checked_at =
        std::time::Instant::now() - std::time::Duration::from_secs(1);
    state.poll_external_request_changes(&egui::Context::default());
    assert!(!state.active_document_mut().is_dirty());
    state.reload_active_request_from_disk();
    assert_eq!(state.active_document_mut().title, "Clean disk version");
    assert!(!state.active_document_mut().confirm_external_reload);

    let old_path = collection.path.join("requests/health.json");
    let new_path = collection.path.join("requests/health-renamed.json");
    std::fs::rename(&old_path, &new_path).unwrap();
    let manifest_path = collection.path.join("collection.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    let request_entry = manifest["requests"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["id"] == "health")
        .unwrap();
    request_entry["file"] = serde_json::Value::String("requests/health-renamed.json".into());
    std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    state.external_change_checked_at =
        std::time::Instant::now() - std::time::Duration::from_secs(1);
    state.poll_external_request_changes(&egui::Context::default());
    assert_eq!(
        state.active_document_mut().external_change,
        Some(super::ExternalRequestChange::Moved)
    );
    state.reload_active_request_from_disk();
    assert_eq!(
        state.active_document_mut().saved_source_path.as_deref(),
        Some(std::fs::canonicalize(new_path).unwrap().as_path())
    );
    assert!(state.active_document_mut().external_change.is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn legacy_saved_request_without_transport_settings_opens_clean() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, open_workspace, save_collection_request,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-legacy-request-clean-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Legacy request").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "health".into(),
            name: "Health".into(),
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
        },
        None,
    )
    .unwrap();

    let mut state = state();
    state.workspace = open_workspace(&root);
    state.open_saved_request(&collection.id, "health");
    assert!(!state.active_document_mut().is_dirty());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn external_collection_manifest_changes_refresh_the_workspace_tree() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, create_collection_folder,
        open_workspace, save_collection_request,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-external-workspace-manifest-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "Manifest refresh").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "health".into(),
            name: "Health".into(),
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
            timeout_ms: Some(30_000),
            follow_redirects: Some(true),
            max_redirects: Some(10),
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: Some(true),
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();
    let mut state = state();
    state.workspace = open_workspace(&root);
    state.open_saved_request(&collection.id, "health");
    let open_document_id = state.active_document_mut().id;
    let folder_id = create_collection_folder(&collection.path, None, "External folder").unwrap();

    state.external_change_checked_at =
        std::time::Instant::now() - std::time::Duration::from_secs(1);
    state.external_workspace_checked_at =
        std::time::Instant::now() - std::time::Duration::from_secs(3);
    let context = egui::Context::default();
    let started = std::time::Instant::now();
    loop {
        state.external_change_checked_at =
            std::time::Instant::now() - std::time::Duration::from_secs(1);
        state.poll_external_request_changes(&context);
        let folder_visible = state
            .workspace
            .as_ref()
            .unwrap()
            .collections[0]
            .items
            .iter()
            .any(|item| matches!(item, pocketfox_core::CollectionItemSummary::Folder(folder) if folder.id == folder_id));
        if folder_visible {
            break;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(state.save_notice.as_deref().unwrap().contains("refreshed"));

    // An idle workspace must not be reopened on every poll.
    state.external_change_checked_at =
        std::time::Instant::now() - std::time::Duration::from_secs(1);
    state.external_workspace_checked_at =
        std::time::Instant::now() - std::time::Duration::from_secs(3);
    state.poll_external_request_changes(&context);
    assert!(state.external_workspace_refresh.is_none());

    let registry_path = root.join("collections.json");
    let mut registry: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&registry_path).unwrap()).unwrap();
    registry["collections"] = serde_json::Value::Array(Vec::new());
    std::fs::write(&registry_path, serde_json::to_vec(&registry).unwrap()).unwrap();
    state.external_workspace_checked_at =
        std::time::Instant::now() - std::time::Duration::from_secs(3);
    let started = std::time::Instant::now();
    loop {
        state.external_change_checked_at =
            std::time::Instant::now() - std::time::Duration::from_secs(1);
        state.poll_external_request_changes(&context);
        let workspace_refreshed = state.workspace.as_ref().unwrap().collections.is_empty();
        let request_preserved = state.documents.iter().any(|document| {
            document.id == open_document_id
                && document.saved_request_id.as_deref() == Some("health")
        });
        let request_unavailable = matches!(
            state.documents[state.active_document].external_change,
            Some(super::ExternalRequestChange::Unavailable(_))
        );
        if workspace_refreshed && request_preserved && request_unavailable {
            break;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn closing_report_resets_sensitive_data_policy_after_the_run_stops() {
    let mut state = state();
    state.collection_run_report_policy.include_response_body = true;
    state.collection_run_report_policy.reveal_sensitive = true;
    state.collection_run_running = true;

    state.close_collection_run_report();
    assert!(state.collection_run_report_policy.reveal_sensitive);

    state.collection_run_running = false;
    state.close_collection_run_report();
    assert_eq!(
        state.collection_run_report_policy,
        pocketfox_core::RunReportPolicy::default()
    );
}

#[test]
fn collection_run_blocks_static_preflight_issues_before_start() {
    use pocketfox_core::open_workspace;
    use std::time::{SystemTime, UNIX_EPOCH};

    let root = std::env::temp_dir().join(format!(
        "pocketfox-runner-preflight-ui-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = root.join("collections/example.pfox");
    std::fs::create_dir_all(collection.join("requests")).unwrap();
    std::fs::write(
        root.join("workspace.json"),
        r#"{"kind":"workspace","schema_version":1,"id":"main","name":"Test"}"#,
    )
    .unwrap();
    std::fs::write(
            root.join("collections.json"),
            r#"{"kind":"workspace_collections","schema_version":1,"collections":[{"id":"example","name":"Example","path":"collections/example.pfox","path_kind":"workspace_relative"}]}"#,
        )
        .unwrap();
    std::fs::write(
            collection.join("collection.json"),
            r#"{"kind":"collection","schema_version":1,"id":"example","name":"Example","requests":[{"id":"bad-request","name":"Bad request","file":"requests/bad-request.json"}]}"#,
        )
        .unwrap();
    std::fs::write(
            collection.join("requests/bad-request.json"),
            r#"{"kind":"request","schema_version":1,"id":"bad-request","name":"Bad request","request":{"method":"GET","url":"{{missing}}","query_params":[],"headers":[],"body":{"kind":"empty"}}}"#,
        )
        .unwrap();

    let mut state = state();
    state.workspace = open_workspace(&root);
    state.open_collection_run_dialog("example");
    let preflight = state
        .collection_run_dialog
        .as_ref()
        .unwrap()
        .preflight
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert!(!preflight.can_start());
    assert_eq!(preflight.issues.len(), 1);

    state.start_collection_run();

    assert!(!state.collection_run_running);
    assert!(state.collection_run_dialog.is_some());
    assert!(
        state
            .workspace_error
            .as_deref()
            .unwrap()
            .contains("Resolve static preflight issues")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn desktop_matrix_cancel_keeps_completed_cell_and_stops_after_active_cell() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-desktop-matrix-cancel-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let workspace = open_or_create_workspace(&root).unwrap();
    let collection = create_collection(&workspace.root, "Matrix cancellation").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    pocketfox_core::save_collection_request(
        &collection.path,
        &pocketfox_core::SavedRequest {
            id: "request".into(),
            name: "Request".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: format!("http://{address}/resource"),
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
        },
        None,
    )
    .unwrap();
    let mut environment_ids = Vec::new();
    for name in ["first", "second", "third"] {
        let environment =
            pocketfox_core::create_collection_environment(&collection.path, name).unwrap();
        environment_ids.push(environment.profile.id);
    }

    let (second_request_sender, second_request_receiver) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut request_lines = Vec::new();
        for index in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
            }
            request_lines.push(
                String::from_utf8_lossy(&request)
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
            );
            if index == 0 {
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .unwrap();
            } else {
                second_request_sender.send(()).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut byte = [0; 1];
                let _ = stream.read(&mut byte);
            }
        }
        request_lines
    });

    let mut state = WorkbenchState::with_workspace(
        Application::new().unwrap(),
        open_workspace(&workspace.root),
    );
    state.open_collection_run_dialog(&collection.id);
    let dialog = state.collection_run_dialog.as_mut().unwrap();
    dialog.selected_environment_ids = environment_ids.into_iter().collect();
    dialog.failure_policy = pocketfox_core::CollectionRunFailurePolicy::ContinueOnError;
    state.start_collection_run();
    assert!(state.collection_run_running);

    let waiting = Instant::now();
    loop {
        match second_request_receiver.try_recv() {
            Ok(()) => break,
            Err(mpsc::TryRecvError::Disconnected) => panic!("request observer stopped"),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        state.poll_collection_run();
        assert!(
            state.collection_run_running,
            "run stopped before the second environment: {:?}",
            state.workspace_error
        );
        assert!(
            waiting.elapsed() < Duration::from_secs(45),
            "second environment timed out"
        );
        thread::sleep(Duration::from_millis(5));
    }
    state.cancel_collection_run();
    let started = Instant::now();
    while state.collection_run_running {
        state.poll_collection_run();
        assert!(started.elapsed() < Duration::from_secs(45), "run timed out");
        thread::sleep(Duration::from_millis(5));
    }

    let report = state.collection_run_report.as_ref().unwrap();
    let super::CollectionRunOutput::Matrix(matrix) = &report.result else {
        panic!("expected environment matrix output");
    };
    assert_eq!(
        matrix.status,
        pocketfox_core::CollectionRunStatus::Cancelled
    );
    assert_eq!(matrix.cells.len(), 2);
    assert_eq!(matrix.cells[0].environment_id.as_deref(), Some("first"));
    assert_eq!(matrix.cells[1].environment_id.as_deref(), Some("second"));
    assert!(matches!(
        &matrix.cells[0].result,
        pocketfox_core::CollectionEnvironmentMatrixCellOutput::Single(result)
            if result.status == pocketfox_core::CollectionRunStatus::Completed
    ));
    assert!(matches!(
        &matrix.cells[1].result,
        pocketfox_core::CollectionEnvironmentMatrixCellOutput::Single(result)
            if result.status == pocketfox_core::CollectionRunStatus::Cancelled
    ));
    assert_eq!(
        server.join().unwrap(),
        ["GET /resource HTTP/1.1", "GET /resource HTTP/1.1"]
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn invalid_json_and_xml_need_one_explicit_confirmation() {
    for warning in ["invalid json", "invalid xml"] {
        assert!(invalid_body_confirmation_required(Some(warning), false));
        assert!(!invalid_body_confirmation_required(Some(warning), true));
    }
    assert!(!invalid_body_confirmation_required(None, false));
}

#[test]
fn saved_request_preparation_failure_is_added_to_shared_history() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-desktop-validation-history-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let mut state = state();
    let document = state.active_document_mut();
    document.workspace_root = Some(root.clone());
    document.saved_collection_id = Some("api".into());
    document.saved_request_id = Some("health".into());
    document.url_input = "not a URL".into();

    document.send();

    let history =
        pocketfox_core::list_execution_history(&root, Some("api"), Some("health")).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(
        history[0].result,
        pocketfox_core::ExecutionHistoryResult::ValidationError
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_history_loads_shared_local_execution_metadata() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-desktop-workspace-history-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    pocketfox_core::set_execution_history_retention(
        &root,
        &pocketfox_core::ExecutionHistoryRetention {
            max_age_days: None,
            ..Default::default()
        },
    )
    .unwrap();
    pocketfox_core::record_execution_history(
        &root,
        "api",
        "health",
        pocketfox_core::ExecutionHistorySummary {
            execution_id: "run-1".into(),
            executed_at: "2026-11-24T00:00:00Z".into(),
            environment_id: None,
            duration_ms: Some(12),
            result: pocketfox_core::ExecutionHistoryResult::Response,
            status_code: Some(200),
            size_bytes: 8,
        },
    )
    .unwrap();
    let mut state = state();
    state.workspace = Ok(pocketfox_core::WorkspaceSummary {
        root: root.clone(),
        name: "workspace".into(),
        collections: Vec::new(),
    });

    state.refresh_workspace_history();

    assert_eq!(state.workspace_history.len(), 1);
    assert_eq!(state.workspace_history[0].request_id, "health");
    assert!(state.workspace_history_error.is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn clearing_workspace_history_uses_the_shared_core_store() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-desktop-clear-workspace-history-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    pocketfox_core::record_execution_history(
        &root,
        "api",
        "health",
        pocketfox_core::ExecutionHistorySummary {
            execution_id: "run-1".into(),
            executed_at: "2026-11-24T00:00:00Z".into(),
            environment_id: None,
            duration_ms: Some(12),
            result: pocketfox_core::ExecutionHistoryResult::Response,
            status_code: Some(200),
            size_bytes: 8,
        },
    )
    .unwrap();
    let mut state = state();
    state.workspace = Ok(pocketfox_core::WorkspaceSummary {
        root: root.clone(),
        name: "workspace".into(),
        collections: Vec::new(),
    });
    state.refresh_workspace_history();

    state.clear_workspace_history();

    assert!(state.workspace_history.is_empty());
    assert!(
        pocketfox_core::list_execution_history(&root, None, None)
            .unwrap()
            .is_empty()
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn response_query_capture_updates_request_local_variable_scope() {
    let mut state = state();
    let document = state.active_document_mut();
    document.response_query_capture_name = "captured_id".into();

    document.capture_response_query_value("item-42");

    assert_eq!(document.script_variables["captured_id"], "item-42");
    assert_eq!(
        document
            .variable_scopes()
            .resolve("captured_id")
            .unwrap()
            .unwrap()
            .value,
        "item-42"
    );
    assert_eq!(
        document.response_query_capture_status.as_deref(),
        Some("Captured request-local variable `{{captured_id}}`.")
    );
}

#[test]
fn response_query_runs_jsonpath_asynchronously_through_core() {
    let mut state = state();
    let document = state.active_document_mut();
    document.result = Some(Ok(HttpResponse {
        status: 200,
        reason: Some("OK".into()),
        version: "HTTP/1.1".into(),
        headers: Vec::new(),
        request_headers: Vec::new(),
        body: br#"{"id":"item-42"}"#.to_vec().into(),
        elapsed: std::time::Duration::ZERO,
        timing: HttpResponseTiming::default(),
        final_url: "https://example.test/items/42".into(),
        redirect_chain: Vec::new(),
        warnings: Vec::new(),
    }));
    document.response_query_mode = super::QueryMode::JsonPath;
    document.response_query_expression = "$.id".into();

    document.query_response();

    let context = egui::Context::default();
    for _ in 0..100 {
        if document.pending_response_query.is_none() {
            break;
        }
        document.poll_request(&context);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    let result = document
        .response_query_result
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert_eq!(result.matches.len(), 1);
    assert_eq!(result.matches[0].kind, "string");
    assert_eq!(result.matches[0].value, "item-42");
    assert_eq!(result.matches[0].json_pointer.as_deref(), Some("/id"));
    assert!(document.pending_response_query.is_none());
}

#[test]
fn response_query_capture_replaces_local_values_and_preserves_empty_values() {
    let mut state = state();
    let document = state.active_document_mut();
    document
        .script_variables
        .insert("captured_id".into(), "old".into());
    document.response_query_capture_name = " captured_id ".into();

    document.capture_response_query_value("new");

    assert_eq!(document.script_variables["captured_id"], "new");
    assert_eq!(
        document.response_query_capture_status.as_deref(),
        Some("Updated request-local variable `{{captured_id}}`.")
    );

    document.response_query_capture_name = "empty_value".into();
    document.capture_response_query_value("");
    assert_eq!(
        document
            .variable_scopes()
            .resolve("empty_value")
            .unwrap()
            .unwrap()
            .value,
        ""
    );

    document.response_query_capture_name.clear();
    document.capture_response_query_value("ignored");
    assert!(!document.script_variables.contains_key(""));
    assert_eq!(
        document.response_query_capture_status.as_deref(),
        Some("Enter a variable name first.")
    );
}

#[test]
fn response_query_adds_a_value_assertion_to_the_post_response_script() {
    let mut state = state();
    let document = state.active_document_mut();
    document.post_response_script = "console.log('existing');".into();

    document.add_response_query_assertion("$['a/b']", "/a~1b", r#"{"valid":true}"#);

    assert!(matches!(
        document.script_stage,
        super::ScriptStage::PostResponse
    ));
    assert!(matches!(document.request_tab, super::RequestTab::Scripts));
    assert!(
        document
            .post_response_script
            .starts_with("console.log('existing');\n")
    );
    assert!(document.post_response_script.contains(
        "pm.test(\"response value at $['a/b']\", () => {\n  pm.response.to.have.jsonBody(\"/a~1b\", {\"valid\":true});\n});"
    ));
    assert_eq!(
        document.response_query_capture_status.as_deref(),
        Some("Added post-response assertion. Review it before running.")
    );
}

#[test]
fn response_search_runs_in_worker_on_selected_headers_and_recovers_from_regex_error() {
    let mut state = state();
    let document = state.active_document_mut();
    document.result = Some(Ok(HttpResponse {
        status: 200,
        reason: Some("OK".into()),
        version: "HTTP/1.1".into(),
        headers: vec![pocketfox_core::HttpHeader::new(
            "x-session",
            b"header-session-token".to_vec(),
        )],
        request_headers: Vec::new(),
        body: b"body-session-token".to_vec().into(),
        elapsed: std::time::Duration::ZERO,
        timing: HttpResponseTiming::default(),
        final_url: "https://example.test/items".into(),
        redirect_chain: Vec::new(),
        warnings: Vec::new(),
    }));
    document.response_search_target = super::SearchTarget::Headers;
    document.response_search_query = "header-session".into();

    document.search_response();

    assert!(document.pending_response_search.is_some());
    let context = egui::Context::default();
    let finish_search = |document: &mut RequestDocument| {
        for _ in 0..100 {
            if document.pending_response_search.is_none() {
                return;
            }
            document.poll_request(&context);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    };
    finish_search(document);

    let result = document
        .response_search_result
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert_eq!(result.matches.len(), 1);
    assert_eq!(result.matches[0].preview, "x-session: header-session-token");

    document.response_search_target = super::SearchTarget::Body;
    document.response_search_query = "[".into();
    document.response_search_regex = true;
    document.search_response();
    finish_search(document);
    assert!(document.response_search_result.as_ref().unwrap().is_err());

    document.response_search_query = "body-session".into();
    document.response_search_regex = false;
    document.search_response();
    finish_search(document);
    let result = document
        .response_search_result
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert_eq!(result.matches.len(), 1);
    assert_eq!(result.matches[0].preview, "body-session-token");
}

#[test]
fn workspace_history_run_current_reloads_and_executes_saved_request() {
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, open_workspace, save_collection_request,
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-history-run-current-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = create_collection(&root, "History replay").unwrap();
    save_collection_request(
        &collection.path,
        &SavedRequest {
            id: "invalid-url".into(),
            name: "Invalid URL".into(),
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
            timeout_ms: Some(30_000),
            follow_redirects: Some(true),
            max_redirects: Some(10),
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: Some(true),
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();
    let mut state = state();
    state.workspace = open_workspace(&root);

    state.run_current_saved_request_from_history(&collection.id, "invalid-url");

    assert_eq!(
        state.active_document_mut().saved_request_id.as_deref(),
        Some("invalid-url")
    );
    let history =
        pocketfox_core::list_execution_history(&root, Some(&collection.id), Some("invalid-url"))
            .unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(
        history[0].result,
        pocketfox_core::ExecutionHistoryResult::ValidationError
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn history_retention_editor_saves_shared_policy_and_applies_it() {
    let root = std::env::temp_dir().join(format!(
        "pocketfox-desktop-history-retention-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    pocketfox_core::set_execution_history_retention(
        &root,
        &pocketfox_core::ExecutionHistoryRetention {
            max_age_days: None,
            ..Default::default()
        },
    )
    .unwrap();
    for index in 0..3 {
        pocketfox_core::record_execution_history(
            &root,
            "api",
            "health",
            pocketfox_core::ExecutionHistorySummary {
                execution_id: format!("run-{index}"),
                executed_at: format!("2026-11-24T00:00:0{index}.000Z"),
                environment_id: None,
                duration_ms: Some(12),
                result: pocketfox_core::ExecutionHistoryResult::Response,
                status_code: Some(200),
                size_bytes: 8,
            },
        )
        .unwrap();
    }
    let mut state = state();
    state.workspace = Ok(pocketfox_core::WorkspaceSummary {
        root: root.clone(),
        name: "workspace".into(),
        collections: Vec::new(),
    });

    state.open_workspace_history_retention_editor();
    state.workspace_history_enabled = false;
    state.workspace_history_max_entries = "1".into();
    state.workspace_history_max_age_days.clear();
    state.workspace_history_max_bytes.clear();
    state.save_workspace_history_retention();

    let policy = pocketfox_core::execution_history_retention(&root).unwrap();
    assert!(!policy.enabled);
    assert_eq!(policy.max_entries_per_request, 1);
    assert_eq!(policy.max_age_days, None);
    assert_eq!(policy.max_bytes, None);
    assert_eq!(
        pocketfox_core::list_execution_history(&root, None, None)
            .unwrap()
            .len(),
        1
    );
    assert!(
        pocketfox_core::record_execution_history(
            &root,
            "api",
            "health",
            pocketfox_core::ExecutionHistorySummary {
                execution_id: "disabled-run".into(),
                executed_at: "2026-11-24T00:00:10.000Z".into(),
                environment_id: None,
                duration_ms: Some(12),
                result: pocketfox_core::ExecutionHistoryResult::Response,
                status_code: Some(200),
                size_bytes: 8,
            },
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(
        state.save_notice.as_deref(),
        Some("Updated history retention; removed 2 entries")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn body_editor_preparation_uses_content_type_charset_and_reports_wire_size() {
    let mut state = state();
    state.url_input = "https://example.test/".into();
    state.body_mode = RequestBodyMode::Text;
    state
        .body_texts
        .insert(RequestBodyMode::Text, "café".into());
    state.headers = vec![NameValue::new(
        "Content-Type",
        "text/plain; charset=windows-1252",
    )];

    let prepared = state.prepare_http_request().unwrap();
    assert_eq!(prepared.request.body.unwrap().0, b"caf\xe9");
}

#[test]
fn selected_environment_values_enter_the_shared_environment_scope() {
    let mut state = state();
    state.active_document_mut().selected_environment = Some(EnvironmentProfile {
        id: "test".into(),
        name: "Test".into(),
        variables: vec![
            NameValue::new("base_url", "https://test.example"),
            NameValue {
                name: "disabled".into(),
                value: "ignored".into(),
                description: String::new(),
                enabled: false,
            },
        ],
    });
    let scopes = state.active_document_mut().variable_scopes();
    assert_eq!(scopes.environment["base_url"].value, "https://test.example");
    assert!(!scopes.environment.contains_key("disabled"));
}

#[test]
fn request_timeout_defaults_to_thirty_seconds_and_tracks_tab_setting() {
    let mut state = state();
    assert_eq!(
        state.active_document_mut().configured_timeout(),
        std::time::Duration::from_secs(30)
    );
    state.active_document_mut().request_timeout_ms = 2_500;
    assert_eq!(
        state.active_document_mut().configured_timeout(),
        std::time::Duration::from_millis(2_500)
    );
    {
        let document = state.active_document_mut();
        document.follow_redirects = false;
        document.max_redirects = 4;
        document.strip_sensitive_headers_on_cross_origin = false;
        document.sensitive_headers_text = "X-Api-Key, X-Session".into();
    }
    let mut request = HttpRequest::new(HttpMethod::Get, "https://example.test");
    state
        .active_document_mut()
        .apply_transport_settings(&mut request);
    assert_eq!(request.timeout, std::time::Duration::from_millis(2_500));
    assert!(!request.follow_redirects);
    assert_eq!(request.max_redirects, 4);
    assert!(!request.strip_sensitive_headers_on_cross_origin);
    assert!(
        request
            .sensitive_headers
            .iter()
            .any(|name| name == "X-Api-Key")
    );
    assert!(
        request
            .sensitive_headers
            .iter()
            .any(|name| name == "X-Session")
    );
}

#[test]
fn sending_a_request_runs_both_script_stages_in_core() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (received_sender, received_receiver) = mpsc::channel();
    let (release_sender, release_receiver) = mpsc::channel();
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
        received_sender.send(()).unwrap();
        release_receiver
            .recv_timeout(Duration::from_secs(45))
            .expect("test should release the response");
        stream
                .write_all(
                    b"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}",
                )
                .unwrap();
        request
    });

    let mut state = state();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let history_root = std::env::temp_dir().join(format!(
        "pocketfox-ui-history-{}-{unique}",
        std::process::id()
    ));
    let collection = pocketfox_core::create_collection(&history_root, "History test").unwrap();
    pocketfox_core::save_collection_request(
        &collection.path,
        &pocketfox_core::SavedRequest {
            id: "saved-one".into(),
            name: "Saved request".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "http://{{host}}/items".into(),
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
            record_history: true,
            snapshot: String::new(),
        },
        None,
    )
    .unwrap();
    state.workspace_root = Some(history_root.clone());
    state.collection_path = Some(collection.path.clone());
    state.saved_collection_id = Some(collection.id.clone());
    state.saved_request_id = Some("saved-one".into());
    state.url_input = "http://{{host}}/items".into();
    state
        .script_variables
        .insert("host".into(), address.to_string());
    state
        .script_variables
        .insert("token".into(), "local-token".into());
    state.sensitive_headers_text = "X-UI-Script".into();
    state.pre_request_script =
        "pm.request.headers.add({ key: 'X-UI-Script', value: pm.variables.get('token') });".into();
    state.post_response_script =
            "pm.test('response passed', () => { if (pm.response.code !== 201) throw new Error('bad status'); });".into();
    state.send();
    assert!(
        state.is_sending(),
        "request worker should start before waiting on the server"
    );
    let first_id = state.id;
    received_receiver
        .recv_timeout(Duration::from_secs(45))
        .expect("first request should reach the server");

    state.new_document();
    let second_id = state.id;
    state.method = "DELETE".into();
    state.url_input = "https://api.example.test/other".into();
    let first_tab = state
        .documents
        .iter()
        .find(|document| document.id == first_id)
        .unwrap();
    assert!(first_tab.is_sending());
    let second_tab = state
        .documents
        .iter()
        .find(|document| document.id == second_id)
        .unwrap();
    assert_eq!(second_tab.method, "DELETE");
    assert_eq!(second_tab.url_input, "https://api.example.test/other");
    release_sender.send(()).unwrap();
    state.select_document(first_id);

    let context = egui::Context::default();
    let started = Instant::now();
    while state.pending.is_some() {
        state.active_document_mut().poll_request(&context);
        assert!(started.elapsed().as_secs() < 30, "request worker timed out");
        thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(state.result.as_ref().unwrap().as_ref().unwrap().status, 201);
    let execution = state.script_execution.as_ref().unwrap();
    assert!(execution.pre_request.is_some());
    assert!(execution.post_response.as_ref().unwrap().tests[0].passed);
    let effective_request = state.documents[state.active_document]
        .latest_effective_request
        .as_ref()
        .expect("successful execution keeps its effective request");
    assert_eq!(effective_request.url, format!("http://{address}/items"));
    assert!(effective_request.headers.iter().any(|header| {
        header.name.eq_ignore_ascii_case("x-ui-script") && header.value == b"local-token"
    }));
    let saved_example = pocketfox_core::save_response_example(
        &collection.path,
        "saved-one",
        &pocketfox_core::ResponseExampleDraft {
            name: "Scripted response".into(),
            description: String::new(),
            tags: Vec::new(),
            variant: pocketfox_core::ResponseExampleVariant::Success,
            environment_id: None,
            make_default: true,
            acknowledge_response_body_secrets: true,
        },
        effective_request,
        state.result.as_ref().unwrap().as_ref().unwrap(),
    )
    .unwrap();
    assert_eq!(saved_example.request.url, format!("http://{address}/items"));
    assert!(saved_example.request.headers.iter().any(|header| {
        header.name.eq_ignore_ascii_case("x-ui-script")
            && header.value == "[redacted]"
            && header.redacted
    }));
    let refreshed_example = pocketfox_core::update_response_example(
        &collection.path,
        "saved-one",
        &saved_example.id,
        &pocketfox_core::ResponseExampleDraft {
            name: "Scripted response refreshed".into(),
            description: "Updated from a later execution".into(),
            tags: saved_example.tags.clone(),
            variant: pocketfox_core::ResponseExampleVariant::Success,
            environment_id: None,
            make_default: false,
            acknowledge_response_body_secrets: true,
        },
        effective_request,
        state.result.as_ref().unwrap().as_ref().unwrap(),
    )
    .unwrap();
    assert_eq!(refreshed_example.id, saved_example.id);
    assert!(refreshed_example.is_default);
    let sent_request = String::from_utf8_lossy(&server.join().unwrap()).to_ascii_lowercase();
    assert!(sent_request.starts_with("get /items http/1.1"));
    assert!(sent_request.contains("x-ui-script: local-token"));
    let history = pocketfox_core::list_execution_history(
        &history_root,
        Some(&collection.id),
        Some("saved-one"),
    )
    .unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].status_code, Some(201));
    state.select_document(second_id);
    assert_eq!(state.method, "DELETE");
    assert_eq!(state.url_input, "https://api.example.test/other");
    std::fs::remove_dir_all(history_root).unwrap();
}

#[test]
fn canceling_desktop_request_closes_socket_and_records_canceled_result() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
        time::{Duration, Instant},
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (response_started, response_started_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let mut request = [0; 1024];
        if let Err(error) = stream.read(&mut request) {
            response_started.send(Err(error.to_string())).unwrap();
            let mut after_cancel = [0; 1];
            return stream.read(&mut after_cancel);
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\npartial")
            .unwrap();
        response_started.send(Ok(())).unwrap();
        let mut after_cancel = [0; 1];
        stream.read(&mut after_cancel)
    });

    let mut state = state();
    state.url_input = format!("http://{address}/slow-body");
    state.send();
    let server_read = response_started_rx
        .recv_timeout(Duration::from_secs(32))
        .expect("server should report the request read");
    if let Err(error) = server_read {
        state
            .active_document_mut()
            .poll_request(&egui::Context::default());
        let document = state.active_document_mut();
        panic!(
            "server timed out before receiving an HTTP request: {error}; events: {:#?}",
            document.network_events,
        );
    }
    state.cancel_request();

    let context = egui::Context::default();
    let started = Instant::now();
    while state.active_document_mut().pending.is_some() {
        state.active_document_mut().poll_request(&context);
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        state
            .active_document_mut()
            .result
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap_err(),
        "request canceled"
    );
    let socket_close = server.join().unwrap();
    assert!(
        matches!(socket_close, Ok(0))
            || socket_close
                .is_err_and(|error| { error.kind() == std::io::ErrorKind::ConnectionReset })
    );
}

#[test]
fn switching_request_tabs_preserves_each_draft() {
    let mut state = state();
    state.method = "POST".to_owned();
    state.url_input = "https://api.example.com/one".to_owned();
    state.request_tab = RequestTab::Settings;
    state.new_document();
    let second_id = state.id;
    state.method = "DELETE".to_owned();
    state.url_input = "https://api.example.com/two".to_owned();
    assert!(matches!(state.request_tab, RequestTab::Params));

    state.select_document(1);
    assert_eq!(state.method, "POST");
    assert_eq!(state.url_input, "https://api.example.com/one");
    assert!(matches!(state.request_tab, RequestTab::Settings));
    state.select_document(second_id);
    assert_eq!(state.method, "DELETE");
    assert_eq!(state.url_input, "https://api.example.com/two");
    state.select_adjacent_document(-1);
    assert_eq!(state.method, "POST");
    state.select_adjacent_document(1);
    assert_eq!(state.method, "DELETE");
    state.select_adjacent_document(1);
    assert_eq!(state.method, "POST", "tab cycling wraps to the first tab");
}

#[test]
fn background_request_result_stays_with_its_originating_tab() {
    let mut state = state();
    let first_id = state.id;
    let (_first_sender, first_receiver) = mpsc::channel();
    state.pending = Some(first_receiver);

    state.new_document();
    let second_id = state.id;
    let (second_sender, second_receiver) = mpsc::channel();
    state.active_document_mut().pending = Some(second_receiver);
    second_sender
        .send((Err("second tab failed".to_owned()), None))
        .unwrap();

    state.select_document(first_id);
    state.poll_request(&egui::Context::default());

    let first = state
        .documents
        .iter()
        .find(|document| document.id == first_id)
        .unwrap();
    assert!(first.pending.is_some());
    assert!(first.result.is_none());

    let second = state
        .documents
        .iter()
        .find(|document| document.id == second_id)
        .unwrap();
    assert!(second.pending.is_none());
    assert_eq!(
        second
            .result
            .as_ref()
            .and_then(|result| result.as_ref().err())
            .map(String::as_str),
        Some("second tab failed")
    );
    assert_eq!(state.id, first_id);
}

#[test]
fn opening_saved_request_creates_a_populated_draft_tab() {
    use pocketfox_core::{load_collection_environment, open_workspace};
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    let root = std::env::temp_dir().join(format!(
        "pocketfox-ui-workspace-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let collection = root.join("collections/example.pfox");
    fs::create_dir_all(collection.join("requests")).unwrap();
    fs::write(
        root.join("workspace.json"),
        r#"{"kind":"workspace","name":"Test","variables":[{"name":"scope_host","value":"https://workspace.example.test","enabled":true}]}"#,
    )
    .unwrap();
    fs::write(root.join("collections.json"), r#"{"kind":"workspace_collections","collections":[{"id":"example","name":"Example","path":"collections/example.pfox","path_kind":"workspace_relative"}]}"#).unwrap();
    fs::write(collection.join("collection.json"), r#"{"kind":"collection","id":"example","name":"Example","variables":[{"name":"scope_host","value":"https://collection.example.test","enabled":true}],"requests":[{"id":"saved-one","name":"Saved request","file":"requests/saved-one.json"}]}"#).unwrap();
    fs::write(collection.join("requests/saved-one.json"), r#"{"kind":"request","schema_version":1,"id":"saved-one","name":"Saved request","description":"Creates a **user**.","tags":["users","smoke"],"request":{"method":"POST","url":"https://api.example.test/items","query_params":[{"name":"tag","value":"fox","enabled":true,"description":"filter"}],"headers":[],"body":{"kind":"raw","text":"{}","content_type":"application/json"},"settings":{"timeout_ms":4500,"follow_redirects":false,"max_redirects":4,"strip_sensitive_headers_on_cross_origin":false,"additional_sensitive_headers":["X-Private"]}}}"#).unwrap();

    let mut state = WorkbenchState::with_workspace(
        Application::new().expect("application should initialize"),
        open_workspace(&root),
    );
    let fresh_scope = state
        .active_document_mut()
        .variable_scopes()
        .resolve("scope_host")
        .unwrap()
        .unwrap();
    assert_eq!(fresh_scope.value, "https://workspace.example.test");
    assert_eq!(
        fresh_scope.winning_scope,
        pocketfox_core::VariableScope::Workspace
    );
    state.compact_sidebar_open = true;
    state.open_saved_request("example", "saved-one");
    assert!(!state.compact_sidebar_open);
    assert!(!state.is_dirty());
    let saved_request_tab = state.id;
    let existing_tab_count = state.documents.len();
    let other_tab = state.documents[0].id;
    let original_description = state.description.clone();
    state.description = "unsaved local edit".into();
    state.select_document(other_tab);
    state.compact_sidebar_open = true;
    state.open_saved_request("example", "saved-one");
    assert!(!state.compact_sidebar_open);
    assert_eq!(state.documents.len(), existing_tab_count);
    assert_eq!(state.id, saved_request_tab);
    assert_eq!(state.description, "unsaved local edit");
    state.description = original_description;
    let scopes = state.active_document_mut().variable_scopes();
    let resolved = scopes.resolve("scope_host").unwrap().unwrap();
    assert_eq!(resolved.value, "https://collection.example.test");
    assert_eq!(
        resolved.winning_scope,
        pocketfox_core::VariableScope::Collection
    );
    assert_eq!(
        resolved.shadowed[0].scope,
        pocketfox_core::VariableScope::Workspace
    );
    let clean_request_id = state.id;
    state.request_close_document(clean_request_id);
    assert!(!state.close_confirmation_pending());
    state.open_saved_request("example", "saved-one");
    assert!(!state.is_dirty());
    assert_eq!(state.description, "Creates a **user**.");
    assert_eq!(state.tags_text, "users\nsmoke");
    assert_eq!(state.request_timeout_ms, 4_500);
    assert!(!state.follow_redirects);
    assert_eq!(state.max_redirects, 4);
    assert!(!state.strip_sensitive_headers_on_cross_origin);
    assert!(state.record_history);
    assert_eq!(state.sensitive_headers_text, "X-Private");

    let other_tab_index = state.documents.len();
    let mut other_request_tab = RequestDocument::new(
        99_999,
        std::sync::Arc::clone(&state.documents[state.active_document].application),
    );
    other_request_tab.saved_collection_id = Some("example".into());
    state.documents.push(other_request_tab);

    state.open_environment_editor();
    state.new_environment_name = "Staging".into();
    state.create_environment_from_editor();
    let environment_id = state
        .editing_environment
        .as_ref()
        .unwrap()
        .profile
        .id
        .clone();
    state
        .editing_environment
        .as_mut()
        .unwrap()
        .profile
        .variables
        .push(NameValue::new("base_url", "https://staging.example.test"));
    state.save_environment_from_editor();
    assert_eq!(state.selected_environment.as_ref().unwrap().name, "Staging");
    assert_eq!(state.documents[other_tab_index].environments.len(), 1);
    let saved_environment = load_collection_environment(&collection, &environment_id).unwrap();
    state
        .editing_environment
        .as_mut()
        .unwrap()
        .profile
        .variables
        .push(NameValue::new(
            "DATABASE_URL",
            "mongodb://admin:long-password@db.example.test/app",
        ));
    state
        .editing_environment
        .as_mut()
        .unwrap()
        .profile
        .variables
        .push(NameValue::new(
            "CACHE_URL",
            "mongodb://cache:another-password@cache.example.test/app",
        ));
    state.save_environment_from_editor();
    let review = state.environment_secret_review.as_ref().unwrap();
    assert_eq!(review.findings.len(), 2);
    assert!(!format!("{:?}", review.findings).contains("long-password"));
    assert!(!format!("{:?}", review.findings).contains("another-password"));
    assert_eq!(
        load_collection_environment(&collection, &environment_id)
            .unwrap()
            .profile,
        saved_environment.profile
    );
    state
        .environment_secret_review
        .as_mut()
        .unwrap()
        .confirmed_false_positives[0] = true;
    state.save_environment_from_editor();
    assert!(state.environment_secret_review.is_some());
    assert_eq!(
        load_collection_environment(&collection, &environment_id)
            .unwrap()
            .profile,
        saved_environment.profile
    );
    state
        .environment_secret_review
        .as_mut()
        .unwrap()
        .confirmed_false_positives[1] = true;
    state.save_environment_from_editor();
    assert!(state.environment_secret_review.is_none());
    assert!(
        load_collection_environment(&collection, &environment_id)
            .unwrap()
            .profile
            .variables
            .iter()
            .any(|variable| variable.value.contains("long-password"))
    );
    state.select_environment(Some(&environment_id));
    assert_eq!(
        state.active_document_mut().variable_scopes().environment["base_url"].value,
        "https://staging.example.test"
    );
    state.documents[other_tab_index].selected_environment = state.selected_environment.clone();
    state.editing_environment.as_mut().unwrap().profile.name = "Staging QA".into();
    state.save_environment_from_editor();
    assert!(state.environment_secret_review.is_some());
    state
        .environment_secret_review
        .as_mut()
        .unwrap()
        .confirmed_false_positives
        .iter_mut()
        .for_each(|confirmed| *confirmed = true);
    state.save_environment_from_editor();
    assert_eq!(state.environments[0].name, "Staging QA");
    assert_eq!(
        state.documents[other_tab_index]
            .selected_environment
            .as_ref()
            .unwrap()
            .name,
        "Staging QA"
    );
    state.delete_environment_from_editor();
    assert!(state.environments.is_empty());
    assert!(state.selected_environment.is_none());
    assert!(state.documents[other_tab_index].environments.is_empty());
    assert!(
        state.documents[other_tab_index]
            .selected_environment
            .is_none()
    );
    state.documents.remove(other_tab_index);

    assert_eq!(state.document_tabs().len(), 2);
    assert_eq!(state.title, "Saved request");
    assert_eq!(state.method, "POST");
    assert_eq!(state.url_input, "https://api.example.test/items?tag=fox");
    assert_eq!(state.params[0].description, "filter");
    assert_eq!(state.body_texts[&super::RequestBodyMode::Json], "{}");
    state.params[0].value = "updated".into();
    state.url_input = pocketfox_core::compose_url_query(&state.url, &state.params).unwrap();
    assert!(state.is_dirty());
    state.auth_scheme = super::AuthScheme::Bearer;
    state.auth_value = "plaintext-secret".into();
    state.save_active();
    assert!(
        state
            .workspace_error
            .as_deref()
            .unwrap()
            .contains("literal credentials are kept only in the local draft")
    );
    state.auth_value = "{{access_token}}".into();
    state.save_active();
    assert!(state.workspace_error.is_none());
    state.description = "Creates users with **JSON**.".into();
    state.tags_text = " users \nsmoke\nusers\n".into();
    state.pre_request_script = "pm.test('keep me', () => {});".into();
    state.post_response_script = "pm.environment.set('ok', true);".into();
    state.record_history = false;
    state.save_active();
    assert!(state.workspace_error.is_none());
    assert!(!state.is_dirty());
    let persisted = load_collection_request(&collection, "saved-one").unwrap();
    assert_eq!(persisted.query_params[0].value, "updated");
    assert_eq!(persisted.description, "Creates users with **JSON**.");
    assert_eq!(persisted.tags, ["users", "smoke"]);
    assert_eq!(
        persisted.authorization,
        pocketfox_core::AuthorizationDraft::Bearer {
            token: "{{access_token}}".into(),
        }
    );
    assert!(!persisted.record_history);
    assert_eq!(
        persisted.pre_request_script,
        "pm.test('keep me', () => {});"
    );
    assert_eq!(
        persisted.post_response_script,
        "pm.environment.set('ok', true);"
    );
    state.description = "mongodb://pocketfox:long-password@db.example.test/app".into();
    state.save_active();
    assert_eq!(state.secret_leak_review.as_ref().unwrap().findings.len(), 1);
    assert_eq!(
        load_collection_request(&collection, "saved-one")
            .unwrap()
            .description,
        "Creates users with **JSON**."
    );
    state.confirm_secret_leak_review();
    assert!(
        state
            .workspace_error
            .as_deref()
            .unwrap()
            .contains("Review every finding")
    );
    state
        .secret_leak_review
        .as_mut()
        .unwrap()
        .confirmed_false_positives[0] = true;
    state.confirm_secret_leak_review();
    assert_eq!(
        load_collection_request(&collection, "saved-one")
            .unwrap()
            .description,
        "mongodb://pocketfox:long-password@db.example.test/app"
    );
    state.description = "Creates users with **JSON**.".into();
    state.save_active();
    state.open_saved_request("example", "saved-one");
    assert!(matches!(state.auth_scheme, super::AuthScheme::Bearer));
    assert_eq!(state.auth_value, "{{access_token}}");
    assert_eq!(state.description, "Creates users with **JSON**.");
    assert_eq!(state.tags_text, "users\nsmoke");
    assert_eq!(state.pre_request_script, "pm.test('keep me', () => {});");
    assert_eq!(
        state.post_response_script,
        "pm.environment.set('ok', true);"
    );
    assert!(!state.is_dirty());
    state.description.push_str(" edited");
    assert!(state.is_dirty());
    let modified_request_id = state.id;
    state.request_close_document(modified_request_id);
    assert!(state.close_confirmation_pending());
    assert_eq!(state.close_confirmation_title(), Some("Saved request"));
    state.cancel_close_document();

    state.new_document();
    let draft_id = state.id;
    state.request_close_document(draft_id);
    assert!(state.close_confirmation_pending());
    assert_eq!(state.close_confirmation_title(), Some("New Request"));
    state.save_and_close_document();
    assert!(state.save_dialog.is_some());
    assert!(!state.close_confirmation_pending());
    let dialog = state.save_dialog.as_mut().unwrap();
    dialog.collection_id = "example".into();
    dialog.name = "Another request".into();
    state.save_dialog.as_mut().unwrap().description =
        "mongodb://pocketfox:long-password@db.example.test/app".into();
    state.save_as_new();
    assert!(state.secret_leak_review.is_some());
    assert_eq!(
        open_workspace(&root).unwrap().collections[0].requests.len(),
        1
    );
    state
        .secret_leak_review
        .as_mut()
        .unwrap()
        .confirmed_false_positives[0] = true;
    state.confirm_secret_leak_review();
    assert!(state.close_after_save.is_none());
    assert!(
        state
            .documents
            .iter()
            .all(|document| document.id != draft_id)
    );
    let workspace = open_workspace(&root).unwrap();
    assert_eq!(workspace.collections[0].requests.len(), 2);
    assert_eq!(workspace.collections[0].requests[1].name, "Another request");
    state.reorder_collection_tree_item("example", None, "another-request", 0);
    let workspace = open_workspace(&root).unwrap();
    assert_eq!(workspace.collections[0].requests[0].id, "another-request");
    state.open_create_folder_dialog("example", None);
    state.collection_folder_dialog.as_mut().unwrap().name = "Auth".into();
    state.save_folder_dialog();
    let workspace = open_workspace(&root).unwrap();
    let folder_id = workspace.collections[0]
        .items
        .iter()
        .find_map(|item| match item {
            pocketfox_core::CollectionItemSummary::Folder(folder) => Some(folder.id.clone()),
            _ => None,
        })
        .expect("new folder should be listed in the collection tree");
    state.open_scripts_editor("example", None, "Example");
    let scripts_dialog = state.collection_scripts_dialog.as_mut().unwrap();
    scripts_dialog.pre_request = "pm.variables.set('root', 'yes');".into();
    let scripts_dialog = state.collection_scripts_dialog.clone().unwrap();
    state.save_scripts_editor(&scripts_dialog);
    assert_eq!(
        pocketfox_core::load_collection_scripts(&collection, None)
            .unwrap()
            .pre_request,
        "pm.variables.set('root', 'yes');"
    );
    state.open_scripts_editor("example", Some(&folder_id), "Auth");
    state
        .collection_scripts_dialog
        .as_mut()
        .unwrap()
        .post_response = "pm.test('auth', () => {});".into();
    let scripts_dialog = state.collection_scripts_dialog.clone().unwrap();
    state.save_scripts_editor(&scripts_dialog);
    assert_eq!(
        pocketfox_core::load_collection_scripts(&collection, Some(&folder_id))
            .unwrap()
            .post_response,
        "pm.test('auth', () => {});"
    );
    state.move_request_to_folder("example", "another-request", Some(&folder_id));
    let workspace = open_workspace(&root).unwrap();
    assert!(matches!(
        &workspace.collections[0].items[0],
        pocketfox_core::CollectionItemSummary::Request(request) if request.id == "saved-one"
    ));
    assert!(matches!(
        &workspace.collections[0].items[1],
        pocketfox_core::CollectionItemSummary::Folder(folder)
            if matches!(&folder.items[0], pocketfox_core::CollectionItemSummary::Request(request) if request.id == "another-request")
    ));
    state.open_create_folder_dialog("example", None);
    state.collection_folder_dialog.as_mut().unwrap().name = "Parent".into();
    state.save_folder_dialog();
    let parent_folder_id = open_workspace(&root).unwrap().collections[0]
        .items
        .iter()
        .find_map(|item| match item {
            pocketfox_core::CollectionItemSummary::Folder(folder) if folder.name == "Parent" => {
                Some(folder.id.clone())
            }
            _ => None,
        })
        .expect("new parent folder should appear in refreshed workspace state");
    state.move_folder("example", &folder_id, Some(&parent_folder_id));
    let workspace = open_workspace(&root).unwrap();
    assert!(matches!(
        &workspace.collections[0].items[1],
        pocketfox_core::CollectionItemSummary::Folder(parent)
            if parent.id == parent_folder_id
                && matches!(&parent.items[0], pocketfox_core::CollectionItemSummary::Folder(folder)
                    if folder.id == folder_id
                        && matches!(&folder.items[0], pocketfox_core::CollectionItemSummary::Request(request)
                            if request.id == "another-request"))
    ));
    state.open_collection_dialog();
    state.collection_dialog = Some("Created from UI".into());
    state.create_collection_from_dialog();
    let workspace = open_workspace(&root).unwrap();
    assert_eq!(workspace.collections.len(), 2);
    assert_eq!(workspace.collections[1].name, "Created from UI");
    state.open_collection_rename_dialog("example", "Saved request collection");
    state.collection_dialog = Some("Renamed in UI".into());
    state.rename_collection_from_dialog();
    let workspace = open_workspace(&root).unwrap();
    assert_eq!(workspace.collections[0].id, "example");
    assert_eq!(workspace.collections[0].name, "Renamed in UI");
    assert_eq!(workspace.collections[0].requests.len(), 2);
    state.open_saved_request("example", "saved-one");
    state.open_request_rename_dialog("example", "saved-one", "Saved request");
    state.request_rename_dialog.as_mut().unwrap().name = "Renamed request".into();
    state.rename_request_from_dialog();
    assert_eq!(state.title, "Renamed request");
    assert!(state.is_dirty());
    assert!(state.description.ends_with(" edited"));
    assert_eq!(
        load_collection_request(&collection, "saved-one")
            .unwrap()
            .name,
        "Renamed request"
    );
    state.duplicate_request_from_sidebar("example", "saved-one", "Renamed request copy");
    assert_eq!(state.title, "Renamed request copy");
    assert_eq!(
        state.saved_request_id.as_deref(),
        Some("renamed-request-copy")
    );
    assert_eq!(
        load_collection_request(&collection, "renamed-request-copy")
            .unwrap()
            .description,
        "Creates users with **JSON**."
    );
    state.open_collection_dialog();
    state.collection_dialog = Some("Move target".into());
    state.create_collection_from_dialog();
    state.move_request_to_collection("example", "renamed-request-copy", "move-target");
    assert_eq!(state.saved_collection_id.as_deref(), Some("move-target"));
    assert_eq!(
        state.saved_request_id.as_deref(),
        Some("renamed-request-copy")
    );
    assert!(load_collection_request(&collection, "renamed-request-copy").is_err());
    assert!(
        load_collection_request(
            root.join("collections/move-target.pfox"),
            "renamed-request-copy"
        )
        .is_ok()
    );
    let moved_collection = root.join("collections/move-target.pfox");
    let history_entry = moved_collection.join("history/renamed-request-copy/run.json");
    fs::create_dir_all(history_entry.parent().unwrap()).unwrap();
    fs::write(&history_entry, "{}").unwrap();
    state.open_request_delete_dialog("move-target", "renamed-request-copy");
    assert!(!state.request_delete_blocker());
    assert_eq!(
        state
            .request_delete_dialog
            .as_ref()
            .unwrap()
            .preview
            .child_count(),
        1
    );
    state.delete_request_from_dialog();
    assert!(load_collection_request(&moved_collection, "renamed-request-copy").is_err());
    assert!(!history_entry.exists());
    assert!(state.documents.iter().all(|document| {
        document.saved_collection_id.as_deref() != Some("move-target")
            || document.saved_request_id.as_deref() != Some("renamed-request-copy")
    }));
    state.open_collection_run_dialog("example");
    let selection = state.collection_run_dialog.as_ref().unwrap();
    assert_eq!(selection.requests.len(), 2);
    assert!(
        selection
            .preflight
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .can_start()
    );
    assert_eq!(selection.requests[0].id, "saved-one");
    assert_eq!(selection.requests[0].method, "POST");
    assert_eq!(selection.requests[0].url, "https://api.example.test/items");
    state.move_collection_run_request(1, -1);
    let selection = state.collection_run_dialog.as_ref().unwrap();
    assert_eq!(selection.requests[0].id, "another-request");
    state.collection_run_dialog = None;
    state.collection_run_running = true;
    state.open_collection_run_dialog("example");
    assert!(state.collection_run_dialog.is_none());
    assert_eq!(
        state.workspace_error.as_deref(),
        Some("A collection run is already in progress")
    );
    state.collection_run_running = false;
    let folder_id =
        pocketfox_core::create_collection_folder(&collection, None, "Delete me").unwrap();
    let nested_folder_id =
        pocketfox_core::create_collection_folder(&collection, Some(&folder_id), "Nested").unwrap();
    pocketfox_core::move_collection_request_to_folder(
        &collection,
        "another-request",
        Some(&folder_id),
    )
    .unwrap();
    state.workspace = open_workspace(&root);
    state.open_folder_collection_run_dialog("example", &nested_folder_id);
    assert!(
        state
            .collection_run_dialog
            .as_ref()
            .unwrap()
            .requests
            .is_empty()
    );
    state.collection_run_dialog = None;
    state.open_folder_collection_run_dialog("example", &folder_id);
    let run_selection = state.collection_run_dialog.as_ref().unwrap();
    assert_eq!(run_selection.scope_name, "Folder · Delete me");
    assert_eq!(run_selection.requests.len(), 1);
    assert_eq!(run_selection.requests[0].id, "another-request");
    state.collection_run_dialog = None;
    state.open_folder_delete_dialog("example", &folder_id);
    assert_eq!(
        state
            .folder_delete_dialog
            .as_ref()
            .unwrap()
            .preview
            .request_count(),
        1
    );
    state.open_saved_request("example", "another-request");
    let saved_request_path = collection.join("requests/another-request.json");
    let saved_request_bytes = fs::read(&saved_request_path).unwrap();
    let original_url = state.active_document_mut().url_input.clone();
    state.active_document_mut().url_input = "https://edited.example.test/".into();
    assert!(state.folder_delete_blocker());
    state.delete_folder_from_dialog();
    assert!(
        state.workspace_error.as_deref().is_some_and(|error| {
            error.contains("Save or close modified or running request tabs")
        })
    );
    assert_eq!(fs::read(&saved_request_path).unwrap(), saved_request_bytes);
    state.active_document_mut().url_input = original_url;
    let (_sender, receiver) = mpsc::channel();
    state.active_document_mut().pending = Some(receiver);
    assert!(state.folder_delete_blocker());
    state.delete_folder_from_dialog();
    assert!(
        state.workspace_error.as_deref().is_some_and(|error| {
            error.contains("Save or close modified or running request tabs")
        })
    );
    assert_eq!(fs::read(&saved_request_path).unwrap(), saved_request_bytes);
    state.active_document_mut().pending = None;
    assert!(!state.folder_delete_blocker());
    state.delete_folder_from_dialog();
    assert!(load_collection_request(&collection, "another-request").is_err());
    assert!(state.documents.iter().all(|document| {
        document.saved_collection_id.as_deref() != Some("example")
            || document.saved_request_id.as_deref() != Some("another-request")
    }));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn saved_workspace_variables_sync_to_clean_tabs_and_preserve_dirty_edits() {
    use std::{fs, time::SystemTime};

    let root = std::env::temp_dir().join(format!(
        "pocketfox-variable-sync-{}",
        SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    open_or_create_workspace(&root).unwrap();
    let root = fs::canonicalize(root).unwrap();
    let mut state = state();
    state.workspace = open_workspace(&root);
    state.documents[0].workspace_root = Some(root.clone());
    state.new_document();

    let persisted = vec![NameValue::new("apiUrl", "https://new.example.test")];
    let snapshot = pocketfox_core::save_workspace_variable_values(&root, &persisted, "[]").unwrap();
    state.documents[0].workspace_variables = persisted.clone();
    state.documents[0].workspace_variable_snapshot = snapshot.clone();
    state.documents[0].pending_variable_scope_update = Some(super::PersistedVariableScopeUpdate {
        collection: false,
        path: root.clone(),
        variables: persisted.clone(),
        snapshot: snapshot.clone(),
    });
    state.apply_pending_variable_scope_update(0);

    assert_eq!(state.documents[1].workspace_variables, persisted);
    assert_eq!(state.documents[1].workspace_variable_snapshot, snapshot);

    let collection = root.join("collections").join("api");
    fs::create_dir_all(&collection).unwrap();
    fs::write(
        collection.join("collection.json"),
        r#"{"kind":"collection","schema_version":1,"id":"api","name":"API","requests":[]}"#,
    )
    .unwrap();
    let collection_values = vec![NameValue::new("region", "test")];
    let collection_snapshot =
        pocketfox_core::save_collection_variable_values(&collection, &collection_values, "[]")
            .unwrap();
    for document in &mut state.documents {
        document.collection_path = Some(collection.clone());
    }
    state.documents[0].collection_variables = collection_values.clone();
    state.documents[0].collection_variable_snapshot = collection_snapshot.clone();
    state.documents[0].pending_variable_scope_update = Some(super::PersistedVariableScopeUpdate {
        collection: true,
        path: collection,
        variables: collection_values.clone(),
        snapshot: collection_snapshot.clone(),
    });
    state.apply_pending_variable_scope_update(0);
    assert_eq!(state.documents[1].collection_variables, collection_values);
    assert_eq!(
        state.documents[1].collection_variable_snapshot,
        collection_snapshot
    );

    let unsaved = vec![NameValue::new("draft", "keep-me")];
    state.documents[1].workspace_variables = unsaved.clone();
    state.documents[0].pending_variable_scope_update = Some(super::PersistedVariableScopeUpdate {
        collection: false,
        path: root.clone(),
        variables: persisted.clone(),
        snapshot: snapshot.clone(),
    });
    state.apply_pending_variable_scope_update(0);
    assert_eq!(state.documents[1].workspace_variables, unsaved);
    assert!(
        state.documents[1]
            .variable_error
            .as_deref()
            .unwrap()
            .contains("changed in another tab")
    );

    let next = vec![NameValue::new("apiUrl", "https://changed.example.test")];
    let next_snapshot = pocketfox_core::save_workspace_variable_values(
        &root,
        &next,
        &state.documents[0].workspace_variable_snapshot,
    )
    .unwrap();
    state.documents[0].workspace_variables = next.clone();
    state.documents[0].workspace_variable_snapshot = next_snapshot.clone();
    state.documents[0].pending_variable_scope_update = Some(super::PersistedVariableScopeUpdate {
        collection: false,
        path: root.clone(),
        variables: next,
        snapshot: next_snapshot,
    });
    state.apply_pending_variable_scope_update(0);

    assert_eq!(state.documents[1].workspace_variables, unsaved);
    assert!(
        state.documents[1]
            .variable_error
            .as_deref()
            .unwrap()
            .contains("changed in another tab")
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn closing_a_draft_requires_confirm_or_cancel() {
    let mut state = state();
    state.new_document();
    let id = state.id;
    state.request_close_document(id);
    assert!(state.close_confirmation_pending());
    assert_eq!(state.close_confirmation_title(), Some("New Request"));
    assert_eq!(state.document_tabs().len(), 2);

    state.cancel_close_document();
    assert_eq!(state.document_tabs().len(), 2);
    state.request_close_document(id);
    state.discard_close_document();
    assert_eq!(state.document_tabs().len(), 1);
}

#[test]
fn discarding_a_running_request_cancels_it_before_closing_the_tab() {
    let mut state = state();
    let (cancel_sender, mut cancel_receiver) = tokio::sync::oneshot::channel();
    let (_result_sender, result_receiver) = mpsc::channel();
    let id = state.id;
    state.pending_cancel = Some(cancel_sender);
    state.pending = Some(result_receiver);

    state.request_close_document(id);
    assert!(state.close_confirmation_pending());
    state.discard_close_document();

    assert_eq!(cancel_receiver.try_recv(), Ok(()));
    assert_eq!(state.document_tabs().len(), 1);
}

#[test]
fn discarding_the_last_tab_leaves_a_fresh_draft() {
    let mut state = state();
    state.request_close_document(state.id);
    state.discard_close_document();
    assert_eq!(state.document_tabs().len(), 1);
    assert_eq!(state.method, "GET");
    assert!(state.url_input.is_empty());
}

#[test]
fn cancel_request_signals_only_the_active_execution() {
    let mut state = state();
    let (cancel_sender, mut cancel_receiver) = tokio::sync::oneshot::channel();
    let (_result_sender, result_receiver) = mpsc::channel();
    state.pending_cancel = Some(cancel_sender);
    state.pending = Some(result_receiver);

    assert!(state.can_cancel_request());
    state.cancel_request();
    assert!(!state.can_cancel_request());
    assert_eq!(cancel_receiver.try_recv(), Ok(()));
}

#[test]
fn cancellation_drops_the_in_flight_future() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    struct DropFlag(Arc<AtomicBool>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let dropped = Arc::new(AtomicBool::new(false));
    let guard = DropFlag(Arc::clone(&dropped));
    let request = async move {
        let _guard = guard;
        std::future::pending::<()>().await;
    };
    let (cancel_sender, cancel_receiver) = tokio::sync::oneshot::channel();
    cancel_sender
        .send(())
        .expect("cancel signal should be delivered");
    let result = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("test runtime should start")
        .block_on(run_until_cancel(request, cancel_receiver));

    assert_eq!(result, Err(()));
    assert!(dropped.load(Ordering::SeqCst));
}
