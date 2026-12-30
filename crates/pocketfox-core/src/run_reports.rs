use crate::{
    CollectionDataRunResult, CollectionEnvironmentMatrixCellOutput,
    CollectionEnvironmentMatrixResult, CollectionRunResult, CollectionRunStatus,
};
use serde_json::{Value, json};

mod policy;
pub use policy::RunReportPolicy;
use policy::sensitive_data_json;

/// Builds a versioned JSON report without request/response payloads or user-authored diagnostics.
pub fn collection_run_json_report(result: &CollectionRunResult) -> Result<String, String> {
    collection_run_json_report_with_policy(result, &RunReportPolicy::default())
}

pub fn collection_run_json_report_with_policy(
    result: &CollectionRunResult,
    policy: &RunReportPolicy,
) -> Result<String, String> {
    policy.validate()?;
    serde_json::to_string_pretty(&report_value(result, policy)).map_err(|error| error.to_string())
}

/// Builds line-delimited run and step records from the same canonical report data.
pub fn collection_run_jsonl_report(result: &CollectionRunResult) -> Result<String, String> {
    collection_run_jsonl_report_with_policy(result, &RunReportPolicy::default())
}

pub fn collection_run_jsonl_report_with_policy(
    result: &CollectionRunResult,
    policy: &RunReportPolicy,
) -> Result<String, String> {
    policy.validate()?;
    let report = report_value(result, policy);
    let mut lines = Vec::new();
    lines.push(
        serde_json::to_string(&json!({
            "record": "run",
            "schema_version": report["schema_version"],
            "run_id": report["run_id"],
            "status": report["status"],
            "iteration_id": report["iteration"]["id"],
            "iteration_index": report["iteration"]["index"],
            "policy": report["policy"],
        }))
        .map_err(|error| error.to_string())?,
    );
    if let Some(steps) = report["iteration"]["steps"].as_array() {
        for step in steps {
            lines.push(
                serde_json::to_string(&step_record(&report, step))
                    .map_err(|error| error.to_string())?,
            );
        }
    }
    Ok(lines.join("\n"))
}

/// Builds a privacy-safe JUnit XML document from the same canonical report data.
pub fn collection_run_junit_report(result: &CollectionRunResult) -> Result<String, String> {
    collection_run_junit_report_with_policy(result, &RunReportPolicy::default())
}

pub fn collection_run_junit_report_with_policy(
    result: &CollectionRunResult,
    policy: &RunReportPolicy,
) -> Result<String, String> {
    policy.validate()?;
    let report = report_value(result, policy);
    let run_id = report["run_id"].as_str().unwrap_or_default();
    let iteration = &report["iteration"];
    let iteration_id = iteration["id"].as_str().unwrap_or_default();
    let mut cases = Vec::new();
    let mut failures = 0usize;
    if let Some(steps) = iteration["steps"].as_array() {
        for step in steps {
            let request_id = step["request_id"].as_str().unwrap_or_default();
            let step_id = step["id"].as_str().unwrap_or_default();
            let elapsed_seconds = step["elapsed_ms"].as_u64().unwrap_or_default() as f64 / 1000.0;
            let assertions = step["assertions"].as_array().map_or(&[][..], Vec::as_slice);
            let mut failed_assertion = false;
            for assertion in assertions {
                let assertion_id = assertion["id"].as_str().unwrap_or_default();
                let failed = assertion["status"] == "failed";
                failed_assertion |= failed;
                if failed {
                    failures += 1;
                }
                cases.push(format!(
                    "    <testcase classname=\"{}\" name=\"{}\" time=\"{elapsed_seconds:.3}\"><properties><property name=\"run_id\" value=\"{}\"/><property name=\"iteration_id\" value=\"{}\"/><property name=\"step_id\" value=\"{}\"/><property name=\"request_id\" value=\"{}\"/><property name=\"assertion_id\" value=\"{}\"/></properties>{}</testcase>",
                    xml_escape(request_id),
                    xml_escape(assertion_id),
                    xml_escape(run_id),
                    xml_escape(iteration_id),
                    xml_escape(step_id),
                    xml_escape(request_id),
                    xml_escape(assertion_id),
                    if failed { "<failure message=\"Assertion failed\">Assertion failed</failure>" } else { "" },
                ));
            }
            if assertions.is_empty() || (step["status"] == "failed" && !failed_assertion) {
                let failed = step["status"] == "failed";
                if failed {
                    failures += 1;
                }
                cases.push(format!(
                    "    <testcase classname=\"{}\" name=\"{}\" time=\"{elapsed_seconds:.3}\"><properties><property name=\"run_id\" value=\"{}\"/><property name=\"iteration_id\" value=\"{}\"/><property name=\"step_id\" value=\"{}\"/><property name=\"request_id\" value=\"{}\"/></properties>{}</testcase>",
                    xml_escape(request_id),
                    xml_escape(step_id),
                    xml_escape(run_id),
                    xml_escape(iteration_id),
                    xml_escape(step_id),
                    xml_escape(request_id),
                    if failed { "<failure message=\"Request step failed\">Request step failed</failure>" } else { "" },
                ));
            }
        }
    }
    let suite_name = format!("PocketFox run {run_id}");
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"0\">\n  <testsuite name=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"0\"><properties><property name=\"run_id\" value=\"{}\"/><property name=\"iteration_id\" value=\"{}\"/><property name=\"run_status\" value=\"{}\"/><property name=\"payload_policy\" value=\"{}\"/></properties>\n{}\n    <system-out>{}</system-out>\n  </testsuite>\n</testsuites>\n",
        xml_escape(&suite_name),
        cases.len(),
        failures,
        xml_escape(&suite_name),
        cases.len(),
        failures,
        xml_escape(run_id),
        xml_escape(iteration_id),
        xml_escape(report["status"].as_str().unwrap_or_default()),
        xml_escape(if policy.reveal_sensitive {
            "revealed"
        } else {
            "omitted"
        }),
        cases.join("\n"),
        xml_escape(&sensitive_data_json(&report)),
    ))
}

/// Builds a standalone, script-free HTML report from the canonical report values.
pub fn collection_run_html_report(result: &CollectionRunResult) -> Result<String, String> {
    collection_run_html_report_with_policy(result, &RunReportPolicy::default())
}

