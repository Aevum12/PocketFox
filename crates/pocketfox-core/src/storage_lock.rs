use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::Write,
    marker::PhantomData,
    path::{Path, PathBuf},
    rc::Rc,
};

pub(crate) fn check_directory_case(directory: &Path) -> Result<(), String> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", directory.display())),
    };
    let mut names = HashMap::<String, String>::new();
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let folded = name.to_lowercase();
        if let Some(previous) = names.insert(folded, name.clone())
            && previous != name
        {
            return Err(format!(
                "File name conflict in {}: `{previous}` and `{name}`. Rename one of them.",
                directory.display()
            ));
        }
    }
    Ok(())
}

pub(crate) fn check_target_case(path: &Path) -> Result<(), String> {
    let parent = path.parent().ok_or("target has no parent")?;
    let name = path
        .file_name()
        .ok_or("target has no name")?
        .to_string_lossy();
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", parent.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let existing = entry.file_name().to_string_lossy().into_owned();
        if existing.to_lowercase() == name.to_lowercase() && existing != name {
            return Err(format!(
                "File name conflict: {} and {}. Rename one of them.",
                entry.path().display(),
                path.display()
            ));
        }
    }
    Ok(())
}

pub(crate) fn check_relative_case(root: &Path, relative: &Path) -> Result<(), String> {
    let mut current = root.to_owned();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err("unsafe storage path".into());
        };
        current.push(name);
        check_target_case(&current)?;
    }
    Ok(())
}

const COLLECTION_LOCK: &str = ".pocketfox-write.lock";

thread_local! {
    static HELD: RefCell<HashMap<PathBuf, (File, usize)>> = RefCell::new(HashMap::new());
}

/// Held for the lifetime of a Desktop instance using this workspace.
pub struct DesktopInstanceLock {
    _file: File,
}

pub fn lock_desktop_workspace(root: impl AsRef<Path>) -> Result<DesktopInstanceLock, String> {
    let root = fs::canonicalize(root.as_ref()).map_err(|e| e.to_string())?;
    crate::history::ensure_runtime_gitignore(&root)?;
    let file = open_lock(&root.join("runtime/.desktop.lock"))?;
    file.try_lock().map_err(|e| {
        format!(
            "Another PocketFox Desktop is using this workspace ({}): {e}",
            root.display()
        )
    })?;
    cleanup_atomic_temps(&root.join("runtime"));
    if let Ok(workspace) = crate::open_workspace(&root) {
        for collection in workspace.collections {
            if collection.availability != crate::CollectionAvailability::Available {
                continue;
            }
            for directory in [
                collection.path.clone(),
                collection.path.join("requests"),
                collection.path.join("environments"),
            ] {
                if fs::symlink_metadata(&directory).is_ok_and(|m| m.file_type().is_dir()) {
                    cleanup_atomic_temps(&directory);
                }
            }
            cleanup_asset_temps(&collection.path);
        }
    }
    Ok(DesktopInstanceLock { _file: file })
}

fn cleanup_asset_temps(collection: &Path) {
    let assets = collection.join("request-files");
    if !fs::symlink_metadata(&assets).is_ok_and(|m| m.file_type().is_dir()) {
        return;
    }
    let Ok(directories) = fs::read_dir(assets) else {
        return;
    };
    let mut candidates = Vec::new();
    for directory in directories.flatten() {
        if !directory.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(files) = fs::read_dir(directory.path()) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|s| s.strip_prefix(".pocketfox-copy-"))
                .and_then(|s| s.strip_suffix(".tmp"))
            else {
                continue;
            };
            if id.len() == 32
                && uuid::Uuid::parse_str(id).is_ok_and(|id| id.get_version_num() == 4)
                && is_old_regular_file(&file.path())
            {
                candidates.push(file.path());
            }
        }
    }
    if candidates.is_empty() {
        return;
    }
    // A copy may be large and still in progress in another process.
    let Ok(_lock) = collection_write_lock(collection) else {
        return;
    };
    let Ok(manifest) = crate::workspace::read_json(&collection.join("collection.json")) else {
        return;
    };
    let Some(requests) = manifest
        .get("requests")
        .and_then(serde_json::Value::as_array)
    else {
        return;
    };
    let mut request_contents = Vec::new();
    for request in requests {
        let Some(id) = request.get("id").and_then(serde_json::Value::as_str) else {
            return;
        };
        let Ok(path) = crate::collection_request_source_path(collection, id) else {
            return;
        };
        let Ok(contents) = fs::read_to_string(path) else {
            return;
        };
        request_contents.push(contents);
    }
    for path in candidates {
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| request_contents.iter().any(|text| text.contains(name)))
        {
            continue;
        }
        if is_old_regular_file(&path) {
            let _ = fs::remove_file(path);
        }
    }
}

