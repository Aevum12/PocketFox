use crate::{HttpRequest, MultipartRequestPartValue, RequestFileReference};
use serde::Serialize;
use serde_json::{Value, json};
use std::{fs, path::Path};

const POLICY_FILE: &str = "runtime/asset-warning-policy.json";
const DEFAULT_THRESHOLD_MIB: u64 = 10;
const MIB: u64 = 1024 * 1024;
const GITHUB_WARNING_BYTES: u64 = 50 * MIB;
const GITHUB_BLOCK_BYTES: u64 = 100 * MIB;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct AssetWarningPolicy {
    pub threshold_mib: u64,
}

impl Default for AssetWarningPolicy {
    fn default() -> Self {
        Self {
            threshold_mib: DEFAULT_THRESHOLD_MIB,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct RequestFileWarning {
    pub request_id: Option<String>,
    pub request_name: Option<String>,
    pub field_name: Option<String>,
    pub reference_path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub threshold_mib: u64,
    pub exceeds_github_warning: bool,
    pub exceeds_github_limit: bool,
}

impl RequestFileWarning {
    pub fn message(&self) -> String {
        let request = self
            .request_name
            .as_deref()
            .or(self.request_id.as_deref())
            .unwrap_or("request");
        let field = self
            .field_name
            .as_deref()
            .map(|name| format!(" in field `{name}`"))
            .unwrap_or_default();
        let github_note = if self.exceeds_github_limit {
            " GitHub blocks regular Git files over 100 MiB; use Git LFS or keep this file local."
        } else if self.exceeds_github_warning {
            " GitHub warns about regular Git files over 50 MiB."
        } else {
            " GitHub warns about regular Git files over 50 MiB and blocks files over 100 MiB."
        };
        format!(
            "Large file for request `{request}`{field}: `{}` is {} bytes (workspace warning threshold: {} MiB).{github_note}",
            self.reference_path, self.size_bytes, self.threshold_mib
        )
    }
}

pub fn asset_warning_policy(
    workspace_root: impl AsRef<Path>,
) -> Result<AssetWarningPolicy, String> {
    let path = workspace_root.as_ref().join(POLICY_FILE);
    let contents = match fs::read(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AssetWarningPolicy::default());
        }
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let value: Value = serde_json::from_slice(&contents)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if value.get("kind").and_then(Value::as_str) != Some("asset_warning_policy") {
        return Err(format!("{} has an unsupported kind", path.display()));
    }
    if value.get("schema_version").and_then(Value::as_u64) != Some(1) {
        return Err(format!(
            "{} has an unsupported schema_version",
            path.display()
        ));
    }
    let threshold_mib = value
        .get("threshold_mib")
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("{} is missing a valid threshold_mib", path.display()))?;
    Ok(AssetWarningPolicy { threshold_mib })
}

pub fn set_asset_warning_threshold(
    workspace_root: impl AsRef<Path>,
    threshold_mib: u64,
) -> Result<AssetWarningPolicy, String> {
    let workspace_root = workspace_root.as_ref();
    crate::history::ensure_runtime_gitignore(workspace_root)?;
    let policy = AssetWarningPolicy { threshold_mib };
    let path = workspace_root.join(POLICY_FILE);
    crate::workspace::atomic_write_json(
        &path,
        &json!({
            "kind": "asset_warning_policy",
            "schema_version": 1,
            "threshold_mib": policy.threshold_mib,
        }),
    )?;
    Ok(policy)
}

pub fn request_file_warnings(
    workspace_root: impl AsRef<Path>,
    request: &HttpRequest,
    request_id: Option<&str>,
    request_name: Option<&str>,
) -> Result<Vec<RequestFileWarning>, String> {
    let policy = asset_warning_policy(workspace_root)?;
    if policy.threshold_mib == 0 {
        return Ok(Vec::new());
    }
    let threshold_bytes = policy.threshold_mib.saturating_mul(MIB);
    let context = WarningContext {
        threshold_bytes,
        threshold_mib: policy.threshold_mib,
        request_id,
        request_name,
    };
    let mut warnings = Vec::new();
    if let Some(file) = &request.file_body {
        push_warning(&mut warnings, &file.path, file.size_bytes, None, &context);
    }
    if let Some(multipart) = &request.multipart {
        for part in &multipart.parts {
            if let MultipartRequestPartValue::File { path, .. } = &part.value {
                let size_bytes = fs::metadata(path)
                    .map_err(|error| format!("{}: {error}", path.display()))?
                    .len();
                push_warning(&mut warnings, path, size_bytes, Some(&part.name), &context);
            }
        }
    }
    Ok(warnings)
}

pub fn request_file_reference_warning(
    workspace_root: impl AsRef<Path>,
    collection_path: impl AsRef<Path>,
    reference: &RequestFileReference,
    request_id: Option<&str>,
    request_name: Option<&str>,
    field_name: Option<&str>,
) -> Result<Option<RequestFileWarning>, String> {
    let policy = asset_warning_policy(&workspace_root)?;
    if policy.threshold_mib == 0 {
        return Ok(None);
    }
    let file = crate::resolve_request_file(workspace_root, collection_path, reference)?;
    let mut warnings = Vec::new();
    push_warning(
        &mut warnings,
        &file.path,
        file.size_bytes,
        field_name,
        &WarningContext {
            threshold_bytes: policy.threshold_mib.saturating_mul(MIB),
            threshold_mib: policy.threshold_mib,
            request_id,
            request_name,
        },
    );
    Ok(warnings.pop())
}

pub fn response_example_size_warning(
    workspace_root: impl AsRef<Path>,
    request_id: &str,
    request_name: &str,
    body_size_bytes: u64,
) -> Result<Option<String>, String> {
    let policy = asset_warning_policy(workspace_root)?;
    if policy.threshold_mib == 0 || body_size_bytes < policy.threshold_mib.saturating_mul(MIB) {
        return Ok(None);
    }
    let github_note = if body_size_bytes > GITHUB_BLOCK_BYTES {
        " GitHub blocks regular Git files over 100 MiB; use Git LFS or keep this example local."
    } else if body_size_bytes > GITHUB_WARNING_BYTES {
        " GitHub warns about regular Git files over 50 MiB."
    } else {
        " GitHub warns about regular Git files over 50 MiB and blocks files over 100 MiB."
    };
    Ok(Some(format!(
        "Large response example for request `{request_name}` ({request_id}) will store a {body_size_bytes}-byte body under `examples/{request_id}/` (workspace warning threshold: {} MiB).{github_note}",
        policy.threshold_mib
    )))
}

struct WarningContext<'a> {
    threshold_bytes: u64,
    threshold_mib: u64,
    request_id: Option<&'a str>,
    request_name: Option<&'a str>,
}