pub fn collection_run_html_report_with_policy(
    result: &CollectionRunResult,
    policy: &RunReportPolicy,
) -> Result<String, String> {
    policy.validate()?;
    let report = report_value(result, policy);
    let mut rows = String::new();
    if let Some(steps) = report["iteration"]["steps"].as_array() {
        for step in steps {
            let assertions = step["assertions"].as_array().map_or(0, Vec::len);
            rows.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{assertions}</td></tr>\n",
                html_escape(step["request_id"].as_str().unwrap_or_default()),
                html_escape(step["status"].as_str().unwrap_or_default()),
                step["response_status"]
                    .as_u64()
                    .map_or_else(|| "—".to_owned(), |status| status.to_string()),
                step["elapsed_ms"]
                    .as_u64()
                    .map_or_else(|| "—".to_owned(), |ms| format!("{ms} ms")),
            ));
        }
    }
    Ok(format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>PocketFox run {}</title><style>body{{font:15px system-ui,sans-serif;max-width:960px;margin:40px auto;padding:0 20px;background:#17191d;color:#e7e9ed}}h1{{font-size:24px}}.meta{{color:#a7abb4}}table{{width:100%;border-collapse:collapse;margin-top:24px}}th,td{{padding:12px;text-align:left;border-bottom:1px solid #383c44}}th{{color:#a7abb4}}.status{{font-weight:600}}</style></head><body><h1>Collection run</h1><p class=\"meta\">Run <code>{}</code><br>Iteration <code>{}</code><br>Status <span class=\"status\">{}</span></p><table><thead><tr><th>Request ID</th><th>Status</th><th>HTTP</th><th>Duration</th><th>Assertions</th></tr></thead><tbody>\n{}\n</tbody></table><details><summary>Report data policy: {}</summary><pre>{}</pre></details></body></html>\n",
        html_escape(report["run_id"].as_str().unwrap_or_default()),
        html_escape(report["run_id"].as_str().unwrap_or_default()),
        html_escape(report["iteration"]["id"].as_str().unwrap_or_default()),
        html_escape(report["status"].as_str().unwrap_or_default()),
        rows,
        if policy.reveal_sensitive {
            "sensitive data revealed"
        } else {
            "sensitive data omitted"
        },
        html_escape(&sensitive_data_json(&report)),
    ))
}

pub fn collection_data_run_json_report(result: &CollectionDataRunResult) -> Result<String, String> {
    collection_data_run_json_report_with_policy(result, &RunReportPolicy::default())
}

pub fn collection_data_run_json_report_with_policy(
    result: &CollectionDataRunResult,
    policy: &RunReportPolicy,
) -> Result<String, String> {
    policy.validate()?;
    serde_json::to_string_pretty(&data_report_value(result, policy))
        .map_err(|error| error.to_string())
}

pub fn collection_data_run_jsonl_report(
    result: &CollectionDataRunResult,
) -> Result<String, String> {
    collection_data_run_jsonl_report_with_policy(result, &RunReportPolicy::default())
}

pub fn collection_data_run_jsonl_report_with_policy(
    result: &CollectionDataRunResult,
    policy: &RunReportPolicy,
) -> Result<String, String> {
    policy.validate()?;
    let report = data_report_value(result, policy);
    let mut lines = vec![
        serde_json::to_string(&json!({
            "record": "run",
            "schema_version": report["schema_version"],
            "run_id": report["run_id"],
            "status": report["status"],
            "iteration_count": report["iterations"].as_array().map_or(0, Vec::len),
            "total_rows": report["total_rows"],
            "selected_rows": report["selected_rows"],
            "processed_rows": report["processed_rows"],
            "source_hash": report["source_hash"],
            "policy": report["policy"],
        }))
        .map_err(|error| error.to_string())?,
    ];
    if let Some(iterations) = report["iterations"].as_array() {
        for iteration in iterations {
            lines.push(
                serde_json::to_string(&json!({
                    "record": "iteration",
                    "run_id": report["run_id"],
                    "iteration": iteration,
                }))
                .map_err(|error| error.to_string())?,
            );
            if let Some(steps) = iteration["steps"].as_array() {
                for step in steps {
                    lines.push(
                        serde_json::to_string(&json!({
                            "record": "step",
                            "run_id": report["run_id"],
                            "iteration_id": iteration["id"],
                            "iteration_index": iteration["index"],
                            "step": step,
                        }))
                        .map_err(|error| error.to_string())?,
                    );
                }
            }
        }
    }
    if let Some(issues) = report["preflight_issues"].as_array() {
        for issue in issues {
            lines.push(
                serde_json::to_string(&json!({
                    "record": "preflight",
                    "run_id": report["run_id"],
                    "iteration_index": issue["iteration_index"],
                    "request_id": issue["request_id"],
                    "status": issue["status"],
                    "deferred": issue["deferred"],
                }))
                .map_err(|error| error.to_string())?,
            );
        }
    }
    Ok(lines.join("\n"))
}

pub fn collection_data_run_junit_report(
    result: &CollectionDataRunResult,
) -> Result<String, String> {
    collection_data_run_junit_report_with_policy(result, &RunReportPolicy::default())
}

pub fn collection_data_run_junit_report_with_policy(
    result: &CollectionDataRunResult,
    policy: &RunReportPolicy,
) -> Result<String, String> {
    policy.validate()?;
    let report = data_report_value(result, policy);
    let run_id = report["run_id"].as_str().unwrap_or_default();
    let suite_name = format!("PocketFox run {run_id}");
    let mut suites = Vec::new();
    let mut total_tests = 0usize;
    let mut total_failures = 0usize;
    if let Some(iterations) = report["iterations"].as_array() {
        for iteration in iterations {
            let iteration_id = iteration["id"].as_str().unwrap_or_default();
            let mut cases = Vec::new();
            let mut failures = 0usize;
            if let Some(steps) = iteration["steps"].as_array() {
                for step in steps {
                    let request_id = step["request_id"].as_str().unwrap_or_default();
                    let step_id = step["id"].as_str().unwrap_or_default();
                    let elapsed_seconds =
                        step["elapsed_ms"].as_u64().unwrap_or_default() as f64 / 1000.0;
                    let assertions = step["assertions"].as_array().map_or(&[][..], Vec::as_slice);
                    let mut failed_assertion = false;
                    for assertion in assertions {
                        let assertion_id = assertion["id"].as_str().unwrap_or_default();
                        let failed = assertion["status"] == "failed";
                        failed_assertion |= failed;
                        failures += usize::from(failed);
                        cases.push(format!(
                            "    <testcase classname=\"{}\" name=\"{}\" time=\"{elapsed_seconds:.3}\"><properties><property name=\"run_id\" value=\"{}\"/><property name=\"iteration_id\" value=\"{}\"/><property name=\"iteration_index\" value=\"{}\"/><property name=\"step_id\" value=\"{}\"/><property name=\"request_id\" value=\"{}\"/><property name=\"assertion_id\" value=\"{}\"/></properties>{}</testcase>",
                            xml_escape(request_id), xml_escape(assertion_id), xml_escape(run_id), xml_escape(iteration_id), iteration["index"], xml_escape(step_id), xml_escape(request_id), xml_escape(assertion_id), if failed { "<failure message=\"Assertion failed\">Assertion failed</failure>" } else { "" },
                        ));
                    }
                    if assertions.is_empty() || (step["status"] == "failed" && !failed_assertion) {
                        let failed = step["status"] == "failed";
                        failures += usize::from(failed);
                        cases.push(format!(
                            "    <testcase classname=\"{}\" name=\"{}\" time=\"{elapsed_seconds:.3}\"><properties><property name=\"run_id\" value=\"{}\"/><property name=\"iteration_id\" value=\"{}\"/><property name=\"iteration_index\" value=\"{}\"/><property name=\"step_id\" value=\"{}\"/><property name=\"request_id\" value=\"{}\"/></properties>{}</testcase>",
                            xml_escape(request_id), xml_escape(step_id), xml_escape(run_id), xml_escape(iteration_id), iteration["index"], xml_escape(step_id), xml_escape(request_id), if failed { "<failure message=\"Request step failed\">Request step failed</failure>" } else { "" },
                        ));
                    }
                }
            }
            total_tests += cases.len();
            total_failures += failures;
            suites.push(format!(
                "  <testsuite name=\"{} · iteration {}\" tests=\"{}\" failures=\"{}\" errors=\"0\"><properties><property name=\"run_id\" value=\"{}\"/><property name=\"source_hash\" value=\"{}\"/><property name=\"iteration_id\" value=\"{}\"/><property name=\"run_status\" value=\"{}\"/><property name=\"payload_policy\" value=\"{}\"/></properties>\n{}\n    <system-out>{}</system-out>\n  </testsuite>",
                xml_escape(&suite_name), iteration["index"], cases.len(), failures, xml_escape(run_id), xml_escape(report["source_hash"].as_str().unwrap_or_default()), xml_escape(iteration_id), iteration["status"].as_str().unwrap_or_default(), if policy.reveal_sensitive { "revealed" } else { "omitted" }, cases.join("\n"), xml_escape(&sensitive_data_json(iteration)),
            ));
        }
    }
    if let Some(issues) = report["preflight_issues"].as_array() {
        for issue in issues {
            let request_id = issue["request_id"].as_str().unwrap_or_default();
            let iteration_index = issue["iteration_index"].as_u64().unwrap_or_default();
            let failed = issue["deferred"] != true;
            let failures = usize::from(failed);
            total_tests += 1;
            total_failures += failures;
            suites.push(format!(
                "  <testsuite name=\"{} · preflight iteration {iteration_index}\" tests=\"1\" failures=\"{failures}\" errors=\"0\"><properties><property name=\"run_id\" value=\"{}\"/><property name=\"source_hash\" value=\"{}\"/><property name=\"iteration_index\" value=\"{iteration_index}\"/><property name=\"payload_policy\" value=\"omitted\"/></properties>\n    <testcase classname=\"{}\" name=\"preflight\"><properties><property name=\"run_id\" value=\"{}\"/><property name=\"iteration_index\" value=\"{iteration_index}\"/><property name=\"request_id\" value=\"{}\"/></properties>{}</testcase>\n  </testsuite>",
                xml_escape(&suite_name), xml_escape(run_id), xml_escape(report["source_hash"].as_str().unwrap_or_default()), xml_escape(request_id), xml_escape(run_id), xml_escape(request_id),
                if failed { "<failure message=\"Preflight failed\">Preflight failed</failure>" } else { "<skipped message=\"Deferred check\"/>" },
            ));
        }
    }
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"{}\" tests=\"{total_tests}\" failures=\"{total_failures}\" errors=\"0\">\n{}\n</testsuites>\n",
        xml_escape(&suite_name),
        suites.join("\n")
    ))
}

