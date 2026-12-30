use pocketfox_core::{
    IterationDataFormat, IterationDataRow, IterationDataSource, JsonLinesReader,
    load_iteration_data_source_with_format, parse_iteration_data,
};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub(super) struct IterationDataInput {
    path: PathBuf,
    format: IterationDataFormat,
}

pub(super) fn take_iteration_selection(
    args: &mut Vec<String>,
) -> Result<Option<Vec<usize>>, String> {
    let mut selected = Vec::new();
    while let Some(index) = args.iter().position(|argument| argument == "--iteration") {
        if index + 1 >= args.len() || args[index + 1].starts_with("--") {
            return Err("--iteration requires a positive row index".into());
        }
        let value = args.remove(index + 1);
        args.remove(index);
        let row_index = value
            .parse::<usize>()
            .map_err(|_| "--iteration requires a positive row index".to_owned())?;
        if row_index == 0 {
            return Err("--iteration row indexes start at 1".into());
        }
        selected.push(row_index);
    }
    Ok((!selected.is_empty()).then_some(selected))
}

pub(super) fn take_input(args: &mut Vec<String>) -> Result<Option<IterationDataInput>, String> {
    let path = take_option_value(args, "--data-file")?;
    let format = take_option_value(args, "--data-format")?;
    let Some(path) = path else {
        return if format.is_some() {
            Err("--data-format requires --data-file".into())
        } else {
            Ok(None)
        };
    };
    let path = PathBuf::from(path);
    let format = if let Some(format) = format {
        parse_format(&format)?
    } else if path == Path::new("-") {
        return Err("--data-format is required when --data-file is -".into());
    } else {
        format_from_extension(&path)?
    };
    Ok(Some(IterationDataInput { path, format }))
}

pub(super) fn load_source(input: &IterationDataInput) -> Result<IterationDataSource, String> {
    if input.path == Path::new("-") {
        return if input.format == IterationDataFormat::JsonLines {
            IterationDataSource::from_json_lines(BufReader::new(std::io::stdin().lock()))
        } else {
            IterationDataSource::from_rows(parse_reader(std::io::stdin().lock(), input.format)?)
        };
    }
    load_iteration_data_source_with_format(&input.path, input.format)
}

fn parse_reader<R: BufRead>(
    reader: R,
    format: IterationDataFormat,
) -> Result<Vec<IterationDataRow>, String> {
    if format == IterationDataFormat::JsonLines {
        return JsonLinesReader::new(reader).collect();
    }
    let mut contents = String::new();
    let mut reader = reader;
    reader
        .read_to_string(&mut contents)
        .map_err(|error| error.to_string())?;
    parse_iteration_data(format, &contents)
}

fn parse_format(format: &str) -> Result<IterationDataFormat, String> {
    match format.to_ascii_lowercase().as_str() {
        "csv" => Ok(IterationDataFormat::Csv),
        "json" => Ok(IterationDataFormat::Json),
        "jsonl" | "ndjson" => Ok(IterationDataFormat::JsonLines),
        other => Err(format!("unsupported iteration data format `{other}`")),
    }
}

fn format_from_extension(path: &Path) -> Result<IterationDataFormat, String> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .ok_or_else(|| "could not detect iteration data format; use --data-format".to_owned())?;
    parse_format(extension)
}

fn take_option_value(args: &mut Vec<String>, option: &str) -> Result<Option<String>, String> {
    let indexes = args
        .iter()
        .enumerate()
        .filter_map(|(index, argument)| (argument == option).then_some(index))
        .collect::<Vec<_>>();
    if indexes.len() > 1 {
        return Err(format!("{option} may be provided only once"));
    }
    let Some(index) = indexes.first().copied() else {
        return Ok(None);
    };
    if index + 1 >= args.len() || args[index + 1].starts_with("--") {
        return Err(format!("{option} requires a value"));
    }
    args.remove(index);
    Ok(Some(args.remove(index)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_supported_data_file_extensions_case_insensitively() {
        let mut args = vec!["--data-file".into(), "cases.JSONL".into()];
        let input = take_input(&mut args).unwrap().unwrap();

        assert_eq!(input.format, IterationDataFormat::JsonLines);
        assert!(args.is_empty());
    }

    #[test]
    fn stdin_requires_an_explicit_data_format() {
        let mut args = vec!["--data-file".into(), "-".into()];

        assert_eq!(
            take_input(&mut args).unwrap_err(),
            "--data-format is required when --data-file is -"
        );
    }

    #[test]
    fn reads_csv_json_and_jsonl_from_a_stream() {
        use std::io::Cursor;

        let csv = parse_reader(Cursor::new("id\n1\n"), IterationDataFormat::Csv).unwrap();
        let json = parse_reader(Cursor::new(r#"[{"id":1}]"#), IterationDataFormat::Json).unwrap();
        let jsonl =
            parse_reader(Cursor::new("{\"id\":1}\n"), IterationDataFormat::JsonLines).unwrap();

        assert_eq!(csv[0].values["id"], "1");
        assert_eq!(json[0].values["id"], "1");
        assert_eq!(jsonl[0].values["id"], "1");
    }

    #[test]
    fn rejects_a_format_without_a_data_file_and_repeated_options() {
        assert!(take_input(&mut vec!["--data-format".into(), "json".into()]).is_err());
        assert!(
            take_input(&mut vec![
                "--data-file".into(),
                "a.json".into(),
                "--data-file".into(),
                "b.json".into(),
            ])
            .is_err()
        );
    }

    #[test]
    fn parses_repeated_one_based_iteration_indexes_and_rejects_invalid_values() {
        let mut args = vec![
            "--iteration".into(),
            "3".into(),
            "--iteration".into(),
            "1".into(),
        ];
        assert_eq!(
            take_iteration_selection(&mut args).unwrap(),
            Some(vec![3, 1])
        );
        assert!(args.is_empty());
        assert!(take_iteration_selection(&mut vec!["--iteration".into(), "0".into()]).is_err());
        assert!(take_iteration_selection(&mut vec!["--iteration".into(), "x".into()]).is_err());
    }
}
