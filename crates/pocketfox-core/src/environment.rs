use crate::{NameValue, workspace};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnvironmentProfile {
    pub id: String,
    pub name: String,
    pub variables: Vec<NameValue>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedEnvironmentProfile {
    pub profile: EnvironmentProfile,
    pub snapshot: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnvironmentSummary {
    pub id: String,
    pub name: String,
}

/// Scans the canonical tracked representation of an environment for secret leaks.
pub fn scan_collection_environment_secret_leaks(
    profile: &EnvironmentProfile,
    known_secrets: &[String],
) -> Vec<crate::SecretLeakFinding> {
    crate::scan_secret_leaks(&environment_value(profile), known_secrets)
}

/// Lists tracked environments stored inside one collection.
pub fn list_collection_environments(
    collection_path: impl AsRef<Path>,
) -> Result<Vec<EnvironmentSummary>, String> {
    let collection_path = collection_root(collection_path.as_ref())?;
    let environments_dir = collection_path.join("environments");
    if !environments_dir.exists() {
        return Ok(Vec::new());
    }
    let environments_dir = checked_environments_dir(&collection_path)?;
    let entries = fs::read_dir(&environments_dir)
        .map_err(|error| format!("{}: {error}", environments_dir.display()))?;
    let mut summaries = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", environments_dir.display()))?;
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let value = workspace::read_json(&path)?;
        let profile = parse_environment(&value, &path.display().to_string())?;
        summaries.push(EnvironmentSummary {
            id: profile.id,
            name: profile.name,
        });
    }
    summaries.sort_by(|left, right| left.name.cmp(&right.name).then(left.id.cmp(&right.id)));
    Ok(summaries)
}

/// Loads one environment and returns its conflict-check snapshot.
pub fn load_collection_environment(
    collection_path: impl AsRef<Path>,
    environment_id: &str,
) -> Result<SavedEnvironmentProfile, String> {
    validate_environment_id(environment_id)?;
    let collection_path = collection_root(collection_path.as_ref())?;
    let path = checked_environment_file(&collection_path, environment_id)?;
    let value = workspace::read_json(&path)?;
    let profile = parse_environment(&value, &path.display().to_string())?;
    if profile.id != environment_id {
        return Err(format!("environment ID mismatch in {}", path.display()));
    }
    Ok(SavedEnvironmentProfile {
        profile,
        snapshot: snapshot(&value)?,
    })
}

/// Creates an empty environment profile with a stable, collection-local ID.
pub fn create_collection_environment(
    collection_path: impl AsRef<Path>,
    requested_name: &str,
) -> Result<SavedEnvironmentProfile, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let name = requested_name.trim();
    if name.is_empty() {
        return Err("environment name must not be empty".into());
    }
    let collection_path = collection_root(collection_path.as_ref())?;
    let existing = list_collection_environments(&collection_path)?;
    if existing
        .iter()
        .any(|environment| environment.name.eq_ignore_ascii_case(name))
    {
        return Err(format!("environment name `{name}` is already in use"));
    }
    let base_id = environment_slug(name);
    let id = unique_environment_id(&base_id, &existing);
    let profile = EnvironmentProfile {
        id,
        name: name.to_owned(),
        variables: Vec::new(),
    };
    validate_profile(&profile)?;
    let value = environment_value(&profile);
    let path = create_environment_file(&collection_path, &profile.id)?;
    workspace::atomic_create_json(&path, &value)?;
    Ok(SavedEnvironmentProfile {
        profile,
        snapshot: snapshot(&value)?,
    })
}

/// Saves one environment only if its on-disk snapshot still matches the caller's copy.
pub fn save_collection_environment(
    collection_path: impl AsRef<Path>,
    profile: &EnvironmentProfile,
    expected_snapshot: &str,
) -> Result<String, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    validate_profile(profile)?;
    let collection_path = collection_root(collection_path.as_ref())?;
    let current_path = checked_environment_file(&collection_path, &profile.id)?;
    let current = workspace::read_json(&current_path)?;
    let expected: Value = serde_json::from_str(expected_snapshot)
        .map_err(|error| format!("invalid environment snapshot: {error}"))?;
    if current != expected {
        return Err("environment changed on disk since it was opened".into());
    }
    if list_collection_environments(&collection_path)?
        .iter()
        .any(|environment| {
            environment.id != profile.id && environment.name.eq_ignore_ascii_case(&profile.name)
        })
    {
        return Err(format!(
            "environment name `{}` is already in use",
            profile.name
        ));
    }
    let value = environment_value(profile);
    workspace::atomic_write_json(&current_path, &value)?;
    snapshot(&value)
}

