use crate::workspace::atomic_write_json;
use serde_json::{Map, Value};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RequestFileReference {
    Runtime { id: String },
    CollectionAsset { path: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedRequestFile {
    pub path: PathBuf,
    pub file_name: String,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MultipartField {
    pub name: String,
    pub enabled: bool,
    pub value: MultipartFieldValue,
    pub headers: Vec<crate::NameValue>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MultipartFieldValue {
    Text(String),
    File {
        reference: RequestFileReference,
        content_type: Option<String>,
    },
}

pub fn register_local_request_file(
    workspace_root: impl AsRef<Path>,
    source: impl AsRef<Path>,
) -> Result<RequestFileReference, String> {
    let _write_lock = crate::storage_lock::workspace_write_lock(workspace_root.as_ref())?;
    let source = source.as_ref();
    if !source.is_file() {
        return Err(format!("request file does not exist: {}", source.display()));
    }
    let source =
        fs::canonicalize(source).map_err(|error| format!("{}: {error}", source.display()))?;
    let runtime = workspace_root.as_ref().join("runtime");
    crate::history::ensure_runtime_gitignore(workspace_root.as_ref())?;
    let store_path = runtime.join("request-file-references.json");
    let mut store = read_store(&store_path)?;
    let source_text = source.to_string_lossy().to_string();
    if let Some(id) = store
        .iter()
        .find_map(|(id, value)| (value.as_str() == Some(source_text.as_str())).then(|| id.clone()))
    {
        return Ok(RequestFileReference::Runtime { id });
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    store.insert(id.clone(), Value::String(source_text));
    atomic_write_json(&store_path, &Value::Object(store))?;
    Ok(RequestFileReference::Runtime { id })
}

pub fn copy_request_file_to_collection(
    workspace_root: impl AsRef<Path>,
    collection_path: impl AsRef<Path>,
    request_id: &str,
    reference: &RequestFileReference,
) -> Result<RequestFileReference, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    validate_request_id(request_id)?;
    let source = resolve_request_file(&workspace_root, &collection_path, reference)?;
    let file_name = safe_file_name(&source.file_name);
    let collection = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let assets = collection.join("request-files");
    let directory = assets.join(request_id);
    for path in [&assets, &directory] {
        crate::storage_lock::check_target_case(path)?;
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "asset directory is not a regular directory: {}",
                    path.display()
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(path).map_err(|error| format!("{}: {error}", path.display()))?;
            }
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
    let mut destination = directory.join(&file_name);
    let mut suffix = 2_u32;
    while destination.exists() {
        let path = Path::new(&file_name);
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("file");
        let extension = path.extension().and_then(|value| value.to_str());
        let name = match extension {
            Some(extension) => format!("{stem}-{suffix}.{extension}"),
            None => format!("{stem}-{suffix}"),
        };
        destination = directory.join(name);
        suffix = suffix
            .checked_add(1)
            .ok_or("too many files with the same name")?;
    }
    crate::storage_lock::check_target_case(&destination)?;
    let temp = directory.join(format!(
        ".pocketfox-copy-{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| e.to_string())?;
    let copied: Result<(), String> = (|| {
        let mut input = fs::File::open(&source.path).map_err(|e| e.to_string())?;
        std::io::copy(&mut input, &mut output).map_err(|e| e.to_string())?;
        output.sync_all().map_err(|e| e.to_string())?;
        fs::hard_link(&temp, &destination)
            .map_err(|e| format!("{}: {e}", destination.display()))?;
        #[cfg(unix)]
        let _ = fs::File::open(&directory).and_then(|dir| dir.sync_all());
        Ok(())
    })();
    let _ = fs::remove_file(&temp);
    copied?;
    let relative = destination
        .strip_prefix(&collection)
        .map_err(|error| error.to_string())?;
    Ok(RequestFileReference::CollectionAsset {
        path: relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
    })
}

pub fn resolve_request_file(
    workspace_root: impl AsRef<Path>,
    collection_path: impl AsRef<Path>,
    reference: &RequestFileReference,
) -> Result<ResolvedRequestFile, String> {
    let path = match reference {
        RequestFileReference::Runtime { id } => {
            if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err("invalid local request file reference".into());
            }
            let store = read_store(
                &workspace_root
                    .as_ref()
                    .join("runtime/request-file-references.json"),
            )?;
            let source = store
                .get(id)
                .and_then(Value::as_str)
                .ok_or_else(|| "local request file reference is missing".to_string())?;
            PathBuf::from(source)
        }
        RequestFileReference::CollectionAsset { path } => {
            let relative = Path::new(path);
            let mut components = relative.components();
            if !matches!(components.next(), Some(Component::Normal(part)) if part == "request-files")
                || components
                    .clone()
                    .any(|part| !matches!(part, Component::Normal(_)))
            {
                return Err("invalid collection request file path".into());
            }
            crate::storage_lock::check_relative_case(collection_path.as_ref(), relative)?;
            collection_path.as_ref().join(relative)
        }
    };
    if !path.is_file() {
        return Err(format!("request file is unavailable: {}", path.display()));
    }
    if matches!(reference, RequestFileReference::CollectionAsset { .. }) {
        let collection_assets = collection_path.as_ref().join("request-files");
        let resolved =
            fs::canonicalize(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let assets_root = fs::canonicalize(&collection_assets)
            .map_err(|error| format!("{}: {error}", collection_assets.display()))?;
        if !resolved.starts_with(&assets_root) {
            return Err("collection request file resolves outside request-files".into());
        }
        let file_name = resolved
            .file_name()
            .ok_or("request file has no filename")?
            .to_owned();
        let size_bytes = fs::metadata(&resolved)
            .map_err(|error| format!("{}: {error}", resolved.display()))?
            .len();
        return Ok(ResolvedRequestFile {
            path: resolved,
            file_name: file_name.to_string_lossy().to_string(),
            size_bytes,
        });
    }
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or("request file name is not valid UTF-8")?
        .to_string();
    let size_bytes = fs::metadata(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .len();
    Ok(ResolvedRequestFile {
        path,
        file_name,
        size_bytes,
    })
}

fn validate_request_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err("request ID must contain only lowercase letters, digits, and hyphens".into());
    }
    Ok(())
}

fn read_store(path: &Path) -> Result<Map<String, Value>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => {
            return Err(format!(
                "request file store is not a regular file: {}",
                path.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    }
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    value
        .as_object()
        .cloned()
        .ok_or_else(|| format!("invalid request file runtime store: {}", path.display()))
}

pub(crate) fn safe_file_name(name: &str) -> String {
    let name = Path::new(name)
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("file");
    let sanitized: String = name
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                )
            {
                '_'
            } else {
                character
            }
        })
        .collect();
    let sanitized = sanitized.trim_end_matches([' ', '.']);
    if sanitized.is_empty() {
        "file".into()
    } else if crate::workspace::is_windows_reserved_stem(sanitized) {
        format!("file-{sanitized}")
    } else {
        sanitized.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RequestFileReference, copy_request_file_to_collection, register_local_request_file,
        resolve_request_file,
    };
    use std::fs;

    #[test]
    fn stored_file_names_are_portable_to_windows() {
        assert_eq!(super::safe_file_name("CON.txt"), "file-CON.txt");
        assert_eq!(super::safe_file_name("report. "), "report");
        assert_eq!(super::safe_file_name("normal.json"), "normal.json");
        assert_eq!(super::safe_file_name("..."), "file");
    }

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("pocketfox-{label}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn registering_keeps_source_path_out_of_collection_and_ignores_runtime() {
        let root = temp_dir("file-ref");
        let collection = root.join("collection");
        let source = root.join("large.bin");
        fs::create_dir_all(&collection).unwrap();
        fs::write(&source, b"payload").unwrap();
        let reference = register_local_request_file(&root, &source).unwrap();
        let store = root.join("runtime/request-file-references.json");
        #[cfg(unix)]
        let inode = {
            use std::os::unix::fs::MetadataExt;
            fs::metadata(&store).unwrap().ino()
        };
        assert_eq!(
            register_local_request_file(&root, &source).unwrap(),
            reference
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(store).unwrap().ino(), inode);
        }
        let resolved = resolve_request_file(&root, &collection, &reference).unwrap();
        assert_eq!(fs::read(resolved.path).unwrap(), b"payload");
        assert_eq!(resolved.size_bytes, 7);
        assert_eq!(
            fs::read_to_string(root.join("runtime/.gitignore")).unwrap(),
            "*\n!.gitignore\n"
        );
        assert!(!collection.join("request.json").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_explicit_copy_creates_collection_asset_and_never_overwrites() {
        let root = temp_dir("file-copy");
        let collection = root.join("collection");
        let source = root.join("image.png");
        fs::create_dir_all(&collection).unwrap();
        fs::write(&source, b"original").unwrap();
        let reference = register_local_request_file(&root, &source).unwrap();
        let copied =
            copy_request_file_to_collection(&root, &collection, "req-1", &reference).unwrap();
        assert!(
            matches!(&copied, RequestFileReference::CollectionAsset { path } if path == "request-files/req-1/image.png")
        );
        let second =
            copy_request_file_to_collection(&root, &collection, "req-1", &reference).unwrap();
        assert!(
            matches!(second, RequestFileReference::CollectionAsset { ref path } if path.ends_with("image-2.png"))
        );
        assert_eq!(
            fs::read(collection.join("request-files/req-1/image.png")).unwrap(),
            b"original"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn collection_reference_cannot_escape_collection() {
        let root = temp_dir("file-path");
        let collection = root.join("collection");
        fs::create_dir_all(&collection).unwrap();
        let reference = RequestFileReference::CollectionAsset {
            path: "request-files/../../secret".into(),
        };
        assert!(resolve_request_file(&root, &collection, &reference).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn copying_does_not_follow_asset_directory_symlinks() {
        let root = temp_dir("file-copy-symlink");
        let collection = root.join("collection");
        let outside = root.join("outside");
        fs::create_dir_all(&collection).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let source = root.join("source.bin");
        fs::write(&source, b"data").unwrap();
        let reference = register_local_request_file(&root, &source).unwrap();
        std::os::unix::fs::symlink(&outside, collection.join("request-files")).unwrap();
        assert!(copy_request_file_to_collection(&root, &collection, "req", &reference).is_err());
        assert!(fs::read_dir(outside).unwrap().next().is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