fn is_old_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.file_type().is_file())
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age >= std::time::Duration::from_secs(86400))
}

// Only remove files matching the names produced by atomic_write_json.
// A full day avoids interfering with writers that are still running.
pub(crate) fn cleanup_atomic_temps(directory: &Path) {
    use std::{
        sync::{Mutex, OnceLock},
        time::Duration,
    };
    static CHECKED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let Ok(directory) = fs::canonicalize(directory) else {
        return;
    };
    let Ok(mut checked) = CHECKED.get_or_init(Default::default).lock() else {
        return;
    };
    if checked.len() >= 1024 {
        checked.clear();
    }
    if !checked.insert(directory.clone()) {
        return;
    }
    drop(checked);
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().and_then(|s| s.strip_suffix(".tmp")) else {
            continue;
        };
        let mut parts = name.rsplitn(3, '.');
        let (Some(counter), Some(pid), Some(target)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if counter.parse::<u64>().is_err()
            || pid.parse::<u32>().is_err()
            || !target.starts_with('.')
            || !target.ends_with(".json")
        {
            continue;
        }
        let old = fs::symlink_metadata(entry.path())
            .ok()
            .filter(|m| m.file_type().is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= Duration::from_secs(86400));
        if old {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub(crate) struct WriteLock {
    key: PathBuf,
    // Reentrant ownership is local to the calling thread.
    _thread: PhantomData<Rc<()>>,
}

impl Drop for WriteLock {
    fn drop(&mut self) {
        HELD.with(|held| {
            let mut held = held.borrow_mut();
            if let Some((_, count)) = held.get_mut(&self.key) {
                *count -= 1;
                if *count == 0 {
                    held.remove(&self.key);
                }
            }
        });
    }
}

pub(crate) fn collection_write_lock(root: &Path) -> Result<WriteLock, String> {
    let root = fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let guard = acquire(root.join(COLLECTION_LOCK))?;
    ensure_collection_ignore(&root)?;
    Ok(guard)
}

pub(crate) fn workspace_write_lock(root: &Path) -> Result<WriteLock, String> {
    let root = fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    crate::history::ensure_runtime_gitignore(&root)?;
    acquire(root.join("runtime/.workspace-write.lock"))
}

fn acquire(key: PathBuf) -> Result<WriteLock, String> {
    HELD.with(|held| {
        let mut held = held.borrow_mut();
        if let Some((_, count)) = held.get_mut(&key) {
            *count += 1;
        } else {
            let file = open_lock(&key)?;
            file.try_lock().map_err(|e| {
                format!(
                    "Storage is being changed by another PocketFox process ({}): {e}",
                    key.display()
                )
            })?;
            held.insert(key.clone(), (file, 1));
        }
        Ok(WriteLock {
            key,
            _thread: PhantomData,
        })
    })
}

fn open_lock(path: &Path) -> Result<File, String> {
    check_target_case(path)?;
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => return Err(format!("lock is not a regular file: {}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("{}: {error}", path.display())),
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn ensure_collection_ignore(root: &Path) -> Result<(), String> {
    let path = root.join(".gitignore");
    if fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_file()) {
        return Err(format!(
            "ignore file is not a regular file: {}",
            path.display()
        ));
    }
    let current = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let rule = format!("/{COLLECTION_LOCK}");
    if current.lines().rev().find(|line| !line.trim().is_empty()) == Some(rule.as_str()) {
        return Ok(());
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !current.is_empty() && !current.ends_with('\n') {
        file.write_all(b"\n").map_err(|e| e.to_string())?;
    }
    writeln!(file, "{rule}").map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_lock_is_exclusive_until_dropped() {
        let root = tempfile::tempdir().unwrap();
        let first = lock_desktop_workspace(root.path()).unwrap();
        assert!(lock_desktop_workspace(root.path()).is_err());
        drop(first);
        assert!(lock_desktop_workspace(root.path()).is_ok());
    }

    #[test]
    fn collection_lock_is_reentrant_and_excludes_other_threads() {
        let root = tempfile::tempdir().unwrap();
        let first = collection_write_lock(root.path()).unwrap();
        let nested = collection_write_lock(root.path()).unwrap();
        let path = root.path().to_owned();
        assert!(
            std::thread::spawn(move || collection_write_lock(&path).is_err())
                .join()
                .unwrap()
        );
        drop(nested);
        drop(first);
        assert!(collection_write_lock(root.path()).is_ok());
    }

    #[test]
    fn competing_collection_edit_leaves_manifest_unchanged() {
        let root = tempfile::tempdir().unwrap();
        let collection = crate::create_collection(root.path(), "Concurrent").unwrap();
        let manifest = collection.path.join("collection.json");
        let before = fs::read(&manifest).unwrap();
        let lock = collection_write_lock(&collection.path).unwrap();
        let path = collection.path.clone();
        let error = std::thread::spawn(move || crate::create_collection_environment(path, "Test"))
            .join()
            .unwrap()
            .unwrap_err();
        assert!(error.contains("another PocketFox process"));
        assert_eq!(fs::read(&manifest).unwrap(), before);
        drop(lock);
        assert!(crate::create_collection_environment(&collection.path, "Test").is_ok());
    }

    #[test]
    fn target_case_conflict_is_reported() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("Example.json"), b"{}").unwrap();
        assert!(check_target_case(&root.path().join("example.json")).is_err());
        assert!(check_target_case(&root.path().join("Example.json")).is_ok());
    }

    #[test]
    fn cleanup_removes_only_old_owned_json_temps() {
        use std::time::{Duration, SystemTime};
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join(".request.json.123.4.tmp");
        let recent = root.path().join(".request.json.123.5.tmp");
        let unrelated = root.path().join(".notes.123.4.tmp");
        let directory = root.path().join(".other.json.123.4.tmp");
        for path in [&old, &recent, &unrelated] {
            fs::write(path, b"data").unwrap();
        }
        fs::create_dir(&directory).unwrap();
        let time = SystemTime::now() - Duration::from_secs(90_000);
        for path in [&old, &unrelated, &directory] {
            File::open(path)
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(time))
                .unwrap();
        }
        cleanup_atomic_temps(root.path());
        assert!(!old.exists());
        assert!(recent.exists() && unrelated.exists() && directory.is_dir());
    }

    #[test]
    fn startup_cleans_abandoned_asset_copies_but_respects_writers() {
        use std::time::{Duration, SystemTime};
        let root = tempfile::tempdir().unwrap();
        let collection = crate::create_collection(root.path(), "Assets").unwrap();
        let directory = collection.path.join("request-files/request");
        fs::create_dir_all(&directory).unwrap();
        let temp = directory.join(format!(
            ".pocketfox-copy-{}.tmp",
            uuid::Uuid::new_v4().simple()
        ));
        fs::write(&temp, b"partial").unwrap();
        File::open(&temp)
            .unwrap()
            .set_times(
                fs::FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(90_000)),
            )
            .unwrap();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();
        let path = collection.path.clone();
        let writer = std::thread::spawn(move || {
            let _lock = collection_write_lock(&path).unwrap();
            ready_tx.send(()).unwrap();
            stop_rx.recv().unwrap();
        });
        ready_rx.recv().unwrap();
        let desktop = lock_desktop_workspace(root.path()).unwrap();
        assert!(temp.exists());
        drop(desktop);
        stop_tx.send(()).unwrap();
        writer.join().unwrap();
        let _desktop = lock_desktop_workspace(root.path()).unwrap();
        assert!(!temp.exists());
    }

    #[test]
    fn collection_lock_excludes_another_process() {
        const ROOT: &str = "POCKETFOX_TEST_LOCK_ROOT";
        if let Some(root) = std::env::var_os(ROOT) {
            assert!(collection_write_lock(Path::new(&root)).is_err());
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let _lock = collection_write_lock(root.path()).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "storage_lock::tests::collection_lock_excludes_another_process",
            ])
            .env(ROOT, root.path())
            .status()
            .unwrap();
        assert!(status.success());
    }
}
