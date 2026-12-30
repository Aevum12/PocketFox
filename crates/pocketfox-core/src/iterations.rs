use crate::{
    Application, CollectionRunFailurePolicy, CollectionRunPlan, CollectionRunPreflightIssue,
    CollectionRunResult, CollectionRunStatus, ScriptLimits, preflight_collection_run_plan,
    run_collection_plan_with_script_limits,
};
use ring::rand::SecureRandom;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    collections::BTreeSet,
    fs::File,
    future::Future,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    sync::Arc,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IterationDataFormat {
    Csv,
    Json,
    JsonLines,
}

impl IterationDataFormat {
    pub fn from_extension(path: impl AsRef<Path>) -> Result<Self, String> {
        let extension = path
            .as_ref()
            .extension()
            .and_then(|extension| extension.to_str())
            .ok_or_else(|| {
                "could not detect iteration data format from file extension".to_owned()
            })?;
        match extension.to_ascii_lowercase().as_str() {
            "csv" => Ok(Self::Csv),
            "json" => Ok(Self::Json),
            "jsonl" | "ndjson" => Ok(Self::JsonLines),
            other => Err(format!("unsupported iteration data extension `{other}`")),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IterationDataRow {
    /// One-based row number in the source, excluding the CSV header.
    pub index: usize,
    pub values: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
enum IterationDataStorage {
    Memory(Arc<Vec<IterationDataRow>>),
    Encrypted(Arc<EncryptedSnapshot>),
}

#[derive(Debug)]
struct EncryptedSnapshot {
    file: tempfile::NamedTempFile,
    key: zeroize::Zeroizing<[u8; 32]>,
}

#[derive(Clone, Debug)]
pub struct IterationDataSource {
    storage: IterationDataStorage,
    row_count: usize,
    hash: String,
}

impl IterationDataSource {
    pub fn from_rows(rows: Vec<IterationDataRow>) -> Result<Self, String> {
        validate_iteration_rows(&rows)?;
        let hash = iteration_data_hash(&rows);
        let row_count = rows.len();
        Ok(Self {
            storage: IterationDataStorage::Memory(Arc::new(rows)),
            row_count,
            hash,
        })
    }

    pub fn from_json_lines<R: BufRead>(reader: R) -> Result<Self, String> {
        let mut temporary = tempfile::NamedTempFile::new()
            .map_err(|error| format!("could not create iteration data snapshot: {error}"))?;
        let mut key = zeroize::Zeroizing::new([0u8; 32]);
        ring::rand::SystemRandom::new()
            .fill(&mut *key)
            .map_err(|_| "could not generate an ephemeral iteration data key".to_owned())?;
        let encryption_key = ring::aead::LessSafeKey::new(
            ring::aead::UnboundKey::new(&ring::aead::AES_256_GCM, &*key)
                .map_err(|_| "could not initialize iteration data encryption".to_owned())?,
        );
        let mut hasher = IterationDataHasher::default();
        let mut row_count = 0;
        for row in JsonLinesReader::new(reader) {
            let row = row?;
            let mut ciphertext = serde_json::to_vec(&row.values)
                .map_err(|error| format!("could not encode iteration data snapshot: {error}"))?;
            encryption_key
                .seal_in_place_append_tag(
                    ring::aead::Nonce::assume_unique_for_key(iteration_data_nonce(row.index)),
                    ring::aead::Aad::from((row.index as u64).to_le_bytes()),
                    &mut ciphertext,
                )
                .map_err(|_| "could not encrypt iteration data snapshot".to_owned())?;
            temporary
                .write_all(&(ciphertext.len() as u64).to_le_bytes())
                .and_then(|()| temporary.write_all(&ciphertext))
                .map_err(|error| format!("could not write iteration data snapshot: {error}"))?;
            hasher.update(&row);
            row_count += 1;
        }
        temporary
            .flush()
            .map_err(|error| format!("could not flush iteration data snapshot: {error}"))?;
        Ok(Self {
            storage: IterationDataStorage::Encrypted(Arc::new(EncryptedSnapshot {
                file: temporary,
                key,
            })),
            row_count,
            hash: hasher.finish(),
        })
    }

    pub fn row_count(&self) -> usize {
        self.row_count
    }

    pub fn fingerprint(&self) -> &str {
        &self.hash
    }

    pub fn rows(&self) -> Result<IterationDataRows, String> {
        let inner = match &self.storage {
            IterationDataStorage::Memory(rows) => IterationDataRowsInner::Memory {
                rows: rows.clone(),
                index: 0,
            },
            IterationDataStorage::Encrypted(snapshot) => {
                let file = File::open(snapshot.file.path())
                    .map_err(|error| format!("could not read iteration data snapshot: {error}"))?;
                IterationDataRowsInner::Encrypted(Box::new(EncryptedSnapshotReader {
                    file: BufReader::new(file),
                    snapshot: snapshot.clone(),
                    row_index: 0,
                }))
            }
        };
        Ok(IterationDataRows { inner })
    }
}

#[derive(Debug)]
pub struct IterationDataRows {
    inner: IterationDataRowsInner,
}

#[derive(Debug)]
enum IterationDataRowsInner {
    Memory {
        rows: Arc<Vec<IterationDataRow>>,
        index: usize,
    },
    Encrypted(Box<EncryptedSnapshotReader>),
}

#[derive(Debug)]
struct EncryptedSnapshotReader {
    file: BufReader<File>,
    snapshot: Arc<EncryptedSnapshot>,
    row_index: usize,
}

impl Iterator for EncryptedSnapshotReader {
    type Item = Result<IterationDataRow, String>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut length = [0u8; 8];
        match self.file.read(&mut length[..1]) {
            Ok(0) => return None,
            Ok(1) => {}
            Ok(_) => unreachable!(),
            Err(error) => return Some(Err(format!("could not read iteration snapshot: {error}"))),
        }
        if let Err(error) = self.file.read_exact(&mut length[1..]) {
            return Some(Err(format!("could not read iteration snapshot: {error}")));
        }
        let length = match usize::try_from(u64::from_le_bytes(length)) {
            Ok(length) if length >= ring::aead::AES_256_GCM.tag_len() => length,
            _ => return Some(Err("iteration snapshot record has an invalid size".into())),
        };
        if length == 0 {
            return Some(Err("iteration snapshot record has an invalid size".into()));
        }
        let mut ciphertext = vec![0; length];
        if let Err(error) = self.file.read_exact(&mut ciphertext) {
            return Some(Err(format!("could not read iteration snapshot: {error}")));
        }
        self.row_index += 1;
        let key = match ring::aead::UnboundKey::new(&ring::aead::AES_256_GCM, &*self.snapshot.key) {
            Ok(key) => ring::aead::LessSafeKey::new(key),
            Err(_) => return Some(Err("could not initialize iteration data decryption".into())),
        };
        let plaintext = match key.open_in_place(
            ring::aead::Nonce::assume_unique_for_key(iteration_data_nonce(self.row_index)),
            ring::aead::Aad::from((self.row_index as u64).to_le_bytes()),
            &mut ciphertext,
        ) {
            Ok(plaintext) => plaintext,
            Err(_) => {
                return Some(Err(format!(
                    "iteration snapshot row {} failed authentication",
                    self.row_index
                )));
            }
        };
        let values = match serde_json::from_slice(plaintext) {
            Ok(values) => values,
            Err(error) => {
                return Some(Err(format!(
                    "iteration snapshot row {} is invalid: {error}",
                    self.row_index
                )));
            }
        };
        Some(Ok(IterationDataRow {
            index: self.row_index,
            values,
        }))
    }
}

impl Iterator for IterationDataRows {
    type Item = Result<IterationDataRow, String>;

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            IterationDataRowsInner::Memory { rows, index } => {
                let row = rows.get(*index)?.clone();
                *index += 1;
                Some(Ok(row))
            }
            IterationDataRowsInner::Encrypted(rows) => rows.next(),
        }
    }
}

impl PartialEq for IterationDataSource {
    fn eq(&self, other: &Self) -> bool {
        self.row_count == other.row_count && self.hash == other.hash
    }
}

impl Eq for IterationDataSource {}

fn iteration_data_nonce(row_index: usize) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[4..].copy_from_slice(&(row_index as u64).to_le_bytes());
    nonce
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionDataRunPlan {
    base_plan: CollectionRunPlan,
    source: IterationDataSource,
    selected_indexes: Option<BTreeSet<usize>>,
    source_row_count: usize,
    source_hash: String,
}

impl CollectionDataRunPlan {
    pub fn run_id(&self) -> &str {
        self.base_plan.run_id()
    }