/// Deletes one environment only if the caller's snapshot is current.
pub fn delete_collection_environment(
    collection_path: impl AsRef<Path>,
    environment_id: &str,
    expected_snapshot: &str,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    validate_environment_id(environment_id)?;
    let collection_path = collection_root(collection_path.as_ref())?;
    let path = checked_environment_file(&collection_path, environment_id)?;
    let current = workspace::read_json(&path)?;
    let expected: Value = serde_json::from_str(expected_snapshot)
        .map_err(|error| format!("invalid environment snapshot: {error}"))?;
    if current != expected {
        return Err("environment changed on disk since it was opened".into());
    }
    fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))
}

fn collection_root(path: &Path) -> Result<PathBuf, String> {
    let root = fs::canonicalize(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if !root.is_dir() {
        return Err(format!(
            "collection path is not a directory: {}",
            root.display()
        ));
    }
    let manifest = workspace::read_json(&root.join("collection.json"))?;
    if manifest.get("kind").and_then(Value::as_str) != Some("collection") {
        return Err(format!(
            "{} has an unsupported collection manifest",
            root.display()
        ));
    }
    Ok(root)
}

fn checked_environments_dir(collection_path: &Path) -> Result<PathBuf, String> {
    let path = fs::canonicalize(collection_path.join("environments")).map_err(|error| {
        format!(
            "{}: {error}",
            collection_path.join("environments").display()
        )
    })?;
    if !path.starts_with(collection_path) || !path.is_dir() {
        return Err("environment directory escapes collection or is not a directory".into());
    }
    Ok(path)
}

fn checked_environment_file(collection_path: &Path, id: &str) -> Result<PathBuf, String> {
    let directory = checked_environments_dir(collection_path)?;
    Ok(directory.join(format!("{id}.json")))
}

fn create_environment_file(collection_path: &Path, id: &str) -> Result<PathBuf, String> {
    let directory = collection_path.join("environments");
    fs::create_dir_all(&directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    checked_environment_file(collection_path, id)
}

fn parse_environment(value: &Value, source: &str) -> Result<EnvironmentProfile, String> {
    if value.get("kind").and_then(Value::as_str) != Some("environment") {
        return Err(format!("{source} has an unsupported environment format"));
    }
    if let Some(schema_version) = value.get("schema_version")
        && schema_version.as_u64() != Some(1)
    {
        return Err(format!(
            "{source} has unsupported schema_version `{schema_version}`; expected 1"
        ));
    }
    let id = required_string(value, "id", source)?;
    validate_environment_id(&id)?;
    let name = required_string(value, "name", source)?;
    let fields = value
        .get("variables")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{source} is missing its variables array"))?;
    let variables = fields
        .iter()
        .map(|field| {
            Ok(NameValue {
                name: required_string(field, "name", source)?,
                value: required_string(field, "value", source)?,
                description: field
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                enabled: field
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let profile = EnvironmentProfile {
        id,
        name,
        variables,
    };
    validate_profile(&profile)?;
    Ok(profile)
}

fn validate_profile(profile: &EnvironmentProfile) -> Result<(), String> {
    validate_environment_id(&profile.id)?;
    if profile.name.trim().is_empty() || profile.name != profile.name.trim() {
        return Err("environment name must not be empty or have surrounding whitespace".into());
    }
    let mut names = BTreeSet::new();
    for variable in &profile.variables {
        if variable.name.trim().is_empty() || variable.name != variable.name.trim() {
            return Err(
                "environment variable names must not be empty or have surrounding whitespace"
                    .into(),
            );
        }
        if !names.insert(variable.name.as_str()) {
            return Err(format!(
                "environment variable `{}` is duplicated",
                variable.name
            ));
        }
    }
    Ok(())
}

fn validate_environment_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(
            "environment ID must contain only lowercase letters, digits, and hyphens".into(),
        );
    }
    if workspace::is_windows_reserved_stem(id) {
        return Err("environment ID is a reserved Windows file name".into());
    }
    Ok(())
}

fn environment_value(profile: &EnvironmentProfile) -> Value {
    json!({
        "kind": "environment",
        "schema_version": 1,
        "id": profile.id,
        "name": profile.name,
        "variables": profile.variables.iter().map(|variable| json!({
            "name": variable.name,
            "value": variable.value,
            "description": variable.description,
            "enabled": variable.enabled,
        })).collect::<Vec<_>>(),
    })
}

fn required_string(value: &Value, key: &str, source: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{source} is missing string field `{key}`"))
}

fn snapshot(value: &Value) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

fn environment_slug(name: &str) -> String {
    let slug = name
        .to_ascii_lowercase()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let slug = if slug.is_empty() {
        "environment".into()
    } else {
        slug
    };
    if workspace::is_windows_reserved_stem(&slug) {
        format!("environment-{slug}")
    } else {
        slug
    }
}

fn unique_environment_id(base: &str, existing: &[EnvironmentSummary]) -> String {
    if !existing.iter().any(|environment| environment.id == base) {
        return base.to_owned();
    }
    let mut suffix = 2;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !existing
            .iter()
            .any(|environment| environment.id == candidate)
        {
            return candidate;
        }
        suffix += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn reserved_windows_environment_names_get_portable_ids() {
        assert_eq!(environment_slug("CON"), "environment-con");
        assert!(validate_environment_id("lpt1").is_err());
        assert!(validate_environment_id("environment-con").is_ok());
    }

    fn collection_path(test_name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "pocketfox-environments-{test_name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn environment_secret_scan_uses_the_canonical_storage_shape() {
        let profile = EnvironmentProfile {
            id: "local".into(),
            name: "Local".into(),
            variables: vec![NameValue::new(
                "DATABASE_URL",
                "mongodb://admin:password@db.example.test/app",
            )],
        };

        let findings = scan_collection_environment_secret_leaks(&profile, &[]);

        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].path, "$/variables/0/value");
        assert_eq!(findings[0].rule_id, "database-connection-password");
    }

    #[test]
    fn collection_can_store_multiple_independent_environment_profiles() {
        let parent = collection_path("multi");
        let collection = parent.join("demo.pfox");
        fs::create_dir_all(&collection).unwrap();
        fs::write(
            collection.join("collection.json"),
            r#"{"kind":"collection","id":"demo","name":"Demo","requests":[]}"#,
        )
        .unwrap();

        let local = create_collection_environment(&collection, "Local").unwrap();
        let prod = create_collection_environment(&collection, "Production").unwrap();
        let mut edited = local.profile.clone();
        edited
            .variables
            .push(NameValue::new("base_url", "http://localhost"));
        let updated_snapshot =
            save_collection_environment(&collection, &edited, &local.snapshot).unwrap();
        let loaded = load_collection_environment(&collection, &edited.id).unwrap();

        assert_eq!(loaded.profile.variables[0].value, "http://localhost");
        assert_eq!(loaded.snapshot, updated_snapshot);
        assert_eq!(
            list_collection_environments(&collection)
                .unwrap()
                .iter()
                .map(|environment| environment.name.as_str())
                .collect::<Vec<_>>(),
            ["Local", "Production"]
        );
        assert!(collection.join("environments/local.json").is_file());
        assert!(collection.join("environments/production.json").is_file());

        delete_collection_environment(&collection, &prod.profile.id, &prod.snapshot).unwrap();
        assert_eq!(list_collection_environments(&collection).unwrap().len(), 1);
        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn loading_an_environment_rejects_a_future_schema_version() {
        let parent = collection_path("future-version");
        let collection = parent.join("demo.pfox");
        fs::create_dir_all(&collection).unwrap();
        fs::write(
            collection.join("collection.json"),
            r#"{"kind":"collection","id":"demo","name":"Demo","requests":[]}"#,
        )
        .unwrap();
        let saved = create_collection_environment(&collection, "Local").unwrap();
        let environment_path = collection
            .join("environments")
            .join(format!("{}.json", saved.profile.id));
        let mut environment: Value =
            serde_json::from_slice(&fs::read(&environment_path).unwrap()).unwrap();
        environment["schema_version"] = Value::from(2);
        fs::write(
            &environment_path,
            serde_json::to_vec_pretty(&environment).unwrap(),
        )
        .unwrap();

        let error = load_collection_environment(&collection, &saved.profile.id).unwrap_err();

        assert!(error.contains("unsupported schema_version `2`"));
        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn environment_save_rejects_stale_snapshot_and_duplicate_variable_names() {
        let parent = collection_path("conflict");
        let collection = parent.join("demo.pfox");
        fs::create_dir_all(&collection).unwrap();
        fs::write(
            collection.join("collection.json"),
            r#"{"kind":"collection","id":"demo","name":"Demo","requests":[]}"#,
        )
        .unwrap();
        let saved = create_collection_environment(&collection, "Test").unwrap();
        let mut first = saved.profile.clone();
        first.variables.push(NameValue::new("host", "test.local"));
        let current_snapshot =
            save_collection_environment(&collection, &first, &saved.snapshot).unwrap();

        let mut stale_copy = saved.profile.clone();
        stale_copy
            .variables
            .push(NameValue::new("host", "stale.local"));
        assert!(
            save_collection_environment(&collection, &stale_copy, &saved.snapshot)
                .unwrap_err()
                .contains("changed on disk")
        );
        let mut duplicate = first.clone();
        duplicate
            .variables
            .push(NameValue::new("host", "again.local"));
        assert!(
            save_collection_environment(&collection, &duplicate, &current_snapshot)
                .unwrap_err()
                .contains("duplicated")
        );

        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn missing_environment_directory_is_empty_for_existing_collections() {
        let parent = collection_path("empty");
        let collection = parent.join("demo.pfox");
        fs::create_dir_all(&collection).unwrap();
        fs::write(
            collection.join("collection.json"),
            r#"{"kind":"collection","id":"demo","name":"Demo","requests":[]}"#,
        )
        .unwrap();

        assert!(
            list_collection_environments(&collection)
                .unwrap()
                .is_empty()
        );
        assert!(!collection.join("environments").exists());
        fs::remove_dir_all(parent).unwrap();
    }
}