pub fn collection_data_run_html_report(result: &CollectionDataRunResult) -> Result<String, String> {
    collection_data_run_html_report_with_policy(result, &RunReportPolicy::default())
}

pub fn collection_data_run_html_report_with_policy(
    result: &CollectionDataRunResult,
    policy: &RunReportPolicy,
) -> Result<String, String> {
    policy.validate()?;
    let report = data_report_value(result, policy);
    let mut rows = String::new();
    if let Some(iterations) = report["iterations"].as_array() {
        for iteration in iterations {
            if let Some(steps) = iteration["steps"].as_array() {
                for step in steps {
                    rows.push_str(&format!(
                        "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>\n",
                        iteration["index"], html_escape(step["request_id"].as_str().unwrap_or_default()), html_escape(step["status"].as_str().unwrap_or_default()), step["response_status"].as_u64().map_or_else(|| "—".to_owned(), |status| status.to_string()), step["elapsed_ms"].as_u64().map_or_else(|| "—".to_owned(), |ms| format!("{ms} ms")), step["assertions"].as_array().map_or(0, Vec::len),
                    ));
                }
            }
        }
    }
    if let Some(issues) = report["preflight_issues"].as_array() {
        for issue in issues {
            rows.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>—</td><td>—</td><td>—</td></tr>\n",
                issue["iteration_index"],
                html_escape(issue["request_id"].as_str().unwrap_or_default()),
                html_escape(issue["status"].as_str().unwrap_or_default()),
            ));
        }
    }
    Ok(format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>PocketFox run {}</title><style>body{{font:15px system-ui,sans-serif;max-width:960px;margin:40px auto;padding:0 20px;background:#17191d;color:#e7e9ed}}h1{{font-size:24px}}.meta{{color:#a7abb4}}table{{width:100%;border-collapse:collapse;margin-top:24px}}th,td{{padding:12px;text-align:left;border-bottom:1px solid #383c44}}th{{color:#a7abb4}}.status{{font-weight:600}}</style></head><body><h1>Data-driven collection run</h1><p class=\"meta\">Run <code>{}</code><br>Status <span class=\"status\">{}</span><br>Rows {}/{} selected / {} total<br>Source fingerprint <code>{}</code></p><table><thead><tr><th>Iteration</th><th>Request ID</th><th>Status</th><th>HTTP</th><th>Duration</th><th>Assertions</th></tr></thead><tbody>\n{}\n</tbody></table><details><summary>Report data policy: {}</summary><pre>{}</pre></details></body></html>\n",
        html_escape(report["run_id"].as_str().unwrap_or_default()),
        html_escape(report["run_id"].as_str().unwrap_or_default()),
        html_escape(report["status"].as_str().unwrap_or_default()),
        report["processed_rows"],
        report["selected_rows"],
        report["total_rows"],
        html_escape(report["source_hash"].as_str().unwrap_or_default()),
        rows,
        if policy.reveal_sensitive {
            "sensitive data revealed"
        } else {
            "sensitive data omitted"
        },
        html_escape(&sensitive_data_json(&report)),
    ))
}

/// Builds a privacy-safe JSON report for every environment cell in a matrix run.
pub fn collection_environment_matrix_json_report(
    result: &CollectionEnvironmentMatrixResult,
) -> Result<String, String> {
    collection_environment_matrix_json_report_with_policy(result, &RunReportPolicy::default())
}

pub fn collection_environment_matrix_json_report_with_policy(
    result: &CollectionEnvironmentMatrixResult,
    policy: &RunReportPolicy,
) -> Result<String, String> {
    policy.validate()?;
    serde_json::to_string_pretty(&environment_matrix_report_value(result, policy)?)
        .map_err(|error| error.to_string())
}

/// Builds line-delimited records with environment identity on every cell record.
pub fn collection_environment_matrix_jsonl_report(
    result: &CollectionEnvironmentMatrixResult,
) -> Result<String, String> {
    collection_environment_matrix_jsonl_report_with_policy(result, &RunReportPolicy::default())
}

