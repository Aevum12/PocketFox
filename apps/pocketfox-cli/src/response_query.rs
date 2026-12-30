use crate::exit_codes::{CliFailure, ExitCode};
use pocketfox_core::{ResponseQueryLanguage, query_response_bytes};
use std::path::Path;

pub(super) fn run(
    mut args: impl Iterator<Item = String>,
    non_interactive: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(language) = args.next() else {
        if non_interactive {
            return Err("query requires a language, expression, and response body file in non-interactive mode".into());
        }
        println!("{}", crate::help::QUERY);
        return Ok(());
    };
    if crate::help::is_help_argument(&language) {
        println!("{}", crate::help::QUERY);
        return Ok(());
    }
    let expression = args
        .next()
        .ok_or_else(|| CliFailure::new(ExitCode::InvalidInput, "query requires an expression"))?;
    let body_path = args.next().ok_or_else(|| {
        CliFailure::new(
            ExitCode::InvalidInput,
            "query requires a response body file",
        )
    })?;
    let mut charset = None;
    while let Some(option) = args.next() {
        if option != "--charset" {
            return Err(format!("unknown query option `{option}`").into());
        }
        if charset.is_some() {
            return Err("query --charset can only be specified once".into());
        }
        charset = Some(
            args.next()
                .ok_or("query --charset requires a charset name")?,
        );
    }
    let language = match language.to_ascii_lowercase().as_str() {
        "jsonpath" => ResponseQueryLanguage::JsonPath,
        "xpath" => ResponseQueryLanguage::XPath,
        _ => return Err("query language must be `jsonpath` or `xpath`".into()),
    };
    let body = std::fs::read(Path::new(&body_path))?;
    let result = query_response_bytes(&body, &[], charset.as_deref(), language, &expression)
        .map_err(std::io::Error::other)?;
    for (index, found) in result.matches.iter().enumerate() {
        if index > 0 {
            println!("---");
        }
        println!("[{}] {}", found.kind, found.path);
        println!("{}", found.value);
    }
    if result.truncated {
        eprintln!("Showing first 10,000 matches; more results were omitted.");
    }
    Ok(())
}
