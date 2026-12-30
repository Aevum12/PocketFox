use crate::workspace::{self, WorkspaceSummary};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const INDEX_VERSION: u32 = 2;
const MAX_INDEX_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct SearchIndexSnapshot {
    version: u32,
    fingerprint: String,
    pub(super) entities: Vec<SearchIndexEntity>,
    pub(super) warnings: Vec<String>,
}

impl SearchIndexSnapshot {
    pub(super) fn new(
        fingerprint: String,
        entities: Vec<SearchIndexEntity>,
        warnings: Vec<String>,
    ) -> Self {
        Self {
            version: INDEX_VERSION,
            fingerprint,
            entities,
            warnings,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct SearchIndexEntity {
    pub(super) entity_type: SearchIndexEntityType,
    pub(super) collection_id: Option<String>,
    pub(super) id: String,
    pub(super) owner_request_id: Option<String>,
    pub(super) name: String,
    pub(super) path: PathBuf,
    pub(super) fields: Vec<SearchIndexField>,
    pub(super) method: Option<String>,
    pub(super) protocol: Option<String>,
    pub(super) tags: Vec<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SearchIndexEntityType {
    Collection,
    Folder,
    Request,
    Environment,
    ResponseExample,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct SearchIndexField {
    pub(super) name: String,
    pub(super) value: String,
}

pub(super) fn fingerprint(workspace: &WorkspaceSummary) -> Result<String, String> {
    let mut digest = Sha256::new();
    digest.update(workspace.root.to_string_lossy().as_bytes());
    let mut source_paths = vec![
        workspace.root.join("workspace.json"),
        workspace.root.join("collections.json"),
    ];
    let mut git_roots = vec![workspace.root.as_path()];
    for collection in &workspace.collections {
        source_paths.push(collection.path.join("collection.json"));
        collect_json_source_paths(&collection.path, &mut source_paths)?;
        git_roots.push(collection.path.as_path());
    }
    source_paths.sort();
    source_paths.dedup();
    for path in source_paths {
        add_file_fingerprint(&mut digest, &path)?;
    }
    for root in git_roots {
        if let Some(revision) = git_head_identity(root) {
            digest.update(b"git-head\0");
            digest.update(root.to_string_lossy().as_bytes());
            digest.update(b"\0");
            digest.update(revision.as_bytes());
        }
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn collect_json_source_paths(root: &Path, paths: &mut Vec<PathBuf>) -> Result<(), String> {
    match fs::symlink_metadata(root) {
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", root.display())),
    }
    let mut entries = fs::read_dir(root)
        .map_err(|error| format!("{}: {error}", root.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("{}: {error}", root.display()))?;
    entries.sort();
    for path in entries {
        let metadata =
            fs::symlink_metadata(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        if metadata.file_type().is_symlink() {
            digest_link_target(&path, paths)?;
        } else if metadata.is_dir() {
            collect_json_source_paths(&path, paths)?;
        } else if metadata.is_file() && path.extension().is_some_and(|ext| ext == "json") {
            paths.push(path);
        }
    }
    Ok(())
}

fn digest_link_target(path: &Path, paths: &mut Vec<PathBuf>) -> Result<(), String> {
    let Ok(target) = fs::canonicalize(path) else {
        return Ok(());
    };
    let Ok(metadata) = fs::metadata(&target) else {
        return Ok(());
    };
    if metadata.is_file() && target.extension().is_some_and(|ext| ext == "json") {
        paths.push(target);
    }
    Ok(())
}

fn add_file_fingerprint(digest: &mut Sha256, path: &Path) -> Result<(), String> {
    digest.update(b"source\0");
    digest.update(path.to_string_lossy().as_bytes());
    digest.update(b"\0");
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            digest.update(b"symlink\0");
            if let Ok(target) = fs::read_link(path) {
                digest.update(target.to_string_lossy().as_bytes());
            }
            Ok(())
        }
        Ok(metadata) if metadata.is_file() => {
            let mut file =
                fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
            let mut file_digest = Sha256::new();
            let mut buffer = [0; 64 * 1024];
            loop {
                let bytes_read = file
                    .read(&mut buffer)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                if bytes_read == 0 {
                    break;
                }
                file_digest.update(&buffer[..bytes_read]);
            }
            digest.update(file_digest.finalize());
            Ok(())
        }
        Ok(metadata) if metadata.is_dir() => {
            digest.update(b"directory\0");
            Ok(())
        }
        Ok(_) => {
            digest.update(b"other\0");
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            digest.update(b"missing\0");
            Ok(())
        }
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn git_head_identity(path: &Path) -> Option<String> {
    let git_entry = path
        .ancestors()
        .map(|ancestor| ancestor.join(".git"))
        .find(|candidate| candidate.exists())?;
    let git_dir = if git_entry.is_dir() {
        git_entry
    } else {
        let content = fs::read_to_string(&git_entry).ok()?;
        let value = content.trim().strip_prefix("gitdir:")?.trim();
        let directory = PathBuf::from(value);
        if directory.is_absolute() {
            directory
        } else {
            git_entry.parent()?.join(directory)
        }
    };
    let git_dir = fs::canonicalize(git_dir).ok()?;
    let head = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    if let Some(reference) = head.strip_prefix("ref: ") {
        let loose_ref = git_dir.join(reference);
        if let Ok(value) = fs::read_to_string(loose_ref) {
            return Some(format!("{reference}:{}", value.trim()));
        }
        let common_dir = fs::read_to_string(git_dir.join("commondir"))
            .ok()
            .map(|value| {
                let path = PathBuf::from(value.trim());
                if path.is_absolute() {
                    path
                } else {
                    git_dir.join(path)
                }
            })
            .unwrap_or_else(|| git_dir.clone());
        let packed = fs::read_to_string(common_dir.join("packed-refs")).ok()?;
        let revision = packed.lines().find_map(|line| {
            let (revision, name) = line.split_once(' ')?;
            (name == reference).then_some(revision)
        })?;
        Some(format!("{reference}:{revision}"))
    } else {
        Some(head.to_owned())
    }
}

pub(super) fn load(
    workspace_root: &Path,
    fingerprint: &str,
) -> Result<Option<SearchIndexSnapshot>, String> {
    let path = index_path(workspace_root);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_file() => metadata,
        Ok(_) => {
            return Err(format!(
                "search index is not a regular file: {}",
                path.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    if metadata.len() > MAX_INDEX_BYTES {
        fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        return Ok(None);
    }
    let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let Ok(index) = serde_json::from_slice::<SearchIndexSnapshot>(&bytes) else {
        return Ok(None);
    };
    if index.version != INDEX_VERSION || index.fingerprint != fingerprint {
        return Ok(None);
    }
    Ok(Some(index))
}

pub(super) fn save(workspace_root: &Path, index: &SearchIndexSnapshot) -> Result<(), String> {
    let value = serde_json::to_value(index).map_err(|error| error.to_string())?;
    // The cache is optional. Never write an index that load() would reject.
    if serde_json::to_vec_pretty(&value)
        .map_err(|e| e.to_string())?
        .len() as u64
        + 1
        > MAX_INDEX_BYTES
    {
        return Ok(());
    }
    crate::history::ensure_runtime_gitignore(workspace_root)?;
    workspace::atomic_write_json(&index_path(workspace_root), &value)
}

fn index_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join("runtime/search-index-v2.json")
}

#[cfg(test)]
mod tests {
    use super::workspace;
    use super::{SearchIndexEntity, SearchIndexEntityType, SearchIndexField, SearchIndexSnapshot};
    use crate::workspace::open_or_create_workspace;
    use sha2::{Digest, Sha256};
    use std::{fs, time::SystemTime};

    fn fixture() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-search-index-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        open_or_create_workspace(&root).unwrap();
        root
    }

    #[test]
    fn stored_index_contains_only_explicit_metadata_fields() {
        let entity = SearchIndexEntity {
            entity_type: SearchIndexEntityType::Request,
            collection_id: Some("demo".into()),
            id: "health".into(),
            owner_request_id: None,
            name: "Health".into(),
            path: "requests/health.json".into(),
            fields: vec![SearchIndexField {
                name: "name".into(),
                value: "Health".into(),
            }],
            method: Some("GET".into()),
            protocol: Some("https".into()),
            tags: vec!["safe-tag".into()],
        };
        let json = serde_json::to_string(&entity).unwrap();
        assert!(json.contains("safe-tag"));
        assert!(!json.contains("authorization"));
        assert!(!json.contains("script"));
    }

    #[test]
    fn cache_file_is_stored_inside_ignored_runtime_and_rejects_corrupt_content() {
        let root = fixture();
        let index = SearchIndexSnapshot::new("fingerprint".into(), Vec::new(), Vec::new());
        super::save(&root, &index).unwrap();
        let cache = root.join("runtime/search-index-v2.json");
        let ignore = fs::read_to_string(root.join("runtime/.gitignore")).unwrap();
        assert!(ignore.lines().any(|line| line.trim() == "*"));
        assert!(super::load(&root, "fingerprint").unwrap().is_some());
        fs::write(&cache, b"not json").unwrap();
        assert!(super::load(&root, "fingerprint").unwrap().is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cache_load_rejects_a_different_source_fingerprint() {
        let root = fixture();
        let index = SearchIndexSnapshot::new("old".into(), Vec::new(), Vec::new());
        super::save(&root, &index).unwrap();
        assert!(super::load(&root, "new").unwrap().is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn source_fingerprint_changes_when_git_head_changes() {
        let root = fixture();
        let git = root.join(".git");
        fs::create_dir_all(git.join("refs/heads")).unwrap();
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(git.join("refs/heads/main"), "revision-one\n").unwrap();
        let workspace = workspace::open_workspace(&root).unwrap();
        let first = super::fingerprint(&workspace).unwrap();
        fs::write(git.join("refs/heads/main"), "revision-two\n").unwrap();
        let second = super::fingerprint(&workspace).unwrap();
        assert_ne!(first, second);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn streamed_file_fingerprint_matches_sha256_of_file_contents() {
        let root = fixture();
        let path = root.join("large-source.json");
        let contents = vec![b'x'; 256 * 1024];
        fs::write(&path, &contents).unwrap();

        let mut actual = Sha256::new();
        super::add_file_fingerprint(&mut actual, &path).unwrap();
        let mut expected = Sha256::new();
        expected.update(b"source\0");
        expected.update(path.to_string_lossy().as_bytes());
        expected.update(b"\0");
        expected.update(Sha256::digest(&contents));

        assert_eq!(actual.finalize(), expected.finalize());
        let _ = fs::remove_dir_all(root);
    }
}