pub fn collection_environment_matrix_jsonl_report_with_policy(
    result: &CollectionEnvironmentMatrixResult,
    policy: &RunReportPolicy,
) -> Result<String, String> {
    policy.validate()?;
    let matrix = environment_matrix_report_value(result, policy)?;
    let mut lines = vec![
        serde_json::to_string(&json!({
            "record": "environment_matrix",
            "schema_version": matrix["schema_version"],
            "run_id": matrix["run_id"],
            "status": matrix["status"],
            "environment_count": matrix["environments"].as_array().map_or(0, Vec::len),
            "blocking_preflight_issue_count": matrix["blocking_preflight_issue_count"],
        }))
        .map_err(|error| error.to_string())?,
    ];
    for (cell, environment) in result
        .cells
        .iter()
        .zip(matrix["environments"].as_array().into_iter().flatten())
    {
        let report = match &cell.result {
            CollectionEnvironmentMatrixCellOutput::Single(result) => {
                collection_run_jsonl_report_with_policy(result, policy)?
            }
            CollectionEnvironmentMatrixCellOutput::Data(result) => {
                collection_data_run_jsonl_report_with_policy(result, policy)?
            }
        };
        for line in report.lines() {
            let mut record: Value =
                serde_json::from_str(line).map_err(|error| error.to_string())?;
            record["matrix_run_id"] = json!(result.run_id);
            record["environment_id"] = environment["id"].clone();
            record["environment_name"] = environment["name"].clone();
            lines.push(serde_json::to_string(&record).map_err(|error| error.to_string())?);
        }
    }
    if let Some(issues) = matrix["preflight_issues"].as_array() {
        for issue in issues {
            lines.push(
                serde_json::to_string(&json!({
                    "record": "matrix_preflight",
                    "matrix_run_id": result.run_id,
                    "environment_id": issue["environment_id"],
                    "environment_name": issue["environment_name"],
                    "iteration_index": issue["iteration_index"],
                    "request_id": issue["request_id"],
                    "deferred": issue["deferred"],
                }))
                .map_err(|error| error.to_string())?,
            );
        }
    }
    Ok(lines.join("\n"))
}

/// Builds one JUnit root containing each environment's normal data-run test suites.
pub fn collection_environment_matrix_junit_report(
    result: &CollectionEnvironmentMatrixResult,
) -> Result<String, String> {
    collection_environment_matrix_junit_report_with_policy(result, &RunReportPolicy::default())
}

pub fn collection_environment_matrix_junit_report_with_policy(
    result: &CollectionEnvironmentMatrixResult,
    policy: &RunReportPolicy,
) -> Result<String, String> {
    policy.validate()?;
    let matrix = environment_matrix_report_value(result, policy)?;
    let mut suites = Vec::new();
    let mut total_tests = 0usize;
    let mut total_failures = 0usize;
    for cell in &result.cells {
        let (xml, tests, failures) = match &cell.result {
            CollectionEnvironmentMatrixCellOutput::Single(result) => {
                let report = report_value(result, policy);
                let (tests, failures) = single_report_counts(&report);
                (
                    collection_run_junit_report_with_policy(result, policy)?,
                    tests,
                    failures,
                )
            }
            CollectionEnvironmentMatrixCellOutput::Data(result) => {
                let report = data_report_value(result, policy);
                let (tests, failures) = data_report_counts(&report);
                (
                    collection_data_run_junit_report_with_policy(result, policy)?,
                    tests,
                    failures,
                )
            }
        };
        total_tests += tests;
        total_failures += failures;
        let content_start = xml
            .find(">\n")
            .ok_or("generated JUnit report has no root opening tag")?
            + 2;
        let content_end = xml
            .rfind("</testsuites>")
            .ok_or("generated JUnit report has no root closing tag")?;
        let content = xml[content_start..content_end].trim();
        let environment_property = format!(
            "<property name=\"environment_id\" value=\"{}\"/><property name=\"environment_name\" value=\"{}\"/>",
            xml_escape(cell.environment_id.as_deref().unwrap_or_default()),
            xml_escape(&cell.environment_name),
        );
        suites.push(content.replace(
            "<properties>",
            &format!("<properties>{environment_property}"),
        ));
    }
    for issue in &result.preflight_issues {
        let failed = !issue.issue.deferred;
        let failures = usize::from(failed);
        total_tests += 1;
        total_failures += failures;
        suites.push(format!(
            "  <testsuite name=\"{} · preflight {}\" tests=\"1\" failures=\"{failures}\" errors=\"0\"><properties><property name=\"environment_id\" value=\"{}\"/><property name=\"environment_name\" value=\"{}\"/></properties><testcase classname=\"{}\" name=\"preflight\">{}</testcase></testsuite>",
            xml_escape(&issue.environment_name),
            issue.iteration_index.map_or_else(|| "request".to_owned(), |index| format!("iteration {index}")),
            xml_escape(issue.environment_id.as_deref().unwrap_or_default()),
            xml_escape(&issue.environment_name),
            xml_escape(&issue.issue.request_id),
            if failed { "<failure message=\"Preflight failed\">Preflight failed</failure>" } else { "<skipped message=\"Deferred check\"/>" },
        ));
    }
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"PocketFox environment matrix {}\" tests=\"{total_tests}\" failures=\"{total_failures}\" errors=\"0\">\n{}\n</testsuites>\n",
        xml_escape(matrix["run_id"].as_str().unwrap_or_default()),
        suites.join("\n"),
    ))
}

/// Builds a standalone summary page for all environment cells in a matrix run.
pub fn collection_environment_matrix_html_report(
    result: &CollectionEnvironmentMatrixResult,
) -> Result<String, String> {
    collection_environment_matrix_html_report_with_policy(result, &RunReportPolicy::default())
}

pub fn collection_environment_matrix_html_report_with_policy(
    result: &CollectionEnvironmentMatrixResult,
    policy: &RunReportPolicy,
) -> Result<String, String> {
    policy.validate()?;
    let matrix = environment_matrix_report_value(result, policy)?;
    let mut rows = String::new();
    for cell in &result.cells {
        let (progress_label, progress) = match &cell.result {
            CollectionEnvironmentMatrixCellOutput::Single(result) => {
                ("Requests", format!("{}", result.steps.len()))
            }
            CollectionEnvironmentMatrixCellOutput::Data(result) => (
                "Rows processed / selected",
                format!("{} / {}", result.iterations.len(), result.selected_rows),
            ),
        };
        rows.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{progress_label}: {progress}</td><td>{}</td></tr>\n",
            html_escape(&cell.environment_name),
            html_escape(status_name(cell_status(&cell.result))),
            html_escape(cell.environment_id.as_deref().unwrap_or_default()),
        ));
    }
    for issue in &result.preflight_issues {
        rows.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>Preflight {}</td><td>{}</td></tr>\n",
            html_escape(&issue.environment_name),
            if issue.issue.deferred {
                "deferred"
            } else {
                "failed"
            },
            issue
                .iteration_index
                .map_or_else(|| "request".to_owned(), |index| format!("row {index}")),
            html_escape(issue.environment_id.as_deref().unwrap_or_default()),
        ));
    }
    Ok(format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>PocketFox environment matrix</title><style>body{{font:15px system-ui,sans-serif;max-width:960px;margin:40px auto;padding:0 20px;background:#17191d;color:#e7e9ed}}h1{{font-size:24px}}.meta{{color:#a7abb4}}table{{width:100%;border-collapse:collapse;margin-top:24px}}th,td{{padding:12px;text-align:left;border-bottom:1px solid #383c44}}th{{color:#a7abb4}}</style></head><body><h1>Environment matrix</h1><p class=\"meta\">Run <code>{}</code><br>Status {}<br>Blocking preflight issues {}</p><table><thead><tr><th>Environment</th><th>Status</th><th>Progress</th><th>ID</th></tr></thead><tbody>\n{}\n</tbody></table><details><summary>Report data policy: {}</summary><pre>{}</pre></details></body></html>\n",
        html_escape(matrix["run_id"].as_str().unwrap_or_default()),
        html_escape(matrix["status"].as_str().unwrap_or_default()),
        matrix["blocking_preflight_issue_count"],
        rows,
        if policy.reveal_sensitive {
            "sensitive data revealed"
        } else {
            "sensitive data omitted"
        },
        html_escape(&sensitive_data_json(&matrix)),
    ))
}

