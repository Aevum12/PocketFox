use crate::{NameValue, workspace};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

/// Ordinary persisted values for one collection or workspace resolver scope.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedVariableValues {
    pub variables: Vec<NameValue>,
    /// Snapshot of the variables field, used to reject stale writes.
    pub snapshot: String,
}

/// Loads ordinary variables from a workspace manifest. Older manifests without the field are empty.
pub fn load_workspace_variable_values(
    workspace_root: impl AsRef<Path>,
) -> Result<SavedVariableValues, String> {
    load_values(&workspace_root.as_ref().join("workspace.json"), "workspace")
}

/// Saves workspace values only when the current variables field matches the supplied snapshot.
pub fn save_workspace_variable_values(
    workspace_root: impl AsRef<Path>,
    variables: &[NameValue],
    expected_snapshot: &str,
) -> Result<String, String> {
    let _write_lock = crate::storage_lock::workspace_write_lock(workspace_root.as_ref())?;
    save_values(
        &workspace_root.as_ref().join("workspace.json"),
        "workspace",
        variables,
        expected_snapshot,
    )
}

/// Loads ordinary variables from a collection manifest. Older manifests without the field are empty.
pub fn load_collection_variable_values(
    collection_root: impl AsRef<Path>,
) -> Result<SavedVariableValues, String> {
    load_values(
        &collection_root.as_ref().join("collection.json"),
        "collection",
    )
}

/// Saves collection values only when the current variables field matches the supplied snapshot.
pub fn save_collection_variable_values(
    collection_root: impl AsRef<Path>,
    variables: &[NameValue],
    expected_snapshot: &str,
) -> Result<String, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_root.as_ref())?;
    save_values(
        &collection_root.as_ref().join("collection.json"),
        "collection",
        variables,
        expected_snapshot,
    )
}

fn load_values(path: &Path, kind: &str) -> Result<SavedVariableValues, String> {
    let manifest = workspace::read_json(path)?;
    validate_manifest(&manifest, kind, path)?;
    let value = variables_value(&manifest, path)?;
    let variables = parse_variables(&value, path)?;
    Ok(SavedVariableValues {
        variables,
        snapshot: snapshot(&value)?,
    })
}

fn save_values(
    path: &Path,
    kind: &str,
    variables: &[NameValue],
    expected_snapshot: &str,
) -> Result<String, String> {
    validate_variables(variables)?;
    let mut manifest = workspace::read_json(path)?;
    validate_manifest(&manifest, kind, path)?;
    let current = variables_value(&manifest, path)?;
    let expected: Value = serde_json::from_str(expected_snapshot)
        .map_err(|error| format!("invalid {kind} variable snapshot: {error}"))?;
    if current != expected {
        return Err(format!(
            "{kind} variables changed on disk since they were opened"
        ));
    }
    let value = variable_values(variables);
    manifest["variables"] = value.clone();
    workspace::atomic_write_json(path, &manifest)?;
    snapshot(&value)
}

fn validate_manifest(manifest: &Value, kind: &str, path: &Path) -> Result<(), String> {
    if manifest.get("kind").and_then(Value::as_str) != Some(kind) {
        return Err(format!(
            "{} has an unsupported {kind} manifest",
            path.display()
        ));
    }
    if let Some(schema_version) = manifest.get("schema_version")
        && schema_version.as_u64() != Some(1)
    {
        return Err(format!(
            "{} has unsupported schema_version `{schema_version}`; expected 1",
            path.display()
        ));
    }
    Ok(())
}

fn variables_value(manifest: &Value, path: &Path) -> Result<Value, String> {
    match manifest.get("variables") {
        None => Ok(Value::Array(Vec::new())),
        Some(Value::Array(values)) => Ok(Value::Array(values.clone())),
        Some(_) => Err(format!("{} variables must be an array", path.display())),
    }
}

