use pocketfox_core::{HttpHeader, ResponseBody, suggested_response_filename};
use std::{
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) fn save_response(
    body: &ResponseBody,
    headers: &[HttpHeader],
) -> Result<Option<PathBuf>, String> {
    let mut dialog = rfd::FileDialog::new();
    dialog = dialog.set_file_name(
        suggested_response_filename(headers)
            .as_deref()
            .unwrap_or("response.bin"),
    );
    save_response_to_path(body, dialog.save_file())
}

fn save_response_to_path(
    body: &ResponseBody,
    path: Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    let Some(path) = path else {
        return Ok(None);
    };

    write_response_file(&path, body)
        .map(|()| Some(path.clone()))
        .map_err(|error| format!("Could not save response to {}: {error}", path.display()))
}

pub(super) fn open_response_file(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = Command::new("explorer.exe");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");

    command.arg(path).spawn().map(|_| ())
}

fn write_response_file(path: &Path, body: &ResponseBody) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Err(error) = body.write_to(&mut file) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{save_response_to_path, write_response_file};
    use pocketfox_core::ResponseBody;
    use std::{fs, path::PathBuf, time::SystemTime};

    fn temporary_path(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("pocketfox-response-{nonce}-{name}"))
    }

    #[test]
    fn raw_response_bytes_are_saved_without_overwriting_existing_files() {
        let path = temporary_path("body.bin");
        let body = [0, 255, 13, 10, 65];

        write_response_file(&path, &ResponseBody::from(body.to_vec())).unwrap();
        assert_eq!(fs::read(&path).unwrap(), body);

        let error =
            write_response_file(&path, &ResponseBody::from(b"replacement".to_vec())).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), body);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn dismissing_the_save_dialog_does_not_write_a_response() {
        let result = save_response_to_path(&ResponseBody::from(b"response".to_vec()), None);
        assert!(result.unwrap().is_none());
    }
}
