use super::state::CollectionRunReportFormat;
use pocketfox_core::{
    RunReportPolicy, collection_data_run_html_report_with_policy,
    collection_data_run_json_report_with_policy, collection_data_run_jsonl_report_with_policy,
    collection_data_run_junit_report_with_policy,
    collection_environment_matrix_html_report_with_policy,
    collection_environment_matrix_json_report_with_policy,
    collection_environment_matrix_jsonl_report_with_policy,
    collection_environment_matrix_junit_report_with_policy, collection_run_html_report_with_policy,
    collection_run_json_report_with_policy, collection_run_jsonl_report_with_policy,
    collection_run_junit_report_with_policy,
};
use std::{fs::OpenOptions, io::Write, path::PathBuf};

pub(super) fn save_collection_run_report(
    result: &super::state::CollectionRunOutput,
    format: CollectionRunReportFormat,
    policy: &RunReportPolicy,
) -> Result<Option<PathBuf>, String> {
    policy.validate()?;
    let (extension, content) = match (result, format) {
        (super::state::CollectionRunOutput::Single(result), CollectionRunReportFormat::Json) => (
            "json",
            collection_run_json_report_with_policy(result, policy)?,
        ),
        (super::state::CollectionRunOutput::Single(result), CollectionRunReportFormat::Jsonl) => (
            "jsonl",
            collection_run_jsonl_report_with_policy(result, policy)?,
        ),
        (super::state::CollectionRunOutput::Single(result), CollectionRunReportFormat::Junit) => (
            "xml",
            collection_run_junit_report_with_policy(result, policy)?,
        ),
        (super::state::CollectionRunOutput::Single(result), CollectionRunReportFormat::Html) => (
            "html",
            collection_run_html_report_with_policy(result, policy)?,
        ),
        (super::state::CollectionRunOutput::Data(result), CollectionRunReportFormat::Json) => (
            "json",
            collection_data_run_json_report_with_policy(result, policy)?,
        ),
        (super::state::CollectionRunOutput::Data(result), CollectionRunReportFormat::Jsonl) => (
            "jsonl",
            collection_data_run_jsonl_report_with_policy(result, policy)?,
        ),
        (super::state::CollectionRunOutput::Data(result), CollectionRunReportFormat::Junit) => (
            "xml",
            collection_data_run_junit_report_with_policy(result, policy)?,
        ),
        (super::state::CollectionRunOutput::Data(result), CollectionRunReportFormat::Html) => (
            "html",
            collection_data_run_html_report_with_policy(result, policy)?,
        ),
        (super::state::CollectionRunOutput::Matrix(result), CollectionRunReportFormat::Json) => (
            "json",
            collection_environment_matrix_json_report_with_policy(result, policy)?,
        ),
        (super::state::CollectionRunOutput::Matrix(result), CollectionRunReportFormat::Jsonl) => (
            "jsonl",
            collection_environment_matrix_jsonl_report_with_policy(result, policy)?,
        ),
        (super::state::CollectionRunOutput::Matrix(result), CollectionRunReportFormat::Junit) => (
            "xml",
            collection_environment_matrix_junit_report_with_policy(result, policy)?,
        ),
        (super::state::CollectionRunOutput::Matrix(result), CollectionRunReportFormat::Html) => (
            "html",
            collection_environment_matrix_html_report_with_policy(result, policy)?,
        ),
    };
    let path = rfd::FileDialog::new()
        .add_filter(format.label(), &[extension])
        .set_file_name(format!("pocketfox-run-report.{extension}"))
        .save_file();
    let Some(path) = path else {
        return Ok(None);
    };
    write_new_file(&path, content.as_bytes())?;
    Ok(Some(path))
}

fn write_new_file(path: &std::path::Path, content: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("Could not create report file: {error}"))?;
    if let Err(error) = file.write_all(content).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(format!("Could not write report file: {error}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::write_new_file;

    #[test]
    fn report_export_does_not_overwrite_existing_files() {
        let path = std::env::temp_dir().join(format!(
            "pocketfox-desktop-report-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        write_new_file(&path, b"first report").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"first report");
        assert!(write_new_file(&path, b"replacement").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"first report");
        std::fs::remove_file(path).unwrap();
    }
}