fn parse_variables(value: &Value, path: &Path) -> Result<Vec<NameValue>, String> {
    let fields = value
        .as_array()
        .ok_or_else(|| format!("{} variables must be an array", path.display()))?;
    let variables = fields
        .iter()
        .map(|field| {
            Ok(NameValue {
                name: required_string(field, "name", path)?,
                value: required_string(field, "value", path)?,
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
    validate_variables(&variables)?;
    Ok(variables)
}

fn required_string(value: &Value, field: &str, path: &Path) -> Result<String, String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            format!(
                "{} variable is missing string field `{field}`",
                path.display()
            )
        })
}

fn validate_variables(variables: &[NameValue]) -> Result<(), String> {
    let mut names = BTreeSet::new();
    for variable in variables {
        if variable.name.trim().is_empty() || variable.name != variable.name.trim() {
            return Err("variable names must not be empty or have surrounding whitespace".into());
        }
        if !names.insert(variable.name.as_str()) {
            return Err(format!("variable `{}` is duplicated", variable.name));
        }
    }
    Ok(())
}

fn variable_values(variables: &[NameValue]) -> Value {
    json!(
        variables
            .iter()
            .map(|variable| json!({
                "name": variable.name,
                "value": variable.value,
                "description": variable.description,
                "enabled": variable.enabled,
            }))
            .collect::<Vec<_>>()
    )
}

fn snapshot(value: &Value) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write_manifest(path: &Path, kind: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            path,
            serde_json::to_vec_pretty(&json!({
                "kind": kind,
                "schema_version": 1,
                "name": "Fixture",
                "unrelated": { "keep": true },
            }))
            .unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn collection_values_round_trip_and_preserve_other_manifest_fields() {
        let root = tempfile::tempdir().unwrap();
        let manifest_path = root.path().join("collection.json");
        write_manifest(&manifest_path, "collection");
        let loaded = load_collection_variable_values(root.path()).unwrap();
        let values = vec![NameValue {
            name: "apiUrl".into(),
            value: "https://test.invalid".into(),
            description: "non-secret default".into(),
            enabled: true,
        }];

        let next_snapshot =
            save_collection_variable_values(root.path(), &values, &loaded.snapshot).unwrap();
        let saved = load_collection_variable_values(root.path()).unwrap();
        let manifest: Value = workspace::read_json(&manifest_path).unwrap();

        assert_eq!(saved.variables, values);
        assert_eq!(saved.snapshot, next_snapshot);
        assert_eq!(manifest["unrelated"]["keep"], true);
    }

    #[test]
    fn workspace_values_round_trip_and_detect_stale_writes() {
        let root = tempfile::tempdir().unwrap();
        write_manifest(&root.path().join("workspace.json"), "workspace");
        let loaded = load_workspace_variable_values(root.path()).unwrap();
        let first = vec![NameValue::new("region", "west")];
        let current =
            save_workspace_variable_values(root.path(), &first, &loaded.snapshot).unwrap();
        assert_eq!(
            load_workspace_variable_values(root.path())
                .unwrap()
                .variables,
            first
        );

        let stale = save_workspace_variable_values(
            root.path(),
            &[NameValue::new("region", "east")],
            &loaded.snapshot,
        )
        .unwrap_err();
        assert!(stale.contains("changed on disk"));
        assert!(!current.is_empty());
    }

    #[test]
    fn variable_saves_reject_empty_and_duplicate_names() {
        let root = tempfile::tempdir().unwrap();
        write_manifest(&root.path().join("collection.json"), "collection");
        let loaded = load_collection_variable_values(root.path()).unwrap();
        let duplicate = [NameValue::new("host", "a"), NameValue::new("host", "b")];
        assert!(
            save_collection_variable_values(root.path(), &duplicate, &loaded.snapshot)
                .unwrap_err()
                .contains("duplicated")
        );
        assert!(
            save_collection_variable_values(
                root.path(),
                &[NameValue::new("  ", "value")],
                &loaded.snapshot,
            )
            .unwrap_err()
            .contains("must not be empty")
        );
    }
}
