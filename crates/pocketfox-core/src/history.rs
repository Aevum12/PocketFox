use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_ENTRIES_PER_REQUEST: usize = 100;

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionHistoryRetention {
    #[serde(default = "history_enabled_by_default")]
    pub enabled: bool,
    pub max_entries_per_request: usize,
    pub max_age_days: Option<u64>,
    pub max_bytes: Option<u64>,
}

impl Default for ExecutionHistoryRetention {
    fn default() -> Self {
        Self {
            enabled: true,
            max_entries_per_request: MAX_ENTRIES_PER_REQUEST,
            max_age_days: Some(30),
            max_bytes: Some(32 * 1024 * 1024),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionHistoryResult {
    Response,
    TransportError,
    ValidationError,
    ScriptError,
}

impl ExecutionHistoryResult {
    fn as_str(self) -> &'static str {
        match self {
            Self::Response => "response",
            Self::TransportError => "transport_error",
            Self::ValidationError => "validation_error",
            Self::ScriptError => "script_error",
        }
    }

    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "response" => Ok(Self::Response),
            "transport_error" => Ok(Self::TransportError),
            "validation_error" => Ok(Self::ValidationError),
            "script_error" => Ok(Self::ScriptError),
            _ => Err(format!("unsupported execution history result `{value}`")),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutionHistorySummary {
    pub execution_id: String,
    pub executed_at: String,
    pub environment_id: Option<String>,
    pub duration_ms: Option<u64>,
    pub result: ExecutionHistoryResult,
    pub status_code: Option<u16>,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutionHistoryEntry {
    pub execution_id: String,
    pub collection_id: String,
    pub request_id: String,
    pub request_file: String,
    pub executed_at: String,
    pub environment_id: Option<String>,
    pub duration_ms: Option<u64>,
    pub result: ExecutionHistoryResult,
    pub status_code: Option<u16>,
    pub size_bytes: u64,
}

pub fn record_execution_history(
    workspace_root: impl AsRef<Path>,
    collection_id: &str,
    request_id: &str,
    summary: ExecutionHistorySummary,
) -> Result<Option<ExecutionHistoryEntry>, String> {
    let retention = execution_history_retention(&workspace_root)?;
    if !retention.enabled {
        return Ok(None);
    }
    validate_component(collection_id)?;
    validate_component(request_id)?;
    validate_component(&summary.execution_id)?;
    let _write_lock = crate::storage_lock::workspace_write_lock(workspace_root.as_ref())?;
    let retention = execution_history_retention(&workspace_root)?;
    if !retention.enabled {
        return Ok(None);
    }
    let entry = ExecutionHistoryEntry {
        request_file: format!("requests/{request_id}.json"),
        execution_id: summary.execution_id,
        collection_id: collection_id.to_owned(),
        request_id: request_id.to_owned(),
        executed_at: summary.executed_at,
        environment_id: summary.environment_id,
        duration_ms: summary.duration_ms,
        result: summary.result,
        status_code: summary.status_code,
        size_bytes: summary.size_bytes,
    };
    let directory = request_history_directory(workspace_root.as_ref(), collection_id, request_id);
    ensure_history_directory(workspace_root.as_ref(), collection_id, request_id)?;
    ensure_runtime_gitignore(workspace_root.as_ref())?;
    let path = directory.join(format!("{}.json", entry.execution_id));
    write_entry(&path, &entry)?;
    prune_request_history(&directory, retention.max_entries_per_request)?;
    if (retention.max_age_days.is_some() || retention.max_bytes.is_some())
        && workspace_prune_due(workspace_root.as_ref(), &retention, &path)
        && let Err(error) = prune_workspace_history(workspace_root.as_ref(), &retention)
    {
        forget_prune(workspace_root.as_ref());
        return Err(error);
    }
    Ok(Some(entry))
}

// Avoid walking and reading the entire history for every request. Recheck
// after one minute or after a bounded amount of newly written data.
fn prune_checks() -> &'static std::sync::Mutex<BTreeMap<PathBuf, (std::time::Instant, u64)>> {
    static CHECKS: std::sync::OnceLock<
        std::sync::Mutex<BTreeMap<PathBuf, (std::time::Instant, u64)>>,
    > = std::sync::OnceLock::new();
    CHECKS.get_or_init(Default::default)
}

fn workspace_prune_due(root: &Path, retention: &ExecutionHistoryRetention, path: &Path) -> bool {
    use std::time::Instant;
    let Ok(mut checks) = prune_checks().lock() else {
        return true;
    };
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_owned());
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let threshold = retention
        .max_bytes
        .map(|n| (n / 32).clamp(1, 1024 * 1024))
        .unwrap_or(1024 * 1024);
    if let Some((last, bytes)) = checks.get_mut(&root) {
        *bytes = bytes.saturating_add(size);
        if last.elapsed() < std::time::Duration::from_secs(60) && *bytes < threshold {
            return false;
        }
        *last = Instant::now();
        *bytes = 0;
    } else {
        if checks.len() >= 128 {
            checks.clear();
        }
        checks.insert(root, (Instant::now(), 0));
    }
    true
}

fn forget_prune(root: &Path) {
    if let Ok(mut checks) = prune_checks().lock() {
        checks.remove(&fs::canonicalize(root).unwrap_or_else(|_| root.to_owned()));
    }
}

pub fn record_saved_request_execution_history(
    workspace_root: impl AsRef<Path>,
    collection_id: &str,
    request_id: &str,
    request_history_enabled: bool,
    summary: ExecutionHistorySummary,
) -> Result<Option<ExecutionHistoryEntry>, String> {
    if !request_history_enabled {
        return Ok(None);
    }
    record_execution_history(workspace_root, collection_id, request_id, summary)
}

pub fn record_saved_request_execution_history_with_events(
    workspace_root: impl AsRef<Path>,
    collection_id: &str,
    request_id: &str,
    request_history_enabled: bool,
    summary: ExecutionHistorySummary,
    event_sender: Option<&tokio::sync::mpsc::UnboundedSender<crate::NetworkEvent>>,
) -> Result<Option<ExecutionHistoryEntry>, String> {
    use crate::{NetworkEvent, NetworkEventComponent, NetworkEventLevel};

    let correlation_id = summary.execution_id.clone();
    let result = record_saved_request_execution_history(
        workspace_root,
        collection_id,
        request_id,
        request_history_enabled,
        summary,
    );
    let (level, message, outcome) = match (&result, request_history_enabled) {
        (_, false) => (
            NetworkEventLevel::Info,
            "execution history recording skipped",
            "disabled",
        ),
        (Ok(Some(_)), true) => (
            NetworkEventLevel::Info,
            "execution history recorded",
            "recorded",
        ),
        (Ok(None), true) => (
            NetworkEventLevel::Info,
            "execution history recording skipped",
            "not_recorded",
        ),
        (Err(_), true) => (
            NetworkEventLevel::Warning,
            "execution history could not be recorded",
            "failed",
        ),
    };
    let mut event = NetworkEvent::new(
        &correlation_id,
        level,
        NetworkEventComponent::Storage,
        message,
    );
    event
        .fields
        .insert("operation".into(), "record_execution_history".into());
    event.fields.insert("outcome".into(), outcome.into());
    if let Some(sender) = event_sender {
        let _ = sender.send(event);
    }
    result
}

fn history_enabled_by_default() -> bool {
    true
}

pub fn execution_history_retention(
    workspace_root: impl AsRef<Path>,
) -> Result<ExecutionHistoryRetention, String> {
    let workspace_root = workspace_root.as_ref();
    let runtime = workspace_root.join("runtime");
    match fs::symlink_metadata(&runtime) {
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Ok(_) => {
            return Err(format!(
                "runtime path is not a regular directory: {}",
                runtime.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ExecutionHistoryRetention::default());
        }
        Err(error) => return Err(format!("{}: {error}", runtime.display())),
    }
    let path = history_retention_path(workspace_root);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_file() => {
            let contents =
                fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            let retention: ExecutionHistoryRetention = serde_json::from_slice(&contents)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            validate_retention(&retention)?;
            Ok(retention)
        }
        Ok(_) => Err(format!(
            "history retention file is not a regular file: {}",
            path.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(ExecutionHistoryRetention::default())
        }
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

pub fn set_execution_history_retention(
    workspace_root: impl AsRef<Path>,
    retention: &ExecutionHistoryRetention,
) -> Result<(), String> {
    validate_retention(retention)?;
    let workspace_root = workspace_root.as_ref();
    let _write_lock = crate::storage_lock::workspace_write_lock(workspace_root)?;
    let runtime = workspace_root.join("runtime");
    ensure_directory(&runtime)?;
    ensure_runtime_gitignore(workspace_root)?;
    let path = history_retention_path(workspace_root);
    if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(format!(
            "history retention file must not be a symlink: {}",
            path.display()
        ));
    }
    let contents = serde_json::to_value(retention).map_err(|error| error.to_string())?;
    crate::workspace::atomic_write_json(&path, &contents)?;
    prune_workspace_history(workspace_root, retention)
}

fn validate_retention(retention: &ExecutionHistoryRetention) -> Result<(), String> {
    if retention.max_entries_per_request == 0 {
        return Err("history max_entries_per_request must be greater than zero".into());
    }
    if retention.max_age_days == Some(0) {
        return Err("history max_age_days must be greater than zero".into());
    }
    if retention.max_bytes == Some(0) {
        return Err("history max_bytes must be greater than zero".into());
    }
    Ok(())
}

fn history_retention_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join("runtime/history-retention.json")
}

pub fn list_execution_history(
    workspace_root: impl AsRef<Path>,
    collection_id: Option<&str>,
    request_id: Option<&str>,
) -> Result<Vec<ExecutionHistoryEntry>, String> {
    if let Some(id) = collection_id {
        validate_component(id)?;
    }
    if let Some(id) = request_id {
        validate_component(id)?;
    }
    let root = workspace_root.as_ref().join("runtime/history");
    match fs::symlink_metadata(&root) {
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Ok(_) => {
            return Err(format!(
                "history storage path is not a regular directory: {}",
                root.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", root.display())),
    }
    let mut entries = Vec::new();
    for collection in directories(&root)? {
        if collection_id
            .is_some_and(|selected| selected != collection.file_name().unwrap_or_default())
        {
            continue;
        }
        for request in directories(&collection)? {
            if request_id
                .is_some_and(|selected| selected != request.file_name().unwrap_or_default())
            {
                continue;
            }
            for file in json_files(&request)? {
                entries.push(read_entry(&file)?);
            }
        }
    }
    entries.sort_by(|left, right| right.executed_at.cmp(&left.executed_at));
    Ok(entries)
}

pub fn clear_execution_history(
    workspace_root: impl AsRef<Path>,
    collection_id: Option<&str>,
    request_id: Option<&str>,
) -> Result<usize, String> {
    if let Some(id) = collection_id {
        validate_component(id)?;
    }
    if let Some(id) = request_id {
        validate_component(id)?;
    }
    let _write_lock = crate::storage_lock::workspace_write_lock(workspace_root.as_ref())?;
    let root = workspace_root.as_ref().join("runtime/history");
    match fs::symlink_metadata(&root) {
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Ok(_) => {
            return Err(format!(
                "history storage path is not a regular directory: {}",
                root.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(format!("{}: {error}", root.display())),
    }
    let mut removed = 0;
    for collection in directories(&root)? {
        if collection_id
            .is_some_and(|selected| selected != collection.file_name().unwrap_or_default())
        {
            continue;
        }
        for request in directories(&collection)? {
            if request_id
                .is_some_and(|selected| selected != request.file_name().unwrap_or_default())
            {
                continue;
            }
            for path in json_files(&request)? {
                fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
                removed += 1;
            }
        }
    }
    prune_empty_history_directories(&root)?;
    Ok(removed)
}

pub fn execution_history_summary(
    execution: &crate::ScriptedHttpExecution,
    environment_id: Option<&str>,
) -> ExecutionHistorySummary {
    let (result, status_code, duration_ms, size_bytes) = match &execution.response {
        Ok(response) => (
            if execution.script_error.is_some() {
                ExecutionHistoryResult::ScriptError
            } else {
                ExecutionHistoryResult::Response
            },
            Some(response.status),
            Some(response.elapsed.as_millis().min(u128::from(u64::MAX)) as u64),
            response.body.len(),
        ),
        Err(_) => (
            if execution.script_error.is_some() {
                ExecutionHistoryResult::ScriptError
            } else {
                ExecutionHistoryResult::TransportError
            },
            None,
            None,
            0,
        ),
    };
    ExecutionHistorySummary {
        execution_id: execution.correlation_id.clone(),
        executed_at: utc_timestamp(SystemTime::now()),
        environment_id: environment_id.map(str::to_owned),
        duration_ms,
        result,
        status_code,
        size_bytes,
    }
}

pub fn record_execution_validation_error(
    workspace_root: impl AsRef<Path>,
    collection_id: &str,
    request_id: &str,
    environment_id: Option<&str>,
) -> Result<Option<ExecutionHistoryEntry>, String> {
    record_execution_history(
        workspace_root,
        collection_id,
        request_id,
        ExecutionHistorySummary {
            execution_id: uuid::Uuid::new_v4().to_string(),
            executed_at: utc_timestamp(SystemTime::now()),
            environment_id: environment_id.map(str::to_owned),
            duration_ms: None,
            result: ExecutionHistoryResult::ValidationError,
            status_code: None,
            size_bytes: 0,
        },
    )
}

pub fn record_saved_request_validation_error(
    workspace_root: impl AsRef<Path>,
    collection_id: &str,
    request_id: &str,
    request_history_enabled: bool,
    environment_id: Option<&str>,
) -> Result<Option<ExecutionHistoryEntry>, String> {
    if !request_history_enabled {
        return Ok(None);
    }
    record_execution_validation_error(workspace_root, collection_id, request_id, environment_id)
}

fn request_history_directory(root: &Path, collection_id: &str, request_id: &str) -> PathBuf {
    root.join("runtime/history")
        .join(collection_id)
        .join(request_id)
}

fn validate_component(value: &str) -> Result<(), String> {
    let path = Path::new(value);
    if value.is_empty()
        || path.components().count() != 1
        || !matches!(path.components().next(), Some(Component::Normal(_)))
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(format!("invalid history path component `{value}`"));
    }
    Ok(())
}

pub(crate) fn ensure_runtime_gitignore(workspace_root: &Path) -> Result<(), String> {
    let runtime = workspace_root.join("runtime");
    ensure_directory(&runtime)?;
    let path = runtime.join(".gitignore");
    if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(format!(
            "runtime ignore file must not be a symlink: {}",
            path.display()
        ));
    }
    let current = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let mut lines = current
        .lines()
        .filter(|line| !matches!(line.trim(), "*" | "!.gitignore"))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    lines.push("*".into());
    lines.push("!.gitignore".into());
    let contents = format!("{}\n", lines.join("\n"));
    if contents != current {
        fs::write(&path, contents).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(())
}

fn ensure_history_directory(
    workspace_root: &Path,
    collection_id: &str,
    request_id: &str,
) -> Result<(), String> {
    let runtime = workspace_root.join("runtime");
    let history = runtime.join("history");
    let collection = history.join(collection_id);
    let request = collection.join(request_id);
    for directory in [&runtime, &history, &collection, &request] {
        ensure_directory(directory)?;
    }
    Ok(())
}

fn ensure_directory(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(()),
        Ok(_) => Err(format!(
            "history storage path is not a regular directory: {}",
            path.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(path).map_err(|error| format!("{}: {error}", path.display()))
        }
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn write_entry(path: &Path, entry: &ExecutionHistoryEntry) -> Result<(), String> {
    if path.exists() {
        return Err(format!(
            "execution history entry already exists: {}",
            path.display()
        ));
    }
    let value = serde_json::json!({
        "kind": "history_execution",
        "schema_version": 1,
        "execution_id": entry.execution_id,
        "collection_id": entry.collection_id,
        "request_id": entry.request_id,
        "request_file": entry.request_file,
        "executed_at": entry.executed_at,
        "environment_id": entry.environment_id,
        "duration_ms": entry.duration_ms,
        "result": entry.result.as_str(),
        "status_code": entry.status_code,
        "size_bytes": entry.size_bytes,
        "error": if matches!(entry.result, ExecutionHistoryResult::Response) {
            serde_json::Value::Null
        } else {
            serde_json::json!({"kind": entry.result.as_str()})
        }
    });
    crate::workspace::atomic_create_json(path, &value)
}

fn read_entry(path: &Path) -> Result<ExecutionHistoryEntry, String> {
    let contents =
        fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let value: serde_json::Value =
        serde_json::from_str(&contents).map_err(|error| format!("{}: {error}", path.display()))?;
    let string = |name: &str| {
        value
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("{}: missing string field `{name}`", path.display()))
    };
    let optional_string = |name: &str| {
        value
            .get(name)
            .filter(|value| !value.is_null())
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let optional_u64 = |name: &str| {
        value
            .get(name)
            .filter(|value| !value.is_null())
            .and_then(serde_json::Value::as_u64)
    };
    let optional_u16 = |name: &str| optional_u64(name).and_then(|value| u16::try_from(value).ok());
    if value.get("kind").and_then(serde_json::Value::as_str) != Some("history_execution")
        || value
            .get("schema_version")
            .and_then(serde_json::Value::as_u64)
            != Some(1)
    {
        return Err(format!(
            "{}: unsupported history record format",
            path.display()
        ));
    }
    let entry = ExecutionHistoryEntry {
        execution_id: string("execution_id")?,
        collection_id: string("collection_id")?,
        request_id: string("request_id")?,
        request_file: string("request_file")?,
        executed_at: string("executed_at")?,
        environment_id: optional_string("environment_id"),
        duration_ms: optional_u64("duration_ms"),
        result: ExecutionHistoryResult::parse(&string("result")?)?,
        status_code: optional_u16("status_code"),
        size_bytes: optional_u64("size_bytes").unwrap_or_default(),
    };
    for component in [&entry.collection_id, &entry.request_id, &entry.execution_id] {
        validate_component(component).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    if entry.request_file != format!("requests/{}.json", entry.request_id)
        || path.file_stem().and_then(|stem| stem.to_str()) != Some(&entry.execution_id)
        || path
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            != Some(&entry.request_id)
        || path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            != Some(&entry.collection_id)
    {
        return Err(format!(
            "{}: history record path does not match its identity",
            path.display()
        ));
    }
    Ok(entry)
}

fn prune_workspace_history(
    workspace_root: &Path,
    retention: &ExecutionHistoryRetention,
) -> Result<(), String> {
    let root = workspace_root.join("runtime/history");
    match fs::symlink_metadata(&root) {
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Ok(_) => {
            return Err(format!(
                "history storage path is not a regular directory: {}",
                root.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", root.display())),
    }

    struct StoredEntry {
        path: PathBuf,
        collection_id: String,
        request_id: String,
        executed_at: String,
        size: u64,
    }
    let mut entries = Vec::new();
    for collection in directories(&root)? {
        for request in directories(&collection)? {
            for path in json_files(&request)? {
                let entry = read_entry(&path)?;
                let metadata =
                    fs::metadata(&path).map_err(|error| format!("{}: {error}", path.display()))?;
                entries.push(StoredEntry {
                    path,
                    collection_id: entry.collection_id,
                    request_id: entry.request_id,
                    executed_at: entry.executed_at,
                    size: metadata.len(),
                });
            }
        }
    }

    let cutoff = retention.max_age_days.map(|days| {
        let age = Duration::from_secs(days.saturating_mul(86_400));
        utc_timestamp(SystemTime::now().checked_sub(age).unwrap_or(UNIX_EPOCH))
    });
    let mut removed = vec![false; entries.len()];
    if let Some(cutoff) = cutoff {
        for (index, entry) in entries.iter().enumerate() {
            if entry.executed_at < cutoff {
                remove_history_entry(&entry.path)?;
                removed[index] = true;
            }
        }
    }

    let mut by_request = BTreeMap::<(String, String), Vec<usize>>::new();
    for (index, entry) in entries.iter().enumerate() {
        if !removed[index] {
            by_request
                .entry((entry.collection_id.clone(), entry.request_id.clone()))
                .or_default()
                .push(index);
        }
    }
    for indexes in by_request.values_mut() {
        indexes.sort_by(|left, right| {
            entries[*right]
                .executed_at
                .cmp(&entries[*left].executed_at)
                .then_with(|| entries[*right].path.cmp(&entries[*left].path))
        });
        for index in indexes.iter().skip(retention.max_entries_per_request) {
            remove_history_entry(&entries[*index].path)?;
            removed[*index] = true;
        }
    }

    if let Some(max_bytes) = retention.max_bytes {
        let mut total = entries
            .iter()
            .enumerate()
            .filter(|(index, _)| !removed[*index])
            .map(|(_, entry)| entry.size)
            .fold(0_u64, u64::saturating_add);
        let mut oldest = entries
            .iter()
            .enumerate()
            .filter(|(index, _)| !removed[*index])
            .map(|(index, entry)| (index, entry.executed_at.as_str(), entry.path.as_path()))
            .collect::<Vec<_>>();
        oldest.sort_by(|left, right| left.1.cmp(right.1).then_with(|| left.2.cmp(right.2)));
        for (index, _, _) in oldest {
            if total <= max_bytes {
                break;
            }
            remove_history_entry(&entries[index].path)?;
            removed[index] = true;
            total = total.saturating_sub(entries[index].size);
        }
    }

    prune_empty_history_directories(&root)
}

fn remove_history_entry(path: &Path) -> Result<(), String> {
    fs::remove_file(path).map_err(|error| format!("{}: {error}", path.display()))
}

fn prune_request_history(directory: &Path, limit: usize) -> Result<(), String> {
    let mut entries = json_files(directory)?
        .into_iter()
        .map(|path| {
            let executed_at = read_entry(&path)?.executed_at;
            Ok((path, executed_at))
        })
        .collect::<Result<Vec<_>, String>>()?;
    entries.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| right.0.cmp(&left.0)));
    for (path, _) in entries.iter().skip(limit) {
        remove_history_entry(path)?;
    }
    Ok(())
}

fn directories(path: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    entries
        .filter_map(|entry| match entry {
            Ok(entry) => match entry.file_type() {
                Ok(kind) if kind.is_dir() => Some(Ok(entry.path())),
                Ok(_) => None,
                Err(error) => Some(Err(format!("{}: {error}", entry.path().display()))),
            },
            Err(error) => Some(Err(format!("{}: {error}", path.display()))),
        })
        .collect()
}

fn json_files(path: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    entries
        .filter_map(|entry| match entry {
            Ok(entry) => match entry.file_type() {
                Ok(kind)
                    if kind.is_file()
                        && entry.path().extension().is_some_and(|ext| ext == "json") =>
                {
                    Some(Ok(entry.path()))
                }
                Ok(_) => None,
                Err(error) => Some(Err(format!("{}: {error}", entry.path().display()))),
            },
            Err(error) => Some(Err(format!("{}: {error}", path.display()))),
        })
        .collect()
}

fn prune_empty_history_directories(path: &Path) -> Result<(), String> {
    for collection in directories(path)? {
        for request in directories(&collection)? {
            if fs::read_dir(&request)
                .map_err(|error| format!("{}: {error}", request.display()))?
                .next()
                .is_none()
            {
                fs::remove_dir(&request)
                    .map_err(|error| format!("{}: {error}", request.display()))?;
            }
        }
        if fs::read_dir(&collection)
            .map_err(|error| format!("{}: {error}", collection.display()))?
            .next()
            .is_none()
        {
            fs::remove_dir(&collection)
                .map_err(|error| format!("{}: {error}", collection.display()))?;
        }
    }
    Ok(())
}

fn utc_timestamp(time: SystemTime) -> String {
    let milliseconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let seconds = (milliseconds / 1000) as i64;
    let millis = milliseconds % 1000;
    let days = seconds.div_euclid(86_400);
    let day_seconds = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = day_seconds / 3600;
    let minute = (day_seconds % 3600) / 60;
    let second = day_seconds % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

fn civil_from_days(days_since_epoch: i64) -> (i64, i64, i64) {
    let days = days_since_epoch + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 }.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_part = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_part + 2) / 5 + 1;
    let month = month_part + if month_part < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::{
        ExecutionHistoryResult, ExecutionHistoryRetention, ExecutionHistorySummary,
        clear_execution_history, execution_history_retention, list_execution_history,
        record_execution_history, record_saved_request_execution_history,
        record_saved_request_execution_history_with_events, record_saved_request_validation_error,
        set_execution_history_retention, utc_timestamp,
    };
    use std::time::UNIX_EPOCH;

    fn temporary_workspace() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("pocketfox-history-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn summary(id: &str, time: &str) -> ExecutionHistorySummary {
        let time = time.replace(
            "2026-11-24",
            &utc_timestamp(std::time::SystemTime::now())[..10],
        );
        ExecutionHistorySummary {
            execution_id: id.into(),
            executed_at: time,
            environment_id: Some("test".into()),
            duration_ms: Some(42),
            result: ExecutionHistoryResult::Response,
            status_code: Some(200),
            size_bytes: 12,
        }
    }

    #[test]
    fn correlated_history_storage_events_report_outcome_without_paths_or_errors() {
        let root = temporary_workspace();
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        record_saved_request_execution_history_with_events(
            &root,
            "api",
            "health",
            true,
            summary("run-success", "2026-11-24T00:00:00.000Z"),
            Some(&sender),
        )
        .unwrap();
        let success = receiver.try_recv().unwrap();
        assert_eq!(success.component, crate::NetworkEventComponent::Storage);
        assert_eq!(success.correlation_id, "run-success");
        assert_eq!(success.fields["outcome"], "recorded");

        assert!(
            record_saved_request_execution_history_with_events(
                &root,
                "api",
                "health",
                false,
                summary("run-skipped", "2026-11-24T00:00:00.500Z"),
                Some(&sender),
            )
            .unwrap()
            .is_none()
        );
        let skipped = receiver.try_recv().unwrap();
        assert_eq!(skipped.correlation_id, "run-skipped");
        assert_eq!(skipped.fields["outcome"], "disabled");

        let failed_root = temporary_workspace();
        std::fs::write(failed_root.join("runtime"), "not a directory").unwrap();
        assert!(
            record_saved_request_execution_history_with_events(
                &failed_root,
                "api",
                "health",
                true,
                summary("run-failure", "2026-11-24T00:00:01.000Z"),
                Some(&sender),
            )
            .is_err()
        );
        let failure = receiver.try_recv().unwrap();
        assert_eq!(failure.level, crate::NetworkEventLevel::Warning);
        assert_eq!(failure.correlation_id, "run-failure");
        assert_eq!(failure.fields["outcome"], "failed");
        let json = failure.to_json().to_string();
        assert!(!json.contains(&failed_root.display().to_string()));
        assert!(!json.contains("not a directory"));
    }

    #[test]
    fn records_lists_and_clears_metadata_without_bodies() {
        let root = temporary_workspace();
        std::fs::create_dir_all(root.join("runtime")).unwrap();
        std::fs::write(root.join("runtime/.gitignore"), "!.gitignore\nkeep.txt\n").unwrap();
        record_execution_history(
            &root,
            "api",
            "health",
            summary("run-a", "2026-11-24T00:00:00.000Z"),
        )
        .unwrap();
        record_execution_history(
            &root,
            "api",
            "create",
            summary("run-b", "2026-11-24T00:00:01.000Z"),
        )
        .unwrap();

        let all = list_execution_history(&root, None, None).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].request_id, "create");
        let history_file = root.join("runtime/history/api/health/run-a.json");
        let contents = std::fs::read_to_string(history_file).unwrap();
        assert!(!contents.contains("body"));
        let ignore = std::fs::read_to_string(root.join("runtime/.gitignore")).unwrap();
        assert!(ignore.contains("keep.txt"));
        assert!(ignore.ends_with("*\n!.gitignore\n"));

        assert_eq!(
            clear_execution_history(&root, Some("api"), None).unwrap(),
            2
        );
        assert!(
            list_execution_history(&root, None, None)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn history_clear_removes_a_corrupt_record_without_parsing_it() {
        let root = temporary_workspace();
        let directory = root.join("runtime/history/api/health");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("damaged.json"), "not json").unwrap();

        assert_eq!(
            clear_execution_history(&root, Some("api"), None).unwrap(),
            1
        );
        assert!(
            list_execution_history(&root, None, None)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn validation_failure_records_only_safe_execution_metadata() {
        let root = temporary_workspace();
        let entry =
            super::record_execution_validation_error(&root, "api", "health", Some("staging"))
                .unwrap()
                .unwrap();

        assert_eq!(entry.result, ExecutionHistoryResult::ValidationError);
        assert_eq!(entry.environment_id.as_deref(), Some("staging"));
        assert!(entry.status_code.is_none());
        let contents = std::fs::read_to_string(
            root.join("runtime/history/api/health")
                .join(format!("{}.json", entry.execution_id)),
        )
        .unwrap();
        assert!(!contents.contains("error message"));
        assert!(!contents.contains("body"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn disabled_workspace_history_does_not_write_new_entries() {
        let root = temporary_workspace();
        let retention = ExecutionHistoryRetention {
            enabled: false,
            ..ExecutionHistoryRetention::default()
        };
        set_execution_history_retention(&root, &retention).unwrap();

        let result = record_execution_history(
            &root,
            "api",
            "health",
            summary("run-disabled", "2026-11-24T00:00:00.000Z"),
        )
        .unwrap();

        assert!(result.is_none());
        assert!(
            list_execution_history(&root, None, None)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn request_history_opt_out_skips_execution_and_validation_entries() {
        let root = temporary_workspace();
        let execution = record_saved_request_execution_history(
            &root,
            "api",
            "health",
            false,
            summary("request-opt-out", "2026-11-24T00:00:00.000Z"),
        )
        .unwrap();
        let validation =
            record_saved_request_validation_error(&root, "api", "health", false, None).unwrap();

        assert!(execution.is_none());
        assert!(validation.is_none());
        assert!(
            list_execution_history(&root, None, None)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_history_policy_defaults_to_enabled() {
        let policy: ExecutionHistoryRetention = serde_json::from_str(
            r#"{"max_entries_per_request":25,"max_age_days":null,"max_bytes":null}"#,
        )
        .unwrap();

        assert!(policy.enabled);
        assert_eq!(policy.max_entries_per_request, 25);
    }

    #[test]
    fn default_history_policy_is_bounded() {
        let policy = ExecutionHistoryRetention::default();
        assert!(policy.enabled);
        assert_eq!(policy.max_entries_per_request, 100);
        assert_eq!(policy.max_age_days, Some(30));
        assert_eq!(policy.max_bytes, Some(32 * 1024 * 1024));
    }

    #[test]
    fn invalid_ids_cannot_escape_runtime_storage() {
        let root = temporary_workspace();
        assert!(
            record_execution_history(
                &root,
                "../elsewhere",
                "request",
                summary("run-a", "2026-11-24T00:00:00.000Z")
            )
            .is_err()
        );
        assert!(list_execution_history(&root, None, Some("../request")).is_err());
        assert!(!root.join("runtime").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn history_storage_does_not_follow_a_symlink() {
        let root = temporary_workspace();
        let outside = std::env::temp_dir().join(format!(
            "pocketfox-history-outside-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(root.join("runtime")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("runtime/history")).unwrap();

        assert!(
            record_execution_history(
                &root,
                "api",
                "health",
                summary("run-a", "2026-11-24T00:00:00.000Z")
            )
            .is_err()
        );
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn retention_keeps_the_latest_one_hundred_entries_per_request() {
        let root = temporary_workspace();
        set_execution_history_retention(
            &root,
            &ExecutionHistoryRetention {
                max_age_days: None,
                max_bytes: None,
                ..ExecutionHistoryRetention::default()
            },
        )
        .unwrap();
        for index in 0..101 {
            let execution_id = format!("run-{index:03}");
            let timestamp = utc_timestamp(UNIX_EPOCH + std::time::Duration::from_secs(index));
            record_execution_history(&root, "api", "health", summary(&execution_id, &timestamp))
                .unwrap();
        }

        let entries = list_execution_history(&root, Some("api"), Some("health")).unwrap();
        assert_eq!(entries.len(), 100);
        assert_eq!(entries[0].execution_id, "run-100");
        assert!(!entries.iter().any(|entry| entry.execution_id == "run-000"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn configurable_retention_prunes_by_count_age_and_workspace_bytes() {
        let root = temporary_workspace();
        let count_policy = ExecutionHistoryRetention {
            enabled: true,
            max_entries_per_request: 2,
            max_age_days: None,
            max_bytes: None,
        };
        set_execution_history_retention(&root, &count_policy).unwrap();
        assert_eq!(execution_history_retention(&root).unwrap(), count_policy);
        for index in 0..3 {
            let execution_id = format!("run-{index}");
            let timestamp = utc_timestamp(UNIX_EPOCH + std::time::Duration::from_secs(index));
            record_execution_history(&root, "api", "health", summary(&execution_id, &timestamp))
                .unwrap();
        }
        let entries = list_execution_history(&root, None, None).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(!entries.iter().any(|entry| entry.execution_id == "run-0"));

        let age_policy = ExecutionHistoryRetention {
            enabled: true,
            max_entries_per_request: 2,
            max_age_days: Some(1),
            max_bytes: None,
        };
        set_execution_history_retention(&root, &age_policy).unwrap();
        assert!(
            list_execution_history(&root, None, None)
                .unwrap()
                .is_empty()
        );

        let size_policy = ExecutionHistoryRetention {
            enabled: true,
            max_entries_per_request: 2,
            max_age_days: None,
            max_bytes: Some(1),
        };
        set_execution_history_retention(&root, &size_policy).unwrap();
        record_execution_history(
            &root,
            "api",
            "health",
            summary("run-sized", &utc_timestamp(std::time::SystemTime::now())),
        )
        .unwrap();
        assert!(
            list_execution_history(&root, None, None)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_history_retention_is_rejected_without_writing_policy() {
        let root = temporary_workspace();
        let invalid = ExecutionHistoryRetention {
            enabled: true,
            max_entries_per_request: 0,
            max_age_days: None,
            max_bytes: None,
        };
        assert!(set_execution_history_retention(&root, &invalid).is_err());
        assert!(!root.join("runtime/history-retention.json").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn history_retention_does_not_follow_runtime_symlink() {
        let root = temporary_workspace();
        let outside = std::env::temp_dir().join(format!(
            "pocketfox-history-policy-outside-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("runtime")).unwrap();

        assert!(execution_history_retention(&root).is_err());
        assert!(
            set_execution_history_retention(&root, &ExecutionHistoryRetention::default()).is_err()
        );
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn timestamp_formats_epoch_and_leap_day_as_utc() {
        assert_eq!(utc_timestamp(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            utc_timestamp(UNIX_EPOCH + std::time::Duration::from_secs(1_709_164_800)),
            "2024-02-29T00:00:00.000Z"
        );
    }
}