    pub fn rows(&self) -> Result<Vec<IterationDataRow>, String> {
        self.rows_iter()?.collect()
    }

    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }

    pub fn selected_rows(&self) -> Result<Vec<IterationDataRow>, String> {
        self.rows()
    }

    pub fn selected_row_count(&self) -> usize {
        self.selected_indexes
            .as_ref()
            .map_or(self.source_row_count, BTreeSet::len)
    }

    pub fn total_rows(&self) -> usize {
        self.source_row_count
    }

    pub fn rows_iter(&self) -> Result<IterationDataPlanRows, String> {
        Ok(IterationDataPlanRows {
            rows: self.source.rows()?,
            selected_indexes: self.selected_indexes.clone(),
        })
    }
}

pub struct IterationDataPlanRows {
    rows: IterationDataRows,
    selected_indexes: Option<BTreeSet<usize>>,
}

impl Iterator for IterationDataPlanRows {
    type Item = Result<IterationDataRow, String>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let row = self.rows.next()?;
            match row {
                Ok(row)
                    if self
                        .selected_indexes
                        .as_ref()
                        .is_none_or(|indexes| indexes.contains(&row.index)) =>
                {
                    return Some(Ok(row));
                }
                Ok(_) => continue,
                Err(error) => return Some(Err(error)),
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionDataRunPreflightIssue {
    pub iteration_index: usize,
    pub issue: CollectionRunPreflightIssue,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionDataRunIterationResult {
    pub index: usize,
    pub result: CollectionRunResult,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionDataRunResult {
    pub run_id: String,
    pub status: CollectionRunStatus,
    pub source_hash: String,
    pub total_rows: usize,
    pub selected_rows: usize,
    pub iterations: Vec<CollectionDataRunIterationResult>,
    pub preflight_issues: Vec<CollectionDataRunPreflightIssue>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CollectionEnvironmentMatrixCellPlanKind {
    Single(CollectionRunPlan),
    Data(CollectionDataRunPlan),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionEnvironmentMatrixCellPlan {
    pub environment_id: Option<String>,
    pub environment_name: String,
    pub plan: CollectionEnvironmentMatrixCellPlanKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionEnvironmentMatrixPlan {
    run_id: String,
    failure_policy: CollectionRunFailurePolicy,
    cells: Vec<CollectionEnvironmentMatrixCellPlan>,
}

impl CollectionEnvironmentMatrixPlan {
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn cells(&self) -> &[CollectionEnvironmentMatrixCellPlan] {
        &self.cells
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionEnvironmentMatrixPreflightIssue {
    pub environment_id: Option<String>,
    pub environment_name: String,
    pub iteration_index: Option<usize>,
    pub issue: CollectionRunPreflightIssue,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CollectionEnvironmentMatrixCellOutput {
    Single(CollectionRunResult),
    Data(CollectionDataRunResult),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionEnvironmentMatrixCellResult {
    pub environment_id: Option<String>,
    pub environment_name: String,
    pub result: CollectionEnvironmentMatrixCellOutput,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionEnvironmentMatrixResult {
    pub run_id: String,
    pub status: CollectionRunStatus,
    pub cells: Vec<CollectionEnvironmentMatrixCellResult>,
    pub preflight_issues: Vec<CollectionEnvironmentMatrixPreflightIssue>,
}

pub fn create_collection_data_run_plan(
    base_plan: CollectionRunPlan,
    rows: Vec<IterationDataRow>,
) -> Result<CollectionDataRunPlan, String> {
    create_collection_data_run_plan_from_source(base_plan, IterationDataSource::from_rows(rows)?)
}

pub fn create_collection_data_run_plan_from_source(
    base_plan: CollectionRunPlan,
    source: IterationDataSource,
) -> Result<CollectionDataRunPlan, String> {
    if source.row_count() == 0 {
        return Err("a data-driven collection run must include at least one row".into());
    }
    Ok(CollectionDataRunPlan {
        base_plan,
        source_row_count: source.row_count(),
        source_hash: source.fingerprint().to_owned(),
        source,
        selected_indexes: None,
    })
}

pub fn select_collection_data_run_rows(
    plan: &CollectionDataRunPlan,
    selected_indexes: &[usize],
) -> Result<CollectionDataRunPlan, String> {
    if selected_indexes.is_empty() {
        return Err("select at least one iteration row".into());
    }
    let selected = selected_indexes
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    if selected.len() != selected_indexes.len() {
        return Err("iteration row indexes must not be duplicated".into());
    }
    let mut available = BTreeSet::new();
    for row in plan.source.rows()? {
        let row = row?;
        if selected.contains(&row.index) {
            available.insert(row.index);
        }
    }
    if available.len() != selected.len() {
        let unknown = selected
            .difference(&available)
            .next()
            .copied()
            .unwrap_or_default();
        return Err(format!(
            "iteration row {unknown} is not available in the data source"
        ));
    }
    Ok(CollectionDataRunPlan {
        base_plan: plan.base_plan.clone(),
        source: plan.source.clone(),
        selected_indexes: Some(selected),
        source_row_count: plan.source_row_count,
        source_hash: plan.source_hash.clone(),
    })
}

pub fn create_collection_environment_matrix_plan(
    cells: Vec<CollectionEnvironmentMatrixCellPlan>,
    failure_policy: CollectionRunFailurePolicy,
) -> Result<CollectionEnvironmentMatrixPlan, String> {
    if cells.is_empty() {
        return Err("an environment matrix must include at least one environment".into());
    }
    let first_plan = matrix_cell_base_plan(&cells[0].plan);
    let request_ids = first_plan
        .steps()
        .iter()
        .map(|step| step.request.id.as_str())
        .collect::<Vec<_>>();
    let mut environment_ids = std::collections::BTreeSet::new();
    let first_data_identity = match &cells[0].plan {
        CollectionEnvironmentMatrixCellPlanKind::Single(_) => None,
        CollectionEnvironmentMatrixCellPlanKind::Data(plan) => Some((
            plan.source_hash.as_str(),
            plan.source_row_count,
            plan.selected_indexes.clone(),
        )),
    };
    for cell in &cells {
        let Some(environment_id) = cell.environment_id.as_deref() else {
            return Err("every environment matrix cell must identify an environment".into());
        };
        if environment_id.trim().is_empty() {
            return Err("environment matrix IDs must not be empty".into());
        }
        if !environment_ids.insert(environment_id) {
            return Err(format!(
                "environment `{environment_id}` is repeated in the matrix"
            ));
        }
        if cell.environment_name.trim().is_empty() {
            return Err("environment matrix names must not be empty".into());
        }
        let cell_base_plan = matrix_cell_base_plan(&cell.plan);
        if cell_base_plan.environment_id() != Some(environment_id) {
            return Err(format!(
                "environment `{environment_id}` does not match its run plan"
            ));
        }
        let cell_request_ids = cell_base_plan
            .steps()
            .iter()
            .map(|step| step.request.id.as_str())
            .collect::<Vec<_>>();
        if cell_base_plan.collection_id() != first_plan.collection_id()
            || cell_request_ids != request_ids
        {
            return Err("all matrix environments must run the same collection requests".into());
        }
        match (&first_data_identity, &cell.plan) {
            (None, CollectionEnvironmentMatrixCellPlanKind::Single(_)) => {}
            (Some((hash, count, indexes)), CollectionEnvironmentMatrixCellPlanKind::Data(plan)) => {
                if (plan.source_hash.as_str(), plan.source_row_count) != (*hash, *count) {
                    return Err("all matrix environments must use the same data source".into());
                }
                if plan.selected_indexes != *indexes {
                    return Err(
                        "all matrix environments must use the same selected data rows".into(),
                    );
                }
            }
            _ => return Err("all matrix environments must use the same run mode".into()),
        }
    }
    Ok(CollectionEnvironmentMatrixPlan {
        run_id: uuid::Uuid::new_v4().to_string(),
        failure_policy,
        cells,
    })
}

fn matrix_cell_base_plan(plan: &CollectionEnvironmentMatrixCellPlanKind) -> &CollectionRunPlan {
    match plan {
        CollectionEnvironmentMatrixCellPlanKind::Single(plan) => plan,
        CollectionEnvironmentMatrixCellPlanKind::Data(plan) => &plan.base_plan,
    }
}

pub fn preflight_collection_environment_matrix_plan(
    plan: &CollectionEnvironmentMatrixPlan,
    workspace_root: impl AsRef<Path>,
) -> Vec<CollectionEnvironmentMatrixPreflightIssue> {
    plan.cells
        .iter()
        .flat_map(|cell| {
            let issues = match &cell.plan {
                CollectionEnvironmentMatrixCellPlanKind::Single(run_plan) => {
                    preflight_collection_run_plan(run_plan, &workspace_root)
                        .issues
                        .into_iter()
                        .map(|issue| (None, issue))
                        .collect::<Vec<_>>()
                }
                CollectionEnvironmentMatrixCellPlanKind::Data(data_plan) => {
                    preflight_collection_data_run_plan(data_plan, &workspace_root)
                        .into_iter()
                        .map(|issue| (Some(issue.iteration_index), issue.issue))
                        .collect()
                }
            };
            issues
                .into_iter()
                .map(
                    |(iteration_index, issue)| CollectionEnvironmentMatrixPreflightIssue {
                        environment_id: cell.environment_id.clone(),
                        environment_name: cell.environment_name.clone(),
                        iteration_index,
                        issue,
                    },
                )
                .collect::<Vec<_>>()
        })
        .collect()
}

pub fn preflight_collection_data_run_warnings(
    plan: &CollectionDataRunPlan,
    workspace_root: impl AsRef<Path>,
) -> Vec<crate::RequestFileWarning> {
    let mut warnings = Vec::new();
    let Ok(rows) = plan.rows_iter() else {
        return warnings;
    };
    for row in rows {
        let Ok(row) = row else { return warnings };
        let iteration_plan = plan.base_plan.with_iteration_data(&row);
        for warning in
            preflight_collection_run_plan(&iteration_plan, &workspace_root).large_file_warnings
        {
            if !warnings.contains(&warning) {
                warnings.push(warning);
            }
        }
    }
    warnings
}

pub fn preflight_collection_environment_matrix_warnings(
    plan: &CollectionEnvironmentMatrixPlan,
    workspace_root: impl AsRef<Path>,
) -> Vec<crate::RequestFileWarning> {
    let mut warnings = Vec::new();
    for cell in &plan.cells {
        let cell_warnings = match &cell.plan {
            CollectionEnvironmentMatrixCellPlanKind::Single(run_plan) => {
                preflight_collection_run_plan(run_plan, &workspace_root).large_file_warnings
            }
            CollectionEnvironmentMatrixCellPlanKind::Data(data_plan) => {
                preflight_collection_data_run_warnings(data_plan, &workspace_root)
            }
        };
        for warning in cell_warnings {
            if !warnings.contains(&warning) {
                warnings.push(warning);
            }
        }
    }
    warnings
}

pub async fn run_collection_environment_matrix_plan<C>(
    application: &Application,
    workspace_root: impl AsRef<Path>,
    plan: &CollectionEnvironmentMatrixPlan,
    cancel: C,
) -> CollectionEnvironmentMatrixResult
where
    C: Future<Output = ()>,
{
    run_collection_environment_matrix_plan_with_script_limits(
        application,
        workspace_root,
        plan,
        ScriptLimits::default(),
        cancel,
    )
    .await
}

pub async fn run_collection_environment_matrix_plan_with_script_limits<C>(
    application: &Application,
    workspace_root: impl AsRef<Path>,
    plan: &CollectionEnvironmentMatrixPlan,
    script_limits: ScriptLimits,
    cancel: C,
) -> CollectionEnvironmentMatrixResult
where
    C: Future<Output = ()>,
{
    let workspace_root = workspace_root.as_ref();
    let preflight_issues = preflight_collection_environment_matrix_plan(plan, workspace_root);
    if preflight_issues.iter().any(|issue| !issue.issue.deferred) {
        return CollectionEnvironmentMatrixResult {
            run_id: plan.run_id.clone(),
            status: CollectionRunStatus::Failed,
            cells: Vec::new(),
            preflight_issues,
        };
    }
    tokio::pin!(cancel);
    let mut cells = Vec::new();
    let mut status = CollectionRunStatus::Completed;
    for cell in &plan.cells {
        let cell_application = application.isolated_cookie_session();
        let result = match &cell.plan {
            CollectionEnvironmentMatrixCellPlanKind::Single(run_plan) => {
                CollectionEnvironmentMatrixCellOutput::Single(
                    run_collection_plan_with_script_limits(
                        &cell_application,
                        workspace_root,
                        run_plan,
                        script_limits.clone(),
                        &mut cancel,
                    )
                    .await,
                )
            }
            CollectionEnvironmentMatrixCellPlanKind::Data(data_plan) => {
                CollectionEnvironmentMatrixCellOutput::Data(
                    run_collection_data_plan_with_script_limits(
                        &cell_application,
                        workspace_root,
                        data_plan,
                        script_limits.clone(),
                        &mut cancel,
                    )
                    .await,
                )
            }
        };
        let cell_status = match &result {
            CollectionEnvironmentMatrixCellOutput::Single(result) => result.status.clone(),
            CollectionEnvironmentMatrixCellOutput::Data(result) => result.status.clone(),
        };
        cells.push(CollectionEnvironmentMatrixCellResult {
            environment_id: cell.environment_id.clone(),
            environment_name: cell.environment_name.clone(),
            result,
        });
        match cell_status {
            CollectionRunStatus::Cancelled => {
                status = CollectionRunStatus::Cancelled;
                break;
            }
            CollectionRunStatus::Failed => {
                status = CollectionRunStatus::Failed;
                if plan.failure_policy == CollectionRunFailurePolicy::FailFast {
                    break;
                }
            }
            CollectionRunStatus::Completed => {}
        }
    }
    CollectionEnvironmentMatrixResult {
        run_id: plan.run_id.clone(),
        status,
        cells,
        preflight_issues,
    }
}

#[derive(Default)]
struct IterationDataHasher {
    hash: u64,
    initialized: bool,
}

impl IterationDataHasher {
    fn update_bytes(&mut self, bytes: &[u8]) {
        if !self.initialized {
            self.hash = 0xcbf29ce484222325;
            self.initialized = true;
        }
        for byte in bytes {
            self.hash = (self.hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
    }

    fn update(&mut self, row: &IterationDataRow) {
        self.update_bytes(&(row.index as u64).to_le_bytes());
        self.update_bytes(&(row.values.len() as u64).to_le_bytes());
        for (key, value) in &row.values {
            self.update_bytes(&(key.len() as u64).to_le_bytes());
            self.update_bytes(key.as_bytes());
            self.update_bytes(&(value.len() as u64).to_le_bytes());
            self.update_bytes(value.as_bytes());
        }
    }

    fn finish(self) -> String {
        format!("fnv1a64:{:016x}", self.hash)
    }
}

fn iteration_data_hash(rows: &[IterationDataRow]) -> String {
    let mut hasher = IterationDataHasher::default();
    for row in rows {
        hasher.update(row);
    }
    hasher.finish()
}

fn validate_iteration_rows(rows: &[IterationDataRow]) -> Result<(), String> {
    if rows.is_empty() {
        return Err("a data-driven collection run must include at least one row".into());
    }
    let mut indexes = BTreeSet::new();
    for row in rows {
        if row.index == 0 || !indexes.insert(row.index) {
            return Err("iteration row indexes must be unique positive numbers".into());
        }
    }
    Ok(())
}

pub async fn run_collection_data_plan<C>(
    application: &Application,
    workspace_root: impl AsRef<Path>,
    plan: &CollectionDataRunPlan,
    cancel: C,
) -> CollectionDataRunResult
where
    C: Future<Output = ()>,
{
    run_collection_data_plan_with_script_limits(
        application,
        workspace_root,
        plan,
        ScriptLimits::default(),
        cancel,
    )
    .await
}

pub async fn run_collection_data_plan_with_script_limits<C>(
    application: &Application,
    workspace_root: impl AsRef<Path>,
    plan: &CollectionDataRunPlan,
    script_limits: ScriptLimits,
    cancel: C,
) -> CollectionDataRunResult
where
    C: Future<Output = ()>,
{
    let workspace_root = workspace_root.as_ref();
    let mut preflight_issues = preflight_collection_data_run_plan(plan, workspace_root);
    if preflight_issues.iter().any(|issue| !issue.issue.deferred) {
        return CollectionDataRunResult {
            run_id: plan.run_id().to_owned(),
            status: CollectionRunStatus::Failed,
            source_hash: plan.source_hash.clone(),
            total_rows: plan.source_row_count,
            selected_rows: plan.selected_row_count(),
            iterations: Vec::new(),
            preflight_issues,
        };
    }

    tokio::pin!(cancel);
    let mut status = CollectionRunStatus::Completed;
    let mut iterations = Vec::with_capacity(plan.selected_row_count());
    let Ok(rows) = plan.rows_iter() else {
        return CollectionDataRunResult {
            run_id: plan.run_id().to_owned(),
            status: CollectionRunStatus::Failed,
            source_hash: plan.source_hash.clone(),
            total_rows: plan.source_row_count,
            selected_rows: plan.selected_row_count(),
            iterations,
            preflight_issues,
        };
    };
    for row in rows {
        let row = match row {
            Ok(row) => row,
            Err(error) => {
                status = CollectionRunStatus::Failed;
                preflight_issues.push(CollectionDataRunPreflightIssue {
                    iteration_index: plan.source_row_count,
                    issue: source_read_preflight_issue(plan, &error, workspace_root),
                });
                break;
            }
        };
        let iteration_plan = plan.base_plan.with_iteration_data(&row);
        let result = run_collection_plan_with_script_limits(
            application,
            workspace_root,
            &iteration_plan,
            script_limits.clone(),
            &mut cancel,
        )
        .await;
        let iteration_status = result.status.clone();
        iterations.push(CollectionDataRunIterationResult {
            index: row.index,
            result,
        });
        match iteration_status {
            CollectionRunStatus::Cancelled => {
                status = CollectionRunStatus::Cancelled;
                break;
            }
            CollectionRunStatus::Failed => {
                status = CollectionRunStatus::Failed;
                if plan.base_plan.failure_policy() == CollectionRunFailurePolicy::FailFast {
                    break;
                }
            }
            CollectionRunStatus::Completed => {}
        }
    }
    CollectionDataRunResult {
        run_id: plan.run_id().to_owned(),
        status,
        source_hash: plan.source_hash.clone(),
        total_rows: plan.source_row_count,
        selected_rows: plan.selected_row_count(),
        iterations,
        preflight_issues,
    }
}

pub fn preflight_collection_data_run_plan(
    plan: &CollectionDataRunPlan,
    workspace_root: impl AsRef<Path>,
) -> Vec<CollectionDataRunPreflightIssue> {
    let workspace_root = workspace_root.as_ref();
    let Ok(rows) = plan.rows_iter() else {
        return vec![CollectionDataRunPreflightIssue {
            iteration_index: 1,
            issue: source_read_preflight_issue(
                plan,
                "could not read iteration data snapshot",
                workspace_root,
            ),
        }];
    };
    let mut collected = Vec::new();
    for row in rows {
        let row = match row {
            Ok(row) => row,
            Err(error) => {
                collected.push(CollectionDataRunPreflightIssue {
                    iteration_index: plan.source_row_count,
                    issue: source_read_preflight_issue(plan, &error, workspace_root),
                });
                break;
            }
        };
        let iteration_plan = plan.base_plan.with_iteration_data(&row);
        collected.extend(
            preflight_collection_run_plan(&iteration_plan, workspace_root)
                .issues
                .into_iter()
                .map(|issue| CollectionDataRunPreflightIssue {
                    iteration_index: row.index,
                    issue,
                }),
        );
    }
    collected
}

fn source_read_preflight_issue(
    plan: &CollectionDataRunPlan,
    message: &str,
    workspace_root: &Path,
) -> CollectionRunPreflightIssue {
    let step = plan.base_plan.steps().first();
    CollectionRunPreflightIssue {
        request_id: step.map_or_else(String::new, |step| step.request.id.clone()),
        request_name: step
            .map_or_else(|| "Iteration data".into(), |step| step.request.name.clone()),
        message: format!("Could not read iteration data: {message}"),
        deferred: false,
        partial_request: step.map(|step| {
            crate::PartialRequestPlan::from_draft(
                &step.request.to_http_request_draft(),
                &step.request.additional_sensitive_headers,
                false,
            )
            .with_file_checksums(workspace_root, plan.base_plan.collection_path())
        }),
    }
}

/// Parses a CSV data file or a JSON array of row objects.
pub fn parse_iteration_data(
    format: IterationDataFormat,
    input: &str,
) -> Result<Vec<IterationDataRow>, String> {
    match format {
        IterationDataFormat::Csv => parse_csv(input),
        IterationDataFormat::Json => parse_json(input),
        IterationDataFormat::JsonLines => {
            JsonLinesReader::new(std::io::Cursor::new(input.as_bytes())).collect()
        }
    }
}

pub fn load_iteration_data_file(path: impl AsRef<Path>) -> Result<Vec<IterationDataRow>, String> {
    let path = path.as_ref();
    let format = IterationDataFormat::from_extension(path)?;
    load_iteration_data_file_with_format(path, format)
}

pub fn load_iteration_data_file_with_format(
    path: impl AsRef<Path>,
    format: IterationDataFormat,
) -> Result<Vec<IterationDataRow>, String> {
    let path = path.as_ref();
    let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if format == IterationDataFormat::JsonLines {
        return IterationDataSource::from_json_lines(BufReader::new(file))?
            .rows()?
            .collect();
    }
    let mut contents = String::new();
    BufReader::new(file)
        .read_to_string(&mut contents)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    parse_iteration_data(format, &contents)
}

pub fn load_iteration_data_source(path: impl AsRef<Path>) -> Result<IterationDataSource, String> {
    let path = path.as_ref();
    let format = IterationDataFormat::from_extension(path)?;
    load_iteration_data_source_with_format(path, format)
}

pub fn load_iteration_data_source_with_format(
    path: impl AsRef<Path>,
    format: IterationDataFormat,
) -> Result<IterationDataSource, String> {
    let path = path.as_ref();
    let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    match format {
        IterationDataFormat::JsonLines => {
            IterationDataSource::from_json_lines(BufReader::new(file))
        }
        format => {
            let mut contents = String::new();
            BufReader::new(file)
                .read_to_string(&mut contents)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            IterationDataSource::from_rows(parse_iteration_data(format, &contents)?)
        }
    }
}

/// Reads JSONL one row at a time so callers can process large local files without buffering them.
#[derive(Debug)]
pub struct JsonLinesReader<R> {
    reader: R,
    line_number: usize,
    row_index: usize,
    finished: bool,
}

impl<R: BufRead> JsonLinesReader<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            line_number: 0,
            row_index: 0,
            finished: false,
        }
    }
}

impl<R: BufRead> Iterator for JsonLinesReader<R> {
    type Item = Result<IterationDataRow, String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        let mut line = String::new();
        loop {
            match self.reader.read_line(&mut line) {
                Ok(0) => {
                    self.finished = true;
                    if self.row_index == 0 {
                        return Some(Err(
                            "JSONL iteration data must contain at least one row".into()
                        ));
                    }
                    return None;
                }
                Ok(_) => self.line_number += 1,
                Err(error) => {
                    self.finished = true;
                    return Some(Err(format!("line {}: {error}", self.line_number + 1)));
                }
            }
            if !line.trim().is_empty() {
                break;
            }
            line.clear();
        }
        match parse_json_row(&line) {
            Ok(values) => {
                self.row_index += 1;
                Some(Ok(IterationDataRow {
                    index: self.row_index,
                    values,
                }))
            }
            Err(error) => {
                self.finished = true;
                Some(Err(format!("line {}: {error}", self.line_number)))
            }
        }
    }
}

fn parse_json(input: &str) -> Result<Vec<IterationDataRow>, String> {
    let value: Value = serde_json::from_str(input).map_err(|error| error.to_string())?;
    let rows = value
        .as_array()
        .ok_or("JSON iteration data must be an array of objects")?;
    if rows.is_empty() {
        return Err("iteration data must contain at least one row".into());
    }
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            parse_json_row_value(row).map(|values| IterationDataRow {
                index: index + 1,
                values,
            })
        })
        .collect()
}

fn parse_json_row(input: &str) -> Result<BTreeMap<String, String>, String> {
    let value: Value = serde_json::from_str(input).map_err(|error| error.to_string())?;
    parse_json_row_value(&value)
}

fn parse_json_row_value(value: &Value) -> Result<BTreeMap<String, String>, String> {
    let object = value
        .as_object()
        .ok_or("each JSON iteration row must be an object")?;
    object
        .iter()
        .map(|(name, value)| {
            if name.trim().is_empty() {
                return Err("iteration data field names cannot be empty".into());
            }
            let value = match value {
                Value::String(value) => value.clone(),
                value => serde_json::to_string(value).map_err(|error| error.to_string())?,
            };
            Ok((name.clone(), value))
        })
        .collect()
}

fn parse_csv(input: &str) -> Result<Vec<IterationDataRow>, String> {
    let records = parse_csv_records(input)?;
    let Some((header, rows)) = records.split_first() else {
        return Err("CSV iteration data is empty".into());
    };
    if header.is_empty() || header.iter().all(|name| name.trim().is_empty()) {
        return Err("CSV iteration data must start with a header row".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    for name in header {
        if name.trim().is_empty() {
            return Err("CSV field names cannot be empty".into());
        }
        if !seen.insert(name.as_str()) {
            return Err(format!("CSV field `{name}` appears more than once"));
        }
    }
    if rows.is_empty() {
        return Err("iteration data must contain at least one row".into());
    }
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            if row.len() != header.len() {
                return Err(format!(
                    "CSV row {} has {} columns; expected {}",
                    index + 2,
                    row.len(),
                    header.len()
                ));
            }
            Ok(IterationDataRow {
                index: index + 1,
                values: header.iter().cloned().zip(row.iter().cloned()).collect(),
            })
        })
        .collect()
}

fn parse_csv_records(input: &str) -> Result<Vec<Vec<String>>, String> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut chars = input.chars().peekable();
    let mut quoted = false;
    let mut after_quote = false;
    let mut ended_record = false;

    while let Some(character) = chars.next() {
        if quoted {
            match character {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => {
                    quoted = false;
                    after_quote = true;
                }
                character => field.push(character),
            }
            ended_record = false;
            continue;
        }

        if after_quote && !matches!(character, ',' | '\r' | '\n') {
            return Err("unexpected character after a quoted CSV field".into());
        }
        match character {
            '"' if field.is_empty() && !after_quote => quoted = true,
            '"' => return Err("quote in an unquoted CSV field".into()),
            ',' => {
                record.push(std::mem::take(&mut field));
                after_quote = false;
                ended_record = false;
            }
            '\r' | '\n' => {
                if character == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
                after_quote = false;
                ended_record = true;
            }
            character => {
                field.push(character);
                after_quote = false;
                ended_record = false;
            }
        }
    }

    if quoted {
        return Err("unterminated quoted CSV field".into());
    }
    if !ended_record || !record.is_empty() || !field.is_empty() || after_quote {
        record.push(field);
        records.push(record);
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Application, CollectionRunFailurePolicy, NameValue, SavedRequest, SavedRequestBody,
        VariableDefinition, VariableScopes, create_collection, create_collection_run_plan,
        save_collection_request,
    };
    use std::{
        io::{Cursor, Read, Write},
        net::{TcpListener, TcpStream},
        thread,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temp_path(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "pocketfox-iterations-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn saved_request(url: String) -> SavedRequest {
        SavedRequest {
            id: "data-driven".into(),
            name: "Data driven".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url,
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

    fn read_request_line(stream: &mut TcpStream) -> String {
        let mut request = Vec::new();
        let mut chunk = [0; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut chunk).expect("read request");
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
        }
        String::from_utf8_lossy(&request)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned()
    }

    fn read_request_with_headers(stream: &mut TcpStream) -> String {
        let mut request = Vec::new();
        let mut chunk = [0; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut chunk).expect("read request");
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
        }
        String::from_utf8_lossy(&request).into_owned()
    }

    #[test]
    fn parses_csv_header_rows_and_quoted_values() {
        let rows = parse_iteration_data(
            IterationDataFormat::Csv,
            "name,note\r\nAda,\"hello, world\"\r\nLin,\"said \"\"hi\"\"\"\n",
        )
        .unwrap();

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].index, 1);
        assert_eq!(rows[0].values["note"], "hello, world");
        assert_eq!(rows[1].values["note"], "said \"hi\"");
    }

    #[test]
    fn quoted_csv_fields_can_contain_line_breaks() {
        let rows = parse_iteration_data(IterationDataFormat::Csv, "id,note\n1,\"first\nsecond\"\n")
            .unwrap();

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].values["note"], "first\nsecond");
    }

    #[test]
    fn csv_rejects_duplicate_headers_and_inconsistent_row_width() {
        assert!(parse_iteration_data(IterationDataFormat::Csv, "id,id\na,b\n").is_err());
        assert!(parse_iteration_data(IterationDataFormat::Csv, "id,name\n1\n").is_err());
    }

    #[test]
    fn csv_rejects_empty_data_and_header_only_sources() {
        for input in ["", "id\n"] {
            assert!(parse_iteration_data(IterationDataFormat::Csv, input).is_err());
        }
    }

    #[test]
    fn parses_json_objects_and_serializes_non_string_values() {
        let rows = parse_iteration_data(
            IterationDataFormat::Json,
            r#"[{"name":"Ada","active":true,"tags":["a","b"]}]"#,
        )
        .unwrap();

        assert_eq!(rows[0].values["name"], "Ada");
        assert_eq!(rows[0].values["active"], "true");
        assert_eq!(rows[0].values["tags"], r#"["a","b"]"#);
    }

    #[test]
    fn json_requires_an_array_of_objects_with_at_least_one_row() {
        assert!(parse_iteration_data(IterationDataFormat::Json, "{}").is_err());
        assert!(parse_iteration_data(IterationDataFormat::Json, "[]").is_err());
        assert!(parse_iteration_data(IterationDataFormat::Json, "[1]").is_err());
    }

    #[test]
    fn jsonl_yields_rows_incrementally_and_skips_blank_lines() {
        let input = Cursor::new("{\"id\":1}\n\n{\"id\":2}\n");
        let rows = JsonLinesReader::new(input)
            .collect::<Result<Vec<_>, _>>()
            .unwrap();

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].index, 1);
        assert_eq!(rows[1].values["id"], "2");

        let parsed = parse_iteration_data(IterationDataFormat::JsonLines, "{\"id\":1}\n").unwrap();
        assert_eq!(parsed[0].values["id"], "1");
    }

    #[test]
    fn jsonl_source_spools_rows_and_replays_them_with_the_same_fingerprint() {
        let input = (1..=20_000)
            .map(|index| format!("{{\"id\":{index},\"name\":\"row-{index}\"}}\n"))
            .collect::<String>();
        let parsed = parse_iteration_data(IterationDataFormat::JsonLines, &input).unwrap();
        let source = IterationDataSource::from_json_lines(Cursor::new(input)).unwrap();
        let snapshot_path = match &source.storage {
            IterationDataStorage::Encrypted(snapshot) => snapshot.file.path().to_owned(),
            IterationDataStorage::Memory(_) => panic!("JSONL source should use a disk snapshot"),
        };

        let encrypted = std::fs::read(&snapshot_path).unwrap();
        assert!(!encrypted.windows(5).any(|window| window == b"row-1"));
        assert_eq!(source.row_count(), 20_000);
        assert_eq!(source.fingerprint(), iteration_data_hash(&parsed));
        let mut replay = source.rows().unwrap();
        assert_eq!(replay.next().unwrap().unwrap().values["id"], "1");
        assert_eq!(replay.by_ref().count(), 19_999);

        let shared = source.clone();
        drop(source);
        assert!(snapshot_path.exists());
        drop(shared);
        assert!(snapshot_path.exists());
        drop(replay);
        assert!(!snapshot_path.exists());
    }

    #[test]
    fn jsonl_source_rejects_invalid_rows_before_returning_a_snapshot() {
        let error =
            IterationDataSource::from_json_lines(Cursor::new("{\"id\":1}\ninvalid\n")).unwrap_err();
        assert!(error.contains("line 2"));
    }

    #[test]
    fn jsonl_source_rejects_a_tampered_snapshot_record() {
        use std::io::{Seek, SeekFrom};

        let source = IterationDataSource::from_json_lines(Cursor::new("{\"id\":1}\n")).unwrap();
        let snapshot = match &source.storage {
            IterationDataStorage::Encrypted(snapshot) => snapshot,
            IterationDataStorage::Memory(_) => panic!("JSONL source should use a disk snapshot"),
        };
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .open(snapshot.file.path())
            .unwrap();
        file.seek(SeekFrom::Start(8)).unwrap();
        file.write_all(b"X").unwrap();
        file.flush().unwrap();

        let error = source.rows().unwrap().next().unwrap().unwrap_err();
        assert!(error.contains("failed authentication"));
    }

    #[test]
    fn jsonl_reports_the_source_line_for_invalid_records() {
        let input = Cursor::new("{\"id\":1}\nnot-json\n");
        let rows = JsonLinesReader::new(input).collect::<Result<Vec<_>, _>>();

        assert!(rows.unwrap_err().contains("line 2"));
    }

    #[test]
    fn jsonl_rejects_empty_data_and_blank_lines() {
        for input in ["", "\n \r\n\t\n"] {
            let result = JsonLinesReader::new(Cursor::new(input)).collect::<Result<Vec<_>, _>>();
            assert_eq!(
                result.unwrap_err(),
                "JSONL iteration data must contain at least one row"
            );
        }
    }

    #[test]
    fn data_plan_has_a_stable_fingerprint_of_normalized_rows() {
        let first =
            parse_iteration_data(IterationDataFormat::Json, r#"[{"a":"one","b":"two"}]"#).unwrap();
        let reordered =
            parse_iteration_data(IterationDataFormat::Json, r#"[{"b":"two","a":"one"}]"#).unwrap();
        let changed =
            parse_iteration_data(IterationDataFormat::Json, r#"[{"a":"one","b":"changed"}]"#)
                .unwrap();
        let first_hash = iteration_data_hash(&first);
        assert_eq!(first_hash, iteration_data_hash(&reordered));
        assert_ne!(first_hash, iteration_data_hash(&changed));
        assert!(first_hash.starts_with("fnv1a64:"));
    }

    #[test]
    fn data_and_matrix_preflight_return_deduplicated_file_warnings() {
        let root = temp_path("file-warning-preflight");
        let collection = create_collection(&root, "File warning preflight").unwrap();
        let source = root.join("large.bin");
        File::create(&source)
            .unwrap()
            .set_len(2 * 1024 * 1024)
            .unwrap();
        let reference = crate::register_local_request_file(&root, &source).unwrap();
        crate::set_asset_warning_threshold(&root, 1).unwrap();
        let mut request = saved_request("https://example.test/upload".into());
        request.body = SavedRequestBody::BinaryFile {
            reference,
            content_type: "application/octet-stream".into(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        let local_environment =
            crate::create_collection_environment(&collection.path, "Local").unwrap();
        let staging_environment =
            crate::create_collection_environment(&collection.path, "Staging").unwrap();
        let local_plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &[request.id.clone()],
            CollectionRunFailurePolicy::FailFast,
            Some(local_environment.profile.id.clone()),
            VariableScopes::default(),
        )
        .unwrap();
        let staging_plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &[request.id.clone()],
            CollectionRunFailurePolicy::FailFast,
            Some(staging_environment.profile.id.clone()),
            VariableScopes::default(),
        )
        .unwrap();
        let data = create_collection_data_run_plan(
            staging_plan,
            vec![IterationDataRow {
                index: 1,
                values: BTreeMap::new(),
            }],
        )
        .unwrap();
        let local_data =
            create_collection_data_run_plan_from_source(local_plan, data.source.clone()).unwrap();
        let data_warnings = preflight_collection_data_run_warnings(&data, &root);
        assert_eq!(data_warnings.len(), 1);

        let matrix = create_collection_environment_matrix_plan(
            vec![
                CollectionEnvironmentMatrixCellPlan {
                    environment_id: Some(local_environment.profile.id),
                    environment_name: "Local".into(),
                    plan: CollectionEnvironmentMatrixCellPlanKind::Data(local_data),
                },
                CollectionEnvironmentMatrixCellPlan {
                    environment_id: Some(staging_environment.profile.id),
                    environment_name: "Staging".into(),
                    plan: CollectionEnvironmentMatrixCellPlanKind::Data(data),
                },
            ],
            CollectionRunFailurePolicy::FailFast,
        )
        .unwrap();
        let matrix_warnings = preflight_collection_environment_matrix_warnings(&matrix, &root);
        assert_eq!(matrix_warnings.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn selects_rows_without_changing_source_identity_and_preserves_source_order() {
        let root = temp_path("selection");
        let collection = create_collection(&root, "Iteration selection").unwrap();
        save_collection_request(
            &collection.path,
            &saved_request("https://example.test/".into()),
            None,
        )
        .unwrap();
        let base_plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["data-driven".into()],
            CollectionRunFailurePolicy::FailFast,
            None,
            Default::default(),
        )
        .unwrap();
        let rows =
            parse_iteration_data(IterationDataFormat::Json, r#"[{"id":1},{"id":2},{"id":3}]"#)
                .unwrap();
        let plan = create_collection_data_run_plan(base_plan, rows).unwrap();
        let selected = select_collection_data_run_rows(&plan, &[3, 1]).unwrap();

        assert_eq!(
            selected
                .rows()
                .unwrap()
                .iter()
                .map(|row| row.index)
                .collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(selected.total_rows(), 3);
        assert_eq!(selected.source_hash(), plan.source_hash());
        assert!(select_collection_data_run_rows(&plan, &[]).is_err());
        assert!(select_collection_data_run_rows(&plan, &[1, 1]).is_err());
        assert!(select_collection_data_run_rows(&plan, &[4]).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn environment_matrix_requires_unique_environments_and_matching_rows() {
        let root = temp_path("matrix-plan");
        let collection = create_collection(&root, "Environment matrix").unwrap();
        save_collection_request(
            &collection.path,
            &saved_request("https://example.test/".into()),
            None,
        )
        .unwrap();
        let rows =
            parse_iteration_data(IterationDataFormat::Json, r#"[{"id":"one"},{"id":"two"}]"#)
                .unwrap();
        let make_plan = |environment_id: &str, indexes: &[usize]| {
            let base_plan = create_collection_run_plan(
                &collection.path,
                &collection.id,
                &["data-driven".into()],
                CollectionRunFailurePolicy::ContinueOnError,
                Some(environment_id.into()),
                Default::default(),
            )
            .unwrap();
            let plan = create_collection_data_run_plan(base_plan, rows.clone()).unwrap();
            let plan = select_collection_data_run_rows(&plan, indexes).unwrap();
            CollectionEnvironmentMatrixCellPlan {
                environment_id: Some(environment_id.into()),
                environment_name: environment_id.into(),
                plan: CollectionEnvironmentMatrixCellPlanKind::Data(plan),
            }
        };

        let matrix = create_collection_environment_matrix_plan(
            vec![make_plan("local", &[1, 2]), make_plan("staging", &[1, 2])],
            CollectionRunFailurePolicy::ContinueOnError,
        )
        .unwrap();
        assert_eq!(matrix.cells().len(), 2);
        assert!(
            create_collection_environment_matrix_plan(
                vec![make_plan("local", &[1]), make_plan("local", &[1])],
                CollectionRunFailurePolicy::ContinueOnError,
            )
            .is_err()
        );
        assert!(
            create_collection_environment_matrix_plan(
                vec![make_plan("local", &[1]), make_plan("staging", &[2])],
                CollectionRunFailurePolicy::ContinueOnError,
            )
            .is_err()
        );
        let mut mismatched_environment = make_plan("local", &[1]);
        mismatched_environment.environment_id = Some("staging".into());
        assert!(
            create_collection_environment_matrix_plan(
                vec![mismatched_environment],
                CollectionRunFailurePolicy::ContinueOnError,
            )
            .is_err()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn environment_matrix_runs_cells_in_order_with_isolated_scopes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            (0..2)
                .map(|index| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let request = read_request_with_headers(&mut stream);
                    let response = if index == 0 {
                        b"HTTP/1.1 200 OK\r\nSet-Cookie: session=first-cell; Path=/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".as_slice()
                    } else {
                        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".as_slice()
                    };
                    stream.write_all(response).unwrap();
                    request
                })
                .collect::<Vec<_>>()
        });
        let root = temp_path("matrix-run");
        let collection = create_collection(&root, "Environment matrix").unwrap();
        save_collection_request(
            &collection.path,
            &saved_request("{{host}}/resource".into()),
            None,
        )
        .unwrap();
        let rows = parse_iteration_data(IterationDataFormat::Json, r#"[{"id":"one"}]"#).unwrap();
        let cells = ["first", "second"]
            .into_iter()
            .map(|environment_id| {
                let mut scopes = VariableScopes::default();
                scopes.environment.insert(
                    "host".into(),
                    VariableDefinition::from_source(
                        format!("http://{address}/{environment_id}"),
                        format!("environment {environment_id}"),
                    ),
                );
                let base_plan = create_collection_run_plan(
                    &collection.path,
                    &collection.id,
                    &["data-driven".into()],
                    CollectionRunFailurePolicy::ContinueOnError,
                    Some(environment_id.into()),
                    scopes,
                )
                .unwrap();
                CollectionEnvironmentMatrixCellPlan {
                    environment_id: Some(environment_id.into()),
                    environment_name: environment_id.into(),
                    plan: CollectionEnvironmentMatrixCellPlanKind::Data(
                        create_collection_data_run_plan(base_plan, rows.clone()).unwrap(),
                    ),
                }
            })
            .collect();
        let plan = create_collection_environment_matrix_plan(
            cells,
            CollectionRunFailurePolicy::ContinueOnError,
        )
        .unwrap();
        let application = Application::new().unwrap();

        let result = run_collection_environment_matrix_plan(
            &application,
            &root,
            &plan,
            std::future::pending(),
        )
        .await;
        let requests = server.join().unwrap();

        assert_eq!(result.status, CollectionRunStatus::Completed);
        assert_eq!(result.cells.len(), 2);
        assert_eq!(
            requests
                .iter()
                .map(|request| request.lines().next().unwrap_or_default().to_owned())
                .collect::<Vec<_>>(),
            [
                "GET /first/resource HTTP/1.1",
                "GET /second/resource HTTP/1.1"
            ]
        );
        assert!(!requests[1].to_ascii_lowercase().contains("cookie:"));
        assert_eq!(
            result
                .cells
                .iter()
                .map(|cell| cell.environment_id.as_deref())
                .collect::<Vec<_>>(),
            [Some("first"), Some("second")]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn environment_matrix_cancellation_keeps_completed_cells_and_stops_later_cells() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (cancel_sender, cancel_receiver) = tokio::sync::oneshot::channel();
        let server = thread::spawn(move || {
            let mut cancel_sender = Some(cancel_sender);
            let mut requests = Vec::new();
            for index in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                requests.push(read_request_line(&mut stream));
                if index == 0 {
                    stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .unwrap();
                } else {
                    cancel_sender.take().unwrap().send(()).unwrap();
                    stream
                        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                        .unwrap();
                    let mut byte = [0; 1];
                    let _ = stream.read(&mut byte);
                }
            }
            requests
        });
        let root = temp_path("matrix-cancel");
        let collection = create_collection(&root, "Environment matrix cancellation").unwrap();
        save_collection_request(
            &collection.path,
            &saved_request(format!("http://{address}/resource")),
            None,
        )
        .unwrap();
        let cells = ["first", "second", "third"]
            .into_iter()
            .map(|environment_id| {
                let plan = create_collection_run_plan(
                    &collection.path,
                    &collection.id,
                    &["data-driven".into()],
                    CollectionRunFailurePolicy::ContinueOnError,
                    Some(environment_id.into()),
                    Default::default(),
                )
                .unwrap();
                CollectionEnvironmentMatrixCellPlan {
                    environment_id: Some(environment_id.into()),
                    environment_name: environment_id.into(),
                    plan: CollectionEnvironmentMatrixCellPlanKind::Single(plan),
                }
            })
            .collect();
        let matrix = create_collection_environment_matrix_plan(
            cells,
            CollectionRunFailurePolicy::ContinueOnError,
        )
        .unwrap();

        let result = run_collection_environment_matrix_plan(
            &Application::new().unwrap(),
            &root,
            &matrix,
            async move {
                let _ = cancel_receiver.await;
            },
        )
        .await;
        let requests = server.join().unwrap();

        assert_eq!(result.status, CollectionRunStatus::Cancelled);
        assert_eq!(result.cells.len(), 2);
        assert_eq!(result.cells[0].environment_id.as_deref(), Some("first"));
        assert_eq!(
            match &result.cells[0].result {
                CollectionEnvironmentMatrixCellOutput::Single(result) => &result.status,
                CollectionEnvironmentMatrixCellOutput::Data(_) => unreachable!(),
            },
            &CollectionRunStatus::Completed
        );
        assert_eq!(result.cells[1].environment_id.as_deref(), Some("second"));
        assert_eq!(
            match &result.cells[1].result {
                CollectionEnvironmentMatrixCellOutput::Single(result) => &result.status,
                CollectionEnvironmentMatrixCellOutput::Data(_) => unreachable!(),
            },
            &CollectionRunStatus::Cancelled
        );
        assert_eq!(
            requests,
            ["GET /resource HTTP/1.1", "GET /resource HTTP/1.1"]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn environment_matrix_failure_policy_stops_or_continues_between_cells() {
        let addresses = [
            TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap(),
            TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap(),
        ];
        let root = temp_path("matrix-failure-policy");
        let collection = create_collection(&root, "Environment failure policy").unwrap();
        save_collection_request(
            &collection.path,
            &saved_request("http://{{host}}/resource".into()),
            None,
        )
        .unwrap();
        let cells = ["first", "second"]
            .into_iter()
            .zip(addresses)
            .map(|(environment_id, address)| {
                let mut scopes = crate::VariableScopes::default();
                scopes.environment.insert(
                    "host".into(),
                    crate::VariableDefinition::from_source(
                        address.to_string(),
                        format!("environment {environment_id}"),
                    ),
                );
                let run_plan = create_collection_run_plan(
                    &collection.path,
                    &collection.id,
                    &["data-driven".into()],
                    CollectionRunFailurePolicy::ContinueOnError,
                    Some(environment_id.into()),
                    scopes,
                )
                .unwrap();
                CollectionEnvironmentMatrixCellPlan {
                    environment_id: Some(environment_id.into()),
                    environment_name: environment_id.into(),
                    plan: CollectionEnvironmentMatrixCellPlanKind::Single(run_plan),
                }
            })
            .collect::<Vec<_>>();
        let application = Application::new().unwrap();
        let fail_fast = create_collection_environment_matrix_plan(
            cells.clone(),
            CollectionRunFailurePolicy::FailFast,
        )
        .unwrap();
        let result = run_collection_environment_matrix_plan(
            &application,
            &root,
            &fail_fast,
            std::future::pending(),
        )
        .await;
        assert_eq!(result.status, CollectionRunStatus::Failed);
        assert_eq!(result.cells.len(), 1);

        let continue_on_error = create_collection_environment_matrix_plan(
            cells,
            CollectionRunFailurePolicy::ContinueOnError,
        )
        .unwrap();
        let result = run_collection_environment_matrix_plan(
            &application,
            &root,
            &continue_on_error,
            std::future::pending(),
        )
        .await;
        assert_eq!(result.status, CollectionRunStatus::Failed);
        assert_eq!(result.cells.len(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn missing_iteration_field_falls_back_to_environment_scope() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request_line = read_request_line(&mut stream);
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
            request_line
        });
        let root = temp_path("missing-data-field-fallback");
        let collection = create_collection(&root, "Missing data field fallback").unwrap();
        let request = saved_request(format!("http://{address}/{{{{route}}}}"));
        save_collection_request(&collection.path, &request, None).unwrap();
        let mut scopes = VariableScopes::default();
        scopes
            .environment
            .insert("route".into(), VariableDefinition::new("environment-route"));
        let base_plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &[request.id],
            CollectionRunFailurePolicy::ContinueOnError,
            Some("test-environment".into()),
            scopes,
        )
        .unwrap();
        let rows = parse_iteration_data(IterationDataFormat::Json, "[{}]").unwrap();
        let plan = create_collection_data_run_plan(base_plan, rows).unwrap();

        let result = run_collection_data_plan(
            &Application::new().unwrap(),
            &root,
            &plan,
            std::future::pending(),
        )
        .await;
        let request_line = server.join().unwrap();

        assert_eq!(result.status, CollectionRunStatus::Completed);
        assert!(
            request_line.starts_with("GET /environment-route "),
            "{request_line}"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn runs_the_same_plan_once_per_data_row_with_isolated_data_scope() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            (0..4)
                .map(|_| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let request_line = read_request_line(&mut stream);
                    stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .unwrap();
                    request_line
                })
                .collect::<Vec<_>>()
        });
        let root = temp_path("run");
        let collection = create_collection(&root, "Iterations").unwrap();
        let mut request = saved_request(format!("http://{address}/{{{{id}}}}"));
        request.post_response_script = r#"
          if (pm.iterationData.get("id") === "first") {
            pm.variables.set("row_unset", "yes");
            pm.iterationData.unset("id");
          }
        "#
        .into();
        save_collection_request(&collection.path, &request, None).unwrap();
        let mut check_request = saved_request(format!("http://{address}/check"));
        check_request.id = "check-unset".into();
        check_request.name = "Check unset scope".into();
        check_request.post_response_script = r#"
          pm.test("unset persists only in its iteration", () => {
            if (pm.variables.get("row_unset") === "yes") {
              if (pm.iterationData.has("id")) throw new Error("unset data key returned within the iteration");
            } else if (pm.iterationData.get("id") !== "second") {
              throw new Error("next iteration did not restore its source row");
            }
          });
        "#.into();
        save_collection_request(&collection.path, &check_request, None).unwrap();
        let base_plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["data-driven".into(), "check-unset".into()],
            CollectionRunFailurePolicy::ContinueOnError,
            None,
            Default::default(),
        )
        .unwrap();
        let rows = parse_iteration_data(
            IterationDataFormat::Json,
            r#"[{"id":"first"},{"id":"second"}]"#,
        )
        .unwrap();
        let plan = create_collection_data_run_plan(base_plan, rows).unwrap();

        let result = run_collection_data_plan(
            &Application::new().unwrap(),
            &root,
            &plan,
            std::future::pending(),
        )
        .await;
        let request_lines = server.join().unwrap();

        assert_eq!(result.status, CollectionRunStatus::Completed);
        assert_eq!(result.iterations.len(), 2);
        assert_eq!(result.iterations[0].index, 1);
        assert_eq!(result.iterations[1].index, 2);
        assert_eq!(
            result.iterations[0].result.status,
            CollectionRunStatus::Completed
        );
        assert_eq!(
            result.iterations[1].result.status,
            CollectionRunStatus::Completed
        );
        for iteration in &result.iterations {
            let checks = iteration.result.steps[1]
                .execution
                .as_ref()
                .unwrap()
                .post_response
                .as_ref()
                .unwrap();
            assert!(checks.tests[0].passed, "{:?}", checks.tests[0].error);
        }
        assert_eq!(result.run_id, result.iterations[0].result.run_id);
        assert!(request_lines[0].starts_with("GET /first HTTP/1.1"));
        assert!(request_lines[1].starts_with("GET /check HTTP/1.1"));
        assert!(request_lines[2].starts_with("GET /second HTTP/1.1"));
        assert!(request_lines[3].starts_with("GET /check HTTP/1.1"));
        assert_eq!(plan.rows().unwrap()[0].values["id"], "first");
        assert_eq!(plan.rows().unwrap()[1].values["id"], "second");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn validates_every_iteration_before_sending_any_request() {
        let root = temp_path("preflight");
        let collection = create_collection(&root, "Iterations").unwrap();
        save_collection_request(
            &collection.path,
            &saved_request("https://example.test/{{required}}".into()),
            None,
        )
        .unwrap();
        let base_plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["data-driven".into()],
            CollectionRunFailurePolicy::ContinueOnError,
            None,
            Default::default(),
        )
        .unwrap();
        let rows =
            parse_iteration_data(IterationDataFormat::Json, r#"[{"required":"present"},{}]"#)
                .unwrap();
        let plan = create_collection_data_run_plan(base_plan, rows).unwrap();

        let result = run_collection_data_plan(
            &Application::new().unwrap(),
            &root,
            &plan,
            std::future::pending(),
        )
        .await;

        assert_eq!(result.status, CollectionRunStatus::Failed);
        assert_eq!(result.source_hash, plan.source_hash());
        assert_eq!(result.total_rows, 2);
        assert!(result.iterations.is_empty());
        assert_eq!(result.preflight_issues.len(), 1);
        assert_eq!(result.preflight_issues[0].iteration_index, 2);
        assert!(
            result.preflight_issues[0]
                .issue
                .message
                .contains("required")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn fail_fast_stops_after_the_first_failed_iteration() {
        let root = temp_path("fail-fast");
        let collection = create_collection(&root, "Iterations").unwrap();
        let mut request = saved_request("https://example.test/".into());
        request.pre_request_script = "throw new Error('stop iteration')".into();
        save_collection_request(&collection.path, &request, None).unwrap();
        let base_plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["data-driven".into()],
            CollectionRunFailurePolicy::FailFast,
            None,
            Default::default(),
        )
        .unwrap();
        let rows =
            parse_iteration_data(IterationDataFormat::Json, r#"[{"id":1},{"id":2}]"#).unwrap();
        let plan = create_collection_data_run_plan(base_plan, rows).unwrap();

        let result = run_collection_data_plan(
            &Application::new().unwrap(),
            &root,
            &plan,
            std::future::pending(),
        )
        .await;

        assert_eq!(result.status, CollectionRunStatus::Failed);
        assert_eq!(result.iterations.len(), 1);
        assert_eq!(result.iterations[0].index, 1);
        assert_eq!(
            result.iterations[0].result.status,
            CollectionRunStatus::Failed
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cancellation_returns_the_current_iteration_and_stops_later_rows() {
        let root = temp_path("cancel");
        let collection = create_collection(&root, "Iterations").unwrap();
        save_collection_request(
            &collection.path,
            &saved_request("https://example.test/".into()),
            None,
        )
        .unwrap();
        let base_plan = create_collection_run_plan(
            &collection.path,
            &collection.id,
            &["data-driven".into()],
            CollectionRunFailurePolicy::ContinueOnError,
            None,
            Default::default(),
        )
        .unwrap();
        let rows =
            parse_iteration_data(IterationDataFormat::Json, r#"[{"id":1},{"id":2}]"#).unwrap();
        let plan = create_collection_data_run_plan(base_plan, rows).unwrap();

        let result =
            run_collection_data_plan(&Application::new().unwrap(), &root, &plan, async {}).await;

        assert_eq!(result.status, CollectionRunStatus::Cancelled);
        assert_eq!(result.iterations.len(), 1);
        assert_eq!(result.iterations[0].index, 1);
        assert_eq!(
            result.iterations[0].result.status,
            CollectionRunStatus::Cancelled
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
