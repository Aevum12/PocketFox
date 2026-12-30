use crate::{CollectionAvailability, WorkspaceSummary, open_workspace};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

const MIGRATION_REPORT_VERSION: u16 = 1;
const CURRENT_STORAGE_VERSION: u64 = 1;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct WorkspaceMigrationChange {
    pub path: String,
    pub from_schema_version: Option<u64>,
    pub to_schema_version: u64,
    pub sha256_before: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct WorkspaceMigrationPlan {
    pub schema_version: u16,
    pub workspace_path: String,
    pub changes: Vec<WorkspaceMigrationChange>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct WorkspaceMigrationResult {
    pub schema_version: u16,
    pub applied: bool,
    pub plan: WorkspaceMigrationPlan,
}

/// Builds a read-only plan for adding schema versions to supported legacy manifests.
pub fn plan_workspace_migration(root: impl AsRef<Path>) -> Result<WorkspaceMigrationPlan, String> {
    let workspace = open_workspace(root)?;
    build_plan(&workspace)
}

/// Applies an unchanged plan by atomically adding schema version 1 to each legacy file.
pub fn apply_workspace_migration(
    root: impl AsRef<Path>,
    expected: &WorkspaceMigrationPlan,
) -> Result<WorkspaceMigrationResult, String> {
    let workspace = open_workspace(root)?;
    let _workspace_lock = crate::storage_lock::workspace_write_lock(&workspace.root)?;
    let current = plan_workspace_migration(&workspace.root)?;
    if &current != expected {
        return Err("workspace changed after migration preview; generate a new plan".into());
    }
    let _collection_locks = workspace
        .collections
        .iter()
        .filter(|collection| {
            current
                .changes
                .iter()
                .any(|change| Path::new(&change.path).starts_with(&collection.path))
        })
        .map(|collection| crate::storage_lock::collection_write_lock(&collection.path))
        .collect::<Result<Vec<_>, _>>()?;
    if plan_workspace_migration(&workspace.root)? != current {
        return Err("workspace changed after migration preview; generate a new plan".into());
    }
    for change in &current.changes {
        let path = Path::new(&change.path);
        let metadata =
            fs::symlink_metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(format!(
                "migration target must be a regular file: {}",
                path.display()
            ));
        }
        let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let actual_hash = format!("{:x}", Sha256::digest(&bytes));
        if actual_hash != change.sha256_before {
            return Err(format!(
                "{} changed after migration preview; generate a new plan",
                path.display()
            ));
        }
        let mut value: Value = serde_json::from_slice(&bytes)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if value.get("schema_version").is_some() {
            return Err(format!(
                "{} no longer has a legacy schema version; generate a new plan",
                path.display()
            ));
        }
        value["schema_version"] = Value::from(change.to_schema_version);
        crate::workspace::atomic_write_json(path, &value)?;
    }
    Ok(WorkspaceMigrationResult {
        schema_version: MIGRATION_REPORT_VERSION,
        applied: true,
        plan: current,
    })
}

fn build_plan(workspace: &WorkspaceSummary) -> Result<WorkspaceMigrationPlan, String> {
    let mut changes = Vec::new();
    let mut warnings = Vec::new();
    for path in [
        workspace.root.join("workspace.json"),
        workspace.root.join("collections.json"),
    ] {
        inspect_versioned_file(&path, &mut changes)?;
    }
    for collection in &workspace.collections {
        match collection.availability {
            CollectionAvailability::Available => {}
            CollectionAvailability::Missing => {
                warnings.push(format!(
                    "Collection `{}` is missing and was not included in migration.",
                    collection.id
                ));
                continue;
            }
            CollectionAvailability::Invalid => {
                return Err(format!(
                    "Collection `{}` is invalid and cannot be migrated: {}",
                    collection.id,
                    collection.error.as_deref().unwrap_or("unknown error")
                ));
            }
        }
        inspect_versioned_file(&collection.path.join("collection.json"), &mut changes)?;
        for environment in crate::list_collection_environments(&collection.path)? {
            crate::load_collection_environment(&collection.path, &environment.id)?;
            inspect_versioned_file(
                &collection
                    .path
                    .join("environments")
                    .join(format!("{}.json", environment.id)),
                &mut changes,
            )?;
        }
    }
    changes.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(WorkspaceMigrationPlan {
        schema_version: MIGRATION_REPORT_VERSION,
        workspace_path: workspace.root.display().to_string(),
        changes,
        warnings,
    })
}

fn inspect_versioned_file(
    path: &Path,
    changes: &mut Vec<WorkspaceMigrationChange>,
) -> Result<(), String> {
    let metadata =
        fs::symlink_metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!(
            "migration target must be a regular file: {}",
            path.display()
        ));
    }
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    if let Some(version) = value.get("schema_version") {
        if version.as_u64() != Some(CURRENT_STORAGE_VERSION) {
            return Err(format!(
                "{} has unsupported schema_version `{version}`; expected {}",
                path.display(),
                CURRENT_STORAGE_VERSION
            ));
        }
        return Ok(());
    }
    changes.push(WorkspaceMigrationChange {
        path: path.display().to_string(),
        from_schema_version: None,
        to_schema_version: CURRENT_STORAGE_VERSION,
        sha256_before: format!("{:x}", Sha256::digest(&bytes)),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{apply_workspace_migration, plan_workspace_migration};
    use crate::{create_collection, create_collection_environment, open_or_create_workspace};
    use serde_json::Value;
    use std::fs;

    fn remove_schema_version(path: &std::path::Path) {
        let mut value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        value.as_object_mut().unwrap().remove("schema_version");
        fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    }

    #[test]
    fn migration_preview_is_read_only_and_apply_is_idempotent() {
        let root =
            std::env::temp_dir().join(format!("pocketfox-migration-{}", uuid::Uuid::new_v4()));
        open_or_create_workspace(&root).unwrap();
        let collection = create_collection(&root, "Legacy").unwrap();
        let environment = create_collection_environment(&collection.path, "Local").unwrap();
        let legacy_paths = [
            root.join("workspace.json"),
            root.join("collections.json"),
            collection.path.join("collection.json"),
            collection
                .path
                .join("environments")
                .join(format!("{}.json", environment.profile.id)),
        ];
        for path in &legacy_paths {
            remove_schema_version(path);
        }
        let before = legacy_paths
            .iter()
            .map(|path| fs::read(path).unwrap())
            .collect::<Vec<_>>();

        let plan = plan_workspace_migration(&root).unwrap();

        assert_eq!(plan.changes.len(), 4);
        assert_eq!(
            legacy_paths
                .iter()
                .map(|path| fs::read(path).unwrap())
                .collect::<Vec<_>>(),
            before
        );
        let result = apply_workspace_migration(&root, &plan).unwrap();
        assert!(result.applied);
        for path in &legacy_paths {
            let value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(value["schema_version"], 1);
        }
        assert!(plan_workspace_migration(&root).unwrap().changes.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migration_rejects_stale_previews_and_unknown_future_versions() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-migration-stale-{}",
            uuid::Uuid::new_v4()
        ));
        open_or_create_workspace(&root).unwrap();
        remove_schema_version(&root.join("workspace.json"));
        let plan = plan_workspace_migration(&root).unwrap();
        fs::write(
            root.join("workspace.json"),
            r#"{"kind":"workspace","schema_version":2,"id":"main","name":"Future"}"#,
        )
        .unwrap();

        let error = apply_workspace_migration(&root, &plan).unwrap_err();
        assert!(error.contains("unsupported schema_version `2`"));
        fs::remove_dir_all(root).unwrap();
    }
}