fn push_warning(
    warnings: &mut Vec<RequestFileWarning>,
    path: &Path,
    size_bytes: u64,
    field_name: Option<&str>,
    context: &WarningContext<'_>,
) {
    if size_bytes < context.threshold_bytes {
        return;
    }
    warnings.push(RequestFileWarning {
        request_id: context.request_id.map(str::to_owned),
        request_name: context.request_name.map(str::to_owned),
        field_name: field_name.map(str::to_owned),
        reference_path: path.display().to_string(),
        file_name: path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("file")
            .to_owned(),
        size_bytes,
        threshold_mib: context.threshold_mib,
        exceeds_github_warning: size_bytes > GITHUB_WARNING_BYTES,
        exceeds_github_limit: size_bytes > GITHUB_BLOCK_BYTES,
    });
}

#[cfg(test)]
mod tests {
    use super::{
        AssetWarningPolicy, asset_warning_policy, request_file_warnings,
        set_asset_warning_threshold,
    };
    use crate::{
        HttpMethod, HttpRequest, MultipartRequest, MultipartRequestPart, MultipartRequestPartValue,
    };
    use std::fs;

    fn temp_workspace() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("pocketfox-asset-policy-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn missing_policy_uses_ten_mib_and_stores_custom_threshold_in_ignored_runtime() {
        let root = temp_workspace();
        fs::create_dir_all(&root).unwrap();
        assert_eq!(
            asset_warning_policy(&root).unwrap(),
            AssetWarningPolicy::default()
        );
        assert_eq!(AssetWarningPolicy::default().threshold_mib, 10);

        set_asset_warning_threshold(&root, 25).unwrap();

        assert_eq!(asset_warning_policy(&root).unwrap().threshold_mib, 25);
        assert!(root.join("runtime/.gitignore").exists());
        assert!(root.join("runtime/asset-warning-policy.json").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn warnings_include_request_and_path_and_report_github_size_boundaries() {
        let root = temp_workspace();
        fs::create_dir_all(&root).unwrap();
        set_asset_warning_threshold(&root, 10).unwrap();
        let file = root.join("large.bin");
        let size = 101 * 1024 * 1024;
        let data = fs::File::create(&file).unwrap();
        data.set_len(size).unwrap();
        let mut request = HttpRequest::new(HttpMethod::Post, "https://example.test/upload");
        request.multipart = Some(MultipartRequest {
            parts: vec![MultipartRequestPart {
                name: "payload".into(),
                value: MultipartRequestPartValue::File {
                    path: file.clone(),
                    file_name: "large.bin".into(),
                    content_type: None,
                },
                headers: Vec::new(),
            }],
        });

        let warnings =
            request_file_warnings(&root, &request, Some("req-1"), Some("Upload")).unwrap();

        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].request_id.as_deref(), Some("req-1"));
        assert_eq!(warnings[0].request_name.as_deref(), Some("Upload"));
        assert_eq!(warnings[0].field_name.as_deref(), Some("payload"));
        assert_eq!(warnings[0].reference_path, file.display().to_string());
        assert!(warnings[0].exceeds_github_warning);
        assert!(warnings[0].exceeds_github_limit);
        assert!(warnings[0].message().contains("GitHub blocks"));
        let json = serde_json::to_value(&warnings).unwrap();
        assert_eq!(json[0]["file_name"], "large.bin");
        assert_eq!(json[0]["threshold_mib"], 10);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn zero_threshold_disables_warnings() {
        let root = temp_workspace();
        fs::create_dir_all(&root).unwrap();
        set_asset_warning_threshold(&root, 0).unwrap();
        let request = HttpRequest::new(HttpMethod::Get, "https://example.test/");
        assert!(
            request_file_warnings(&root, &request, None, None)
                .unwrap()
                .is_empty()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explicit_collection_copy_warning_uses_the_exact_configured_threshold() {
        use super::request_file_reference_warning;
        use crate::register_local_request_file;

        let root = temp_workspace();
        let collection = root.join("collections/test");
        fs::create_dir_all(&collection).unwrap();
        let file = root.join("upload.bin");
        fs::File::create(&file)
            .unwrap()
            .set_len(10 * 1024 * 1024)
            .unwrap();
        let reference = register_local_request_file(&root, &file).unwrap();

        let warning = request_file_reference_warning(
            &root,
            &collection,
            &reference,
            Some("req-1"),
            Some("Upload"),
            Some("payload"),
        )
        .unwrap()
        .unwrap();

        assert_eq!(warning.size_bytes, 10 * 1024 * 1024);
        assert_eq!(warning.threshold_mib, 10);
        assert_eq!(warning.request_name.as_deref(), Some("Upload"));
        assert_eq!(warning.field_name.as_deref(), Some("payload"));
        assert_eq!(
            warning.reference_path,
            fs::canonicalize(&file).unwrap().display().to_string()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn response_example_size_warning_uses_the_workspace_policy() {
        let root = temp_workspace();
        fs::create_dir_all(&root).unwrap();
        let warning =
            super::response_example_size_warning(&root, "req-1", "Download", 10 * 1024 * 1024)
                .unwrap()
                .unwrap();
        assert!(warning.contains("Download"));
        assert!(warning.contains("req-1"));
        assert!(warning.contains("10485760-byte body"));
        assert!(warning.contains("10 MiB"));
        assert!(
            super::response_example_size_warning(&root, "req-1", "Download", 1)
                .unwrap()
                .is_none()
        );
        fs::remove_dir_all(root).unwrap();
    }
}
