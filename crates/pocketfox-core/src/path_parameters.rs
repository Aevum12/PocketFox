use crate::NameValue;
use reqwest::Url;
use std::collections::HashSet;

/// Returns one editable field for each distinct `:name` path segment in a URL.
pub fn parse_url_path_parameters(input: &str) -> Result<Vec<NameValue>, String> {
    let url = Url::parse(input).map_err(|error| error.to_string())?;
    let segments = url
        .path_segments()
        .ok_or("request URL cannot contain path parameters")?;
    let mut names = HashSet::new();
    Ok(segments
        .filter_map(|segment| segment.strip_prefix(':'))
        .filter(|name| !name.is_empty() && names.insert((*name).to_owned()))
        .map(|name| NameValue::new(name, ""))
        .collect())
}

/// Replaces `:name` path segments with enabled request values.
pub fn apply_url_path_parameters(input: &str, parameters: &[NameValue]) -> Result<String, String> {
    let mut url = Url::parse(input).map_err(|error| error.to_string())?;
    let segments = url
        .path_segments()
        .ok_or("request URL cannot contain path parameters")?
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let has_placeholders = segments
        .iter()
        .any(|segment| segment.starts_with(':') && segment.len() > 1);
    let has_named_parameters = parameters
        .iter()
        .any(|parameter| !parameter.name.is_empty());
    if !has_placeholders && !has_named_parameters {
        return Ok(input.to_owned());
    }
    let mut used = HashSet::new();
    let mut replaced = Vec::with_capacity(segments.len());

    for segment in segments {
        let Some(name) = segment.strip_prefix(':').filter(|name| !name.is_empty()) else {
            replaced.push(segment);
            continue;
        };
        let parameter = parameters
            .iter()
            .find(|parameter| parameter.name == name)
            .ok_or_else(|| format!("path parameter `:{name}` has no value"))?;
        if !parameter.enabled {
            return Err(format!("path parameter `:{name}` is disabled"));
        }
        used.insert(name.to_owned());
        replaced.push(parameter.value.clone());
    }

    if let Some(unused) = parameters
        .iter()
        .find(|parameter| !parameter.name.is_empty() && !used.contains(&parameter.name))
    {
        return Err(format!(
            "path parameter `{}` is not present in the URL",
            unused.name
        ));
    }

    {
        let mut path = url
            .path_segments_mut()
            .map_err(|_| "URL cannot be a base")?;
        path.clear().extend(replaced.iter().map(String::as_str));
    }
    Ok(url.into())
}

#[cfg(test)]
mod tests {
    use super::{apply_url_path_parameters, parse_url_path_parameters};
    use crate::NameValue;

    #[test]
    fn parses_distinct_path_placeholders_without_matching_authority_or_query() {
        let parameters =
            parse_url_path_parameters("https://example.test:8443/users/:id/posts/:id?next=:other")
                .unwrap();
        assert_eq!(
            parameters
                .iter()
                .map(|field| field.name.as_str())
                .collect::<Vec<_>>(),
            ["id"]
        );
    }

    #[test]
    fn replaces_repeated_path_values_as_encoded_single_segments() {
        let url = apply_url_path_parameters(
            "https://example.test/users/:id/posts/:id",
            &[NameValue::new("id", "fox / 1")],
        )
        .unwrap();
        assert_eq!(
            url,
            "https://example.test/users/fox%20%2F%201/posts/fox%20%2F%201"
        );
    }

    #[test]
    fn rejects_missing_disabled_and_unused_path_values() {
        assert!(apply_url_path_parameters("https://example.test/users/:id", &[]).is_err());
        let mut disabled = NameValue::new("id", "1");
        disabled.enabled = false;
        assert!(apply_url_path_parameters("https://example.test/users/:id", &[disabled]).is_err());
        assert!(
            apply_url_path_parameters("https://example.test/users/1", &[NameValue::new("id", "1")])
                .is_err()
        );
    }
}