fn environment_matrix_report_value(
    result: &CollectionEnvironmentMatrixResult,
    policy: &RunReportPolicy,
) -> Result<Value, String> {
    let environments = result
        .cells
        .iter()
        .map(|cell| {
            Ok(json!({
                "id": cell.environment_id,
                "name": cell.environment_name,
                "run": cell_run_report_value(&cell.result, policy)?,
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(json!({
        "schema_version": "pocketfox.environment-matrix-report.v1",
        "run_id": result.run_id,
        "status": status_name(&result.status),
        "environments": environments,
        "blocking_preflight_issue_count": result.preflight_issues.iter().filter(|issue| !issue.issue.deferred).count(),
        "preflight_issues": result.preflight_issues.iter().map(|issue| json!({
            "environment_id": issue.environment_id,
            "environment_name": issue.environment_name,
            "iteration_index": issue.iteration_index,
            "request_id": issue.issue.request_id,
            "deferred": issue.issue.deferred,
        })).collect::<Vec<_>>(),
        "policy": policy.metadata(),
    }))
}

fn cell_run_report_value(
    result: &CollectionEnvironmentMatrixCellOutput,
    policy: &RunReportPolicy,
) -> Result<Value, String> {
    let serialized = match result {
        CollectionEnvironmentMatrixCellOutput::Single(result) => {
            collection_run_json_report_with_policy(result, policy)?
        }
        CollectionEnvironmentMatrixCellOutput::Data(result) => {
            collection_data_run_json_report_with_policy(result, policy)?
        }
    };
    serde_json::from_str(&serialized).map_err(|error| error.to_string())
}

fn cell_status(result: &CollectionEnvironmentMatrixCellOutput) -> &CollectionRunStatus {
    match result {
        CollectionEnvironmentMatrixCellOutput::Single(result) => &result.status,
        CollectionEnvironmentMatrixCellOutput::Data(result) => &result.status,
    }
}

fn single_report_counts(report: &Value) -> (usize, usize) {
    let mut tests = 0;
    let mut failures = 0;
    for step in report["iteration"]["steps"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let assertions = step["assertions"].as_array().map_or(&[][..], Vec::as_slice);
        for assertion in assertions {
            tests += 1;
            failures += usize::from(assertion["status"] == "failed");
        }
        if assertions.is_empty()
            || (step["status"] == "failed"
                && !assertions
                    .iter()
                    .any(|assertion| assertion["status"] == "failed"))
        {
            tests += 1;
            failures += usize::from(step["status"] == "failed");
        }
    }
    for issue in report["preflight_issues"].as_array().into_iter().flatten() {
        tests += 1;
        failures += usize::from(issue["deferred"] != true);
    }
    (tests, failures)
}

fn data_report_counts(report: &Value) -> (usize, usize) {
    let mut tests = 0;
    let mut failures = 0;
    for iteration in report["iterations"].as_array().into_iter().flatten() {
        for step in iteration["steps"].as_array().into_iter().flatten() {
            let assertions = step["assertions"].as_array().map_or(&[][..], Vec::as_slice);
            for assertion in assertions {
                tests += 1;
                failures += usize::from(assertion["status"] == "failed");
            }
            if assertions.is_empty()
                || (step["status"] == "failed"
                    && !assertions
                        .iter()
                        .any(|assertion| assertion["status"] == "failed"))
            {
                tests += 1;
                failures += usize::from(step["status"] == "failed");
            }
        }
    }
    for issue in report["preflight_issues"].as_array().into_iter().flatten() {
        tests += 1;
        failures += usize::from(issue["deferred"] != true);
    }
    (tests, failures)
}

fn data_report_value(result: &CollectionDataRunResult, policy: &RunReportPolicy) -> Value {
    let iterations = result
        .iterations
        .iter()
        .map(|iteration| {
            let report = report_value(&iteration.result, policy);
            let mut value = report["iteration"].clone();
            value["id"] = json!(format!("{}:iteration:{}", result.run_id, iteration.index));
            value["index"] = json!(iteration.index);
            if let Some(steps) = value["steps"].as_array_mut() {
                for step in steps {
                    let request_id = step["request_id"].as_str().unwrap_or_default().to_owned();
                    step["id"] = json!(format!(
                        "{}:iteration:{}:step:{}",
                        result.run_id, iteration.index, request_id
                    ));
                    if let Some(assertions) = step["assertions"].as_array_mut() {
                        for assertion in assertions {
                            let assertion_id = assertion["id"].as_str().unwrap_or_default();
                            assertion["id"] =
                                json!(format!("{}:iteration:{}", assertion_id, iteration.index));
                        }
                    }
                }
            }
            value
        })
        .collect::<Vec<_>>();
    json!({
        "schema_version": "pocketfox.data-run-report.v1",
        "run_id": result.run_id,
        "status": status_name(&result.status),
        "source_hash": result.source_hash,
        "total_rows": result.total_rows,
        "selected_rows": result.selected_rows,
        "processed_rows": result.iterations.len(),
        "iterations": iterations,
        "preflight_issues": result.preflight_issues.iter().map(|issue| json!({
            "iteration_index": issue.iteration_index,
            "request_id": issue.issue.request_id,
            "status": if issue.issue.deferred { "deferred" } else { "failed" },
            "deferred": issue.issue.deferred,
        })).collect::<Vec<_>>(),
        "policy": policy.metadata(),
    })
}

fn report_value(result: &CollectionRunResult, policy: &RunReportPolicy) -> Value {
    let status = status_name(&result.status);
    let iteration_id = format!("{}:iteration:1", result.run_id);
    let steps = result
        .steps
        .iter()
        .map(|step| {
            let execution = step.execution.as_ref().ok();
            let response_status = execution.and_then(|execution| {
                execution
                    .response
                    .as_ref()
                    .ok()
                    .map(|response| response.status)
            });
            let elapsed_ms = execution.and_then(|execution| {
                execution
                    .response
                    .as_ref()
                    .ok()
                    .map(|response| response.elapsed.as_millis() as u64)
            });
            let assertions = execution
                .into_iter()
                .flat_map(|execution| {
                    [
                        ("pre_request", execution.pre_request.as_ref()),
                        ("post_response", execution.post_response.as_ref()),
                    ]
                })
                .flat_map(|(stage, output)| {
                    output.into_iter().flat_map(move |output| {
                        output.tests.iter().enumerate().map(move |(index, test)| {
                            json!({
                                "id": format!("{}:{}:{}", step.request_id, stage, index + 1),
                                "status": if test.passed { "passed" } else { "failed" },
                            })
                        })
                    })
                })
                .collect::<Vec<_>>();
            let mut step_value = json!({
                "id": format!("{}:step:{}", result.run_id, step.request_id),
                "request_id": step.request_id,
                "request_revision": step.source_revision_hash,
                "status": if step.failed { "failed" } else { "passed" },
                "response_status": response_status,
                "elapsed_ms": elapsed_ms,
                "assertions": assertions,
            });
            if let Ok(execution) = &step.execution {
                let sensitive_data = policy.sensitive_data(execution);
                if !sensitive_data
                    .as_object()
                    .is_some_and(serde_json::Map::is_empty)
                {
                    step_value["sensitive_data"] = sensitive_data;
                }
            }
            step_value
        })
        .collect::<Vec<_>>();
    json!({
        "schema_version": "pocketfox.run-report.v1",
        "run_id": result.run_id,
        "status": status,
        "iteration": {
            "id": iteration_id,
            "index": 1,
            "status": status,
            "steps": steps,
        },
        "policy": policy.metadata(),
    })
}

fn step_record(report: &Value, step: &Value) -> Value {
    json!({
        "record": "step",
        "run_id": report["run_id"],
        "iteration_id": report["iteration"]["id"],
        "iteration_index": report["iteration"]["index"],
        "step": step,
    })
}

fn status_name(status: &CollectionRunStatus) -> &'static str {
    match status {
        CollectionRunStatus::Completed => "completed",
        CollectionRunStatus::Failed => "failed",
        CollectionRunStatus::Cancelled => "cancelled",
    }
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::{
        RunReportPolicy, collection_data_run_html_report,
        collection_data_run_html_report_with_policy, collection_data_run_json_report,
        collection_data_run_json_report_with_policy, collection_data_run_jsonl_report,
        collection_data_run_jsonl_report_with_policy, collection_data_run_junit_report,
        collection_data_run_junit_report_with_policy, collection_environment_matrix_html_report,
        collection_environment_matrix_html_report_with_policy,
        collection_environment_matrix_json_report,
        collection_environment_matrix_json_report_with_policy,
        collection_environment_matrix_jsonl_report,
        collection_environment_matrix_jsonl_report_with_policy,
        collection_environment_matrix_junit_report,
        collection_environment_matrix_junit_report_with_policy, collection_run_html_report,
        collection_run_html_report_with_policy, collection_run_json_report,
        collection_run_json_report_with_policy, collection_run_jsonl_report,
        collection_run_jsonl_report_with_policy, collection_run_junit_report,
        collection_run_junit_report_with_policy,
    };
    use crate::{
        CollectionDataRunIterationResult, CollectionDataRunPreflightIssue, CollectionDataRunResult,
        CollectionEnvironmentMatrixCellOutput, CollectionEnvironmentMatrixCellResult,
        CollectionEnvironmentMatrixPreflightIssue, CollectionEnvironmentMatrixResult,
        CollectionRunPreflightIssue, CollectionRunResult, CollectionRunStatus,
        CollectionRunStepResult, HttpHeader, HttpMethod, HttpRequest, HttpResponse, RequestBody,
        RequestFileBody, ScriptLimits, ScriptedHttpExecution, VariableScopes, execute_script,
    };

    fn single_run_result() -> CollectionRunResult {
        CollectionRunResult {
            run_id: "run-123".into(),
            status: CollectionRunStatus::Failed,
            steps: vec![CollectionRunStepResult {
                request_id: "req-1".into(),
                request_name: "must not be exported".into(),
                source_revision_hash: "fnv1a64:0000000000000001".into(),
                execution: Err("secret diagnostic must not be exported".into()),
                failed: true,
            }],
            preflight_issues: Vec::new(),
            large_file_warnings: Vec::new(),
            history_warnings: vec!["secret warning must not be exported".into()],
            variable_scopes: VariableScopes::default(),
        }
    }

    fn data_result() -> CollectionDataRunResult {
        let mut first = single_run_result();
        first.run_id = "data-run-1".into();
        first.steps[0].execution = Err("private iteration diagnostic".into());
        let mut second = first.clone();
        second.status = CollectionRunStatus::Completed;
        second.steps[0].failed = false;
        let draft = crate::HttpRequestDraft {
            method: "GET".into(),
            url: "https://example.test/?token=report-secret".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: Default::default(),
            body: crate::RequestBodyDraft::None,
        };
        CollectionDataRunResult {
            run_id: "data-run-1".into(),
            status: CollectionRunStatus::Failed,
            source_hash: "fnv1a64:0123456789abcdef".into(),
            total_rows: 3,
            selected_rows: 2,
            iterations: vec![
                CollectionDataRunIterationResult {
                    index: 1,
                    result: first,
                },
                CollectionDataRunIterationResult {
                    index: 2,
                    result: second,
                },
            ],
            preflight_issues: vec![CollectionDataRunPreflightIssue {
                iteration_index: 3,
                issue: CollectionRunPreflightIssue {
                    request_id: "req-preflight".into(),
                    request_name: "private request name".into(),
                    message: "private preflight diagnostic".into(),
                    deferred: false,
                    partial_request: Some(crate::PartialRequestPlan::from_draft(
                        &draft,
                        &[],
                        false,
                    )),
                },
            }],
        }
    }

    fn matrix_result() -> CollectionEnvironmentMatrixResult {
        CollectionEnvironmentMatrixResult {
            run_id: "matrix-run".into(),
            status: CollectionRunStatus::Failed,
            cells: vec![CollectionEnvironmentMatrixCellResult {
                environment_id: Some("staging".into()),
                environment_name: "Staging <preview>".into(),
                result: CollectionEnvironmentMatrixCellOutput::Data(data_result()),
            }],
            preflight_issues: vec![CollectionEnvironmentMatrixPreflightIssue {
                environment_id: Some("staging".into()),
                environment_name: "Staging <preview>".into(),
                iteration_index: Some(4),
                issue: CollectionRunPreflightIssue {
                    request_id: "req-preflight".into(),
                    request_name: "secret request name".into(),
                    message: "secret preflight message".into(),
                    deferred: false,
                    partial_request: None,
                },
            }],
        }
    }

    fn successful_execution() -> ScriptedHttpExecution {
        let mut request = HttpRequest::new(HttpMethod::Post, "https://example.test/?token=private");
        request.body = Some(RequestBody(vec![0, 255]));
        request.headers = vec![
            HttpHeader::new("Authorization", "private-auth"),
            HttpHeader::new("X-Trace", "trace-value"),
        ];
        let response = HttpResponse {
            status: 200,
            reason: Some("OK".into()),
            version: "HTTP/1.1".into(),
            headers: vec![
                HttpHeader::new("Set-Cookie", "private-cookie"),
                HttpHeader::new("X-Reply", "reply-value"),
            ],
            request_headers: Vec::new(),
            body: b"private response body".to_vec().into(),
            elapsed: std::time::Duration::from_millis(5),
            timing: Default::default(),
            final_url: "https://example.test/".into(),
            redirect_chain: Vec::new(),
            warnings: Vec::new(),
        };
        ScriptedHttpExecution {
            correlation_id: "corr-1".into(),
            events: Vec::new(),
            request,
            response: Ok(response),
            variables: [("token".into(), "private-variable".into())].into(),
            variable_scopes: VariableScopes::default(),
            pre_request: None,
            post_response: None,
            script_error: None,
        }
    }

    #[test]
    fn json_report_is_versioned_and_omits_sensitive_payloads_and_diagnostics() {
        let output = collection_run_json_report(&single_run_result()).unwrap();
        let report: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(report["schema_version"], "pocketfox.run-report.v1");
        assert_eq!(report["run_id"], "run-123");
        assert_eq!(report["iteration"]["id"], "run-123:iteration:1");
        assert_eq!(report["iteration"]["steps"][0]["request_id"], "req-1");
        assert_eq!(report["iteration"]["steps"][0]["status"], "failed");
        assert_eq!(report["policy"]["response_body"], "omitted");
        assert!(!output.contains("must not be exported"));
    }

    #[test]
    fn report_policy_requires_explicit_reveal_and_is_shared_by_all_formats() {
        let mut result = single_run_result();
        result.steps[0].execution = Ok(successful_execution());
        let invalid = RunReportPolicy {
            include_response_body: true,
            ..Default::default()
        };
        assert!(collection_run_json_report_with_policy(&result, &invalid).is_err());

        let policy = RunReportPolicy {
            include_request_body: true,
            include_response_body: true,
            include_headers: true,
            excluded_headers: vec!["authorization".into(), "Set-Cookie".into()],
            include_variables: true,
            reveal_sensitive: true,
        };
        let json = collection_run_json_report_with_policy(&result, &policy).unwrap();
        let report: Value = serde_json::from_str(&json).unwrap();
        let data = &report["iteration"]["steps"][0]["sensitive_data"];
        assert_eq!(data["request_body_base64"], "AP8=");
        assert_eq!(data["response_body_base64"], "cHJpdmF0ZSByZXNwb25zZSBib2R5");
        assert_eq!(data["variables"]["token"], "private-variable");
        let request_headers = data["request_headers"].as_array().unwrap();
        assert_eq!(request_headers.len(), 1);
        assert_eq!(request_headers[0]["name"], "X-Trace");
        let response_headers = data["response_headers"].as_array().unwrap();
        assert_eq!(response_headers.len(), 1);
        assert_eq!(response_headers[0]["name"], "X-Reply");
        assert_eq!(report["policy"]["reveal_sensitive"], true);
        assert!(!json.contains("private-auth"));
        assert!(!json.contains("private-cookie"));
        assert!(!json.contains("token=private"));

        let jsonl = collection_run_jsonl_report_with_policy(&result, &policy).unwrap();
        assert!(jsonl.contains("request_body_base64"));
        let junit = collection_run_junit_report_with_policy(&result, &policy).unwrap();
        assert!(junit.contains("payload_policy\" value=\"revealed"));
        assert!(junit.contains("request_body_base64"));
        let html = collection_run_html_report_with_policy(&result, &policy).unwrap();
        assert!(html.contains("request_body_base64"));
        assert!(!html.contains("<script"));

        let mut data_result = data_result();
        data_result.iterations[0].result.steps[0].execution = Ok(successful_execution());
        let data_json = collection_data_run_json_report_with_policy(&data_result, &policy).unwrap();
        assert!(data_json.contains("request_body_base64"));
        assert!(
            collection_data_run_jsonl_report_with_policy(&data_result, &policy)
                .unwrap()
                .contains("request_body_base64")
        );
        assert!(
            collection_data_run_junit_report_with_policy(&data_result, &policy)
                .unwrap()
                .contains("request_body_base64")
        );
        assert!(
            collection_data_run_html_report_with_policy(&data_result, &policy)
                .unwrap()
                .contains("request_body_base64")
        );

        let mut matrix = matrix_result();
        if let CollectionEnvironmentMatrixCellOutput::Data(data) = &mut matrix.cells[0].result {
            data.iterations[0].result.steps[0].execution = Ok(successful_execution());
        }
        assert!(
            collection_environment_matrix_json_report_with_policy(&matrix, &policy)
                .unwrap()
                .contains("request_body_base64")
        );
        assert!(
            collection_environment_matrix_jsonl_report_with_policy(&matrix, &policy)
                .unwrap()
                .contains("request_body_base64")
        );
        assert!(
            collection_environment_matrix_junit_report_with_policy(&matrix, &policy)
                .unwrap()
                .contains("request_body_base64")
        );
        assert!(
            collection_environment_matrix_html_report_with_policy(&matrix, &policy)
                .unwrap()
                .contains("request_body_base64")
        );

        let mut file_request = single_run_result();
        let mut execution = successful_execution();
        execution.request.body = None;
        execution.request.file_body = Some(RequestFileBody {
            path: std::path::PathBuf::from("runtime/request-files/private.bin"),
            size_bytes: 6,
            content_type: "application/octet-stream".into(),
        });
        file_request.steps[0].execution = Ok(execution);
        let file_report = collection_run_json_report_with_policy(&file_request, &policy).unwrap();
        assert!(file_report.contains("file_not_embedded"));
        assert!(!file_report.contains("runtime/request-files/private.bin"));
    }

    #[test]
    fn jsonl_uses_the_same_run_and_step_identifiers() {
        let lines = collection_run_jsonl_report(&single_run_result()).unwrap();
        let records = lines
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0]["record"], "run");
        assert_eq!(records[1]["record"], "step");
        assert_eq!(records[1]["run_id"], records[0]["run_id"]);
        assert_eq!(records[1]["iteration_id"], records[0]["iteration_id"]);
    }

    #[test]
    fn junit_maps_failed_assertions_to_their_request_step_and_escapes_xml() {
        let script = execute_script(
            "pm.test('private <title>', () => { throw new Error('private failure'); });",
            Default::default(),
            ScriptLimits::default(),
        )
        .unwrap();
        let mut result = single_run_result();
        result.steps[0].request_id = "req<&one".into();
        result.steps[0].failed = true;
        result.steps[0].execution = Ok(ScriptedHttpExecution {
            correlation_id: "corr-private".into(),
            events: Vec::new(),
            request: HttpRequest::new(HttpMethod::Get, "https://example.test/"),
            response: Ok(HttpResponse {
                status: 200,
                reason: Some("OK".into()),
                version: "HTTP/1.1".into(),
                headers: Vec::new(),
                request_headers: Vec::new(),
                body: Vec::new().into(),
                elapsed: std::time::Duration::from_millis(15),
                timing: Default::default(),
                final_url: "https://example.test/".into(),
                redirect_chain: Vec::new(),
                warnings: Vec::new(),
            }),
            variables: Default::default(),
            variable_scopes: VariableScopes::default(),
            pre_request: None,
            post_response: Some(script),
            script_error: None,
        });

        let report = collection_run_junit_report(&result).unwrap();
        assert!(report.contains("failures=\"1\""));
        assert!(report.contains("classname=\"req&lt;&amp;one\""));
        assert!(report.contains("time=\"0.015\""));
        assert!(report.contains("request_id\" value=\"req&lt;&amp;one\""));
        assert!(report.contains("assertion_id\" value=\"req&lt;&amp;one:post_response:1\""));
        assert!(report.contains("&lt;"));
        assert!(!report.contains("private failure"));
        assert!(!report.contains("private &lt;title&gt;"));
        let mut reader = quick_xml::Reader::from_str(&report);
        while reader.read_event().unwrap() != quick_xml::events::Event::Eof {}
    }

    #[test]
    fn html_report_is_standalone_escaped_and_contains_no_script_or_payload() {
        let mut result = single_run_result();
        result.steps[0].request_id = "req<script>&".into();
        let report = collection_run_html_report(&result).unwrap();
        assert!(report.starts_with("<!doctype html>"));
        assert!(report.contains("req&lt;script&gt;&amp;"));
        assert!(!report.contains("<script"));
        assert!(!report.contains("secret diagnostic"));
        assert!(report.contains("sensitive data omitted"));
    }

    #[test]
    fn report_assigns_assertion_ids_without_exporting_script_or_response_content() {
        let script = execute_script(
            "pm.test('private assertion title', () => {});",
            Default::default(),
            ScriptLimits::default(),
        )
        .unwrap();
        let mut result = single_run_result();
        result.status = CollectionRunStatus::Completed;
        result.steps[0].failed = false;
        result.steps[0].execution = Ok(ScriptedHttpExecution {
            correlation_id: "corr-private".into(),
            events: Vec::new(),
            request: HttpRequest::new(HttpMethod::Get, "https://example.test/?token=private"),
            response: Ok(HttpResponse {
                status: 200,
                reason: Some("OK".into()),
                version: "HTTP/1.1".into(),
                headers: Vec::new(),
                request_headers: Vec::new(),
                body: b"private response body".to_vec().into(),
                elapsed: std::time::Duration::from_millis(3),
                timing: Default::default(),
                final_url: "https://example.test/".into(),
                redirect_chain: Vec::new(),
                warnings: Vec::new(),
            }),
            variables: Default::default(),
            variable_scopes: VariableScopes::default(),
            pre_request: Some(script),
            post_response: None,
            script_error: None,
        });

        let report: serde_json::Value =
            serde_json::from_str(&collection_run_json_report(&result).unwrap()).unwrap();
        let step = &report["iteration"]["steps"][0];
        assert_eq!(step["assertions"][0]["id"], "req-1:pre_request:1");
        assert_eq!(step["assertions"][0]["status"], "passed");
        assert_eq!(step["response_status"], 200);
        let serialized = report.to_string();
        assert!(!serialized.contains("private assertion title"));
        assert!(!serialized.contains("private response body"));
        assert!(!serialized.contains("token=private"));
    }

    #[test]
    fn data_run_reports_keep_iteration_identity_and_redact_sensitive_text() {
        let result = data_result();
        let json: serde_json::Value =
            serde_json::from_str(&collection_data_run_json_report(&result).unwrap()).unwrap();
        assert_eq!(json["schema_version"], "pocketfox.data-run-report.v1");
        assert_eq!(json["source_hash"], "fnv1a64:0123456789abcdef");
        assert_eq!(json["total_rows"], 3);
        assert_eq!(json["selected_rows"], 2);
        assert_eq!(json["processed_rows"], 2);
        assert_eq!(json["iterations"].as_array().unwrap().len(), 2);
        assert_eq!(json["iterations"][1]["id"], "data-run-1:iteration:2");
        assert_eq!(
            json["iterations"][1]["steps"][0]["id"],
            "data-run-1:iteration:2:step:req-1"
        );
        assert_eq!(json["preflight_issues"][0]["iteration_index"], 3);
        let json = json.to_string();
        assert!(!json.contains("private"));
        assert!(!json.contains("report-secret"));
        assert!(!json.contains("partial_request"));

        let lines = collection_data_run_jsonl_report(&result).unwrap();
        let records = lines
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(records[0]["iteration_count"], 2);
        assert_eq!(records[0]["source_hash"], "fnv1a64:0123456789abcdef");
        assert_eq!(records[0]["selected_rows"], 2);
        assert!(
            records
                .iter()
                .any(|record| record["record"] == "iteration" && record["iteration"]["index"] == 2)
        );
        assert!(
            records
                .iter()
                .any(|record| record["record"] == "preflight" && record["iteration_index"] == 3)
        );
        assert!(!lines.contains("private"));

        let junit = collection_data_run_junit_report(&result).unwrap();
        assert!(junit.contains("failures=\"2\""));
        assert!(junit.contains("preflight iteration 3"));
        assert!(junit.contains("source_hash\" value=\"fnv1a64:0123456789abcdef"));
        assert!(junit.contains("iteration 1"));
        assert!(junit.contains("iteration 2"));
        assert!(junit.contains("iteration_index\" value=\"2"));
        assert!(!junit.contains("private"));
        let mut reader = quick_xml::Reader::from_str(&junit);
        while reader.read_event().unwrap() != quick_xml::events::Event::Eof {}

        let html = collection_data_run_html_report(&result).unwrap();
        assert!(html.contains("Data-driven collection run"));
        assert!(html.contains("fnv1a64:0123456789abcdef"));
        assert!(html.contains("<td>2</td>"));
        assert!(!html.contains("private"));
        assert!(!html.contains("<script"));
    }

    #[test]
    fn environment_matrix_reports_are_aggregated_escaped_and_redacted() {
        let result = matrix_result();
        let json: serde_json::Value =
            serde_json::from_str(&collection_environment_matrix_json_report(&result).unwrap())
                .unwrap();
        assert_eq!(
            json["schema_version"],
            "pocketfox.environment-matrix-report.v1"
        );
        assert_eq!(json["run_id"], "matrix-run");
        assert_eq!(json["environments"][0]["id"], "staging");
        assert_eq!(json["environments"][0]["run"]["processed_rows"], 2);
        assert_eq!(json["blocking_preflight_issue_count"], 1);
        let serialized = json.to_string();
        assert!(!serialized.contains("secret"));
        assert!(!serialized.contains("private"));

        let lines = collection_environment_matrix_jsonl_report(&result).unwrap();
        let records = lines
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(records[0]["record"], "environment_matrix");
        assert!(records.iter().skip(1).all(|record| {
            record["matrix_run_id"] == "matrix-run"
                && record["environment_id"] == "staging"
                && record["environment_name"] == "Staging <preview>"
        }));
        assert!(records.iter().any(|record| {
            record["record"] == "matrix_preflight" && record["iteration_index"] == 4
        }));
        assert!(!lines.contains("secret"));

        let junit = collection_environment_matrix_junit_report(&result).unwrap();
        assert!(junit.contains("environment_name\" value=\"Staging &lt;preview&gt;"));
        assert!(junit.contains("failures=\"2\""));
        assert!(junit.contains("tests=\"4\" failures=\"3\""));
        assert!(!junit.contains("secret"));
        let mut reader = quick_xml::Reader::from_str(&junit);
        while reader.read_event().unwrap() != quick_xml::events::Event::Eof {}

        let html = collection_environment_matrix_html_report(&result).unwrap();
        assert!(html.contains("Staging &lt;preview&gt;"));
        assert!(html.contains("Blocking preflight issues 1"));
        assert!(!html.contains("secret"));
        assert!(!html.contains("<script"));

        let mut blocked = result;
        blocked.cells.clear();
        blocked.status = CollectionRunStatus::Failed;
        let report: serde_json::Value =
            serde_json::from_str(&collection_environment_matrix_json_report(&blocked).unwrap())
                .unwrap();
        assert_eq!(report["environments"].as_array().unwrap().len(), 0);
        assert_eq!(report["preflight_issues"].as_array().unwrap().len(), 1);
        let junit = collection_environment_matrix_junit_report(&blocked).unwrap();
        assert!(junit.contains("tests=\"1\" failures=\"1\""));
        let mut reader = quick_xml::Reader::from_str(&junit);
        while reader.read_event().unwrap() != quick_xml::events::Event::Eof {}

        let mut single = matrix_result();
        single.cells[0].result = CollectionEnvironmentMatrixCellOutput::Single(single_run_result());
        let report: serde_json::Value =
            serde_json::from_str(&collection_environment_matrix_json_report(&single).unwrap())
                .unwrap();
        assert_eq!(
            report["environments"][0]["run"]["schema_version"],
            "pocketfox.run-report.v1"
        );
        let junit = collection_environment_matrix_junit_report(&single).unwrap();
        let mut reader = quick_xml::Reader::from_str(&junit);
        while reader.read_event().unwrap() != quick_xml::events::Event::Eof {}
    }
}
