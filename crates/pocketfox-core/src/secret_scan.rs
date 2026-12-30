use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SecretLeakFinding {
    pub rule_id: String,
    pub path: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Copy)]
struct PatternRule {
    id: &'static str,
    regex: &'static str,
    secret_group: usize,
}

const PATTERN_RULES: &[PatternRule] = &[
    PatternRule {
        id: "private-key-pem",
        regex: r"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----[\s\S]*?-----END (?:RSA |EC |OPENSSH )?PRIVATE KEY-----",
        secret_group: 0,
    },
    PatternRule {
        id: "pgp-private-key",
        regex: r"-----BEGIN PGP PRIVATE KEY BLOCK-----[\s\S]*?-----END PGP PRIVATE KEY BLOCK-----",
        secret_group: 0,
    },
    PatternRule {
        id: "database-connection-password",
        regex: r"(?i)(?:mongodb(?:\+srv)?|mysql|postgres(?:ql)?)://[^\s:/@]+:([^\s/@]+)@[^\s]+",
        secret_group: 1,
    },
];

fn compiled_rules() -> &'static [(String, Regex, usize)] {
    static RULES: OnceLock<Vec<(String, Regex, usize)>> = OnceLock::new();
    RULES.get_or_init(|| {
        PATTERN_RULES
            .iter()
            .map(|rule| {
                (
                    rule.id.to_owned(),
                    Regex::new(rule.regex).expect("built-in secret detection pattern is valid"),
                    rule.secret_group,
                )
            })
            .collect()
    })
}

/// Finds exact known-secret occurrences and selected high-confidence patterns in JSON text data.
///
/// Findings contain only a JSON path and byte range; the matched value is never returned.
pub fn scan_secret_leaks(document: &Value, known_secrets: &[String]) -> Vec<SecretLeakFinding> {
    let mut findings = Vec::new();
    scan_value(document, "$", known_secrets, &mut findings);
    findings.sort_by(|left, right| {
        (&left.path, left.start, &left.rule_id).cmp(&(&right.path, right.start, &right.rule_id))
    });
    findings
}

pub(crate) fn scan_secret_text(
    text: &str,
    path: &str,
    known_secrets: &[String],
) -> Vec<SecretLeakFinding> {
    let mut findings = Vec::new();
    scan_text(text, path, known_secrets, &mut findings);
    findings.sort_by(|left, right| {
        (&left.path, left.start, &left.rule_id).cmp(&(&right.path, right.start, &right.rule_id))
    });
    findings
}

fn scan_value(
    value: &Value,
    path: &str,
    known_secrets: &[String],
    findings: &mut Vec<SecretLeakFinding>,
) {
    match value {
        Value::String(text) => scan_text(text, path, known_secrets, findings),
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                scan_value(item, &format!("{path}/{index}"), known_secrets, findings);
            }
        }
        Value::Object(fields) => {
            for (name, item) in fields {
                scan_value(
                    item,
                    &format!("{path}/{}", escape_json_pointer(name)),
                    known_secrets,
                    findings,
                );
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn scan_text(
    text: &str,
    path: &str,
    known_secrets: &[String],
    findings: &mut Vec<SecretLeakFinding>,
) {
    for secret in known_secrets.iter().filter(|secret| !secret.is_empty()) {
        for (start, _) in text.match_indices(secret) {
            findings.push(SecretLeakFinding {
                rule_id: "known-secret".into(),
                path: path.to_owned(),
                start,
                end: start + secret.len(),
            });
        }
    }
    for (rule_id, regex, secret_group) in compiled_rules() {
        for captures in regex.captures_iter(text) {
            let matched = captures
                .get(*secret_group)
                .or_else(|| captures.get(0))
                .expect("a successful regex capture has a full match");
            findings.push(SecretLeakFinding {
                rule_id: rule_id.clone(),
                path: path.to_owned(),
                start: matched.start(),
                end: matched.end(),
            });
        }
    }
}

fn escape_json_pointer(value: &str) -> String {
    value.replace('~', "~0").replace('/', "~1")
}

#[cfg(test)]
mod tests {
    use super::scan_secret_leaks;
    use serde_json::json;

    #[test]
    fn exact_known_values_are_found_without_relying_on_field_names() {
        let document = json!({"description": "contact ops with token sk_test_123456"});

        let findings = scan_secret_leaks(&document, &["sk_test_123456".into()]);

        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule_id, "known-secret");
        assert_eq!(findings[0].path, "$/description");
        assert_eq!((findings[0].start, findings[0].end), (23, 37));
    }

    #[test]
    fn pattern_findings_report_each_location_without_returning_the_secret() {
        let document = json!({
            "request": {
                "url": "https://db.example.test/app",
                "notes": "connect with mongodb://pocket:long-password@db.example.test/app",
            }
        });

        let findings = scan_secret_leaks(&document, &[]);

        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule_id, "database-connection-password");
        assert_eq!(findings[0].path, "$/request/notes");
        let displayed = format!("{findings:?}");
        assert!(!displayed.contains("long-password"));
    }

    #[test]
    fn private_key_patterns_are_detected_in_nested_arrays_and_paths_are_escaped() {
        let document = json!({
            "response/examples": [{
                "body": "-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----"
            }]
        });

        let findings = scan_secret_leaks(&document, &[]);

        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule_id, "private-key-pem");
        assert_eq!(findings[0].path, "$/response~1examples/0/body");
    }
}
