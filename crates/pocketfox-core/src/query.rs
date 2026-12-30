use crate::model::NameValue;
use reqwest::Url;

/// Splits a URL into its query-free base and ordered query parameters.
pub fn parse_url_query(input: &str) -> Result<(String, Vec<NameValue>), String> {
    if Url::parse(input).is_err() && input.contains("{{") && input.contains("}}") {
        // A variable may supply the scheme, host or port. Preserve the template until
        // request preparation resolves it, while decoding query fields normally.
        let (without_fragment, fragment) = input
            .split_once('#')
            .map_or((input, None), |(base, fragment)| (base, Some(fragment)));
        let (base, query) = without_fragment
            .split_once('?')
            .map_or((without_fragment, ""), |(base, query)| (base, query));
        if base.is_empty() || base.chars().any(char::is_whitespace) {
            return Err("invalid URL template".into());
        }
        let query_url = Url::parse(&format!("https://template.invalid/?{query}"))
            .map_err(|error| error.to_string())?;
        let parameters = query_url
            .query_pairs()
            .map(|(name, value)| NameValue::new(name, value))
            .collect();
        let base = match fragment {
            Some(fragment) => format!("{base}#{fragment}"),
            None => base.to_owned(),
        };
        return Ok((base, parameters));
    }
    let mut url = Url::parse(input).map_err(|error| error.to_string())?;
    let parameters = url
        .query_pairs()
        .map(|(name, value)| NameValue::new(name, value))
        .collect();
    url.set_query(None);
    Ok((url.into(), parameters))
}

/// Builds a URL from a query-free base and its enabled ordered parameters.
pub fn compose_url_query(base: &str, parameters: &[NameValue]) -> Result<String, String> {
    if Url::parse(base).is_err() && base.contains("{{") && base.contains("}}") {
        let (base, fragment) = base
            .split_once('#')
            .map_or((base, None), |(base, fragment)| (base, Some(fragment)));
        let base = base.split('?').next().unwrap_or_default();
        if base.is_empty() || base.chars().any(char::is_whitespace) {
            return Err("invalid URL template".into());
        }
        let encoded = compose_url_query("https://template.invalid/", parameters)?;
        let mut result = base.to_owned();
        if let Some((_, query)) = encoded.split_once('?') {
            result.push('?');
            result.push_str(query);
        }
        if let Some(fragment) = fragment {
            result.push('#');
            result.push_str(fragment);
        }
        return Ok(result);
    }
    let mut url = Url::parse(base).map_err(|error| error.to_string())?;
    url.set_query(None);
    let enabled = parameters
        .iter()
        .filter(|parameter| parameter.enabled)
        .collect::<Vec<_>>();
    if enabled.is_empty() {
        return Ok(url.into());
    }
    {
        let mut pairs = url.query_pairs_mut();
        for parameter in enabled {
            pairs.append_pair(&parameter.name, &parameter.value);
        }
    }
    let result: String = url.into();
    let (prefix, query) = result.split_once('?').expect("query was populated");
    let (query, fragment) = query
        .split_once('#')
        .map_or((query, None), |(query, fragment)| (query, Some(fragment)));
    let query = query.replace("%7B%7B", "{{").replace("%7D%7D", "}}");
    let mut result = format!("{prefix}?{query}");
    if let Some(fragment) = fragment {
        result.push('#');
        result.push_str(fragment);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::{compose_url_query, parse_url_query};
    use crate::model::NameValue;

    #[test]
    fn url_template_with_variable_host_and_port_survives_query_splitting() {
        let (base, parameters) =
            parse_url_query("{{host}}:{{port}}/{{prefix}}/health-check?tag=two+words&tag=#section")
                .unwrap();
        assert_eq!(base, "{{host}}:{{port}}/{{prefix}}/health-check#section");
        assert_eq!(
            parameters,
            [
                NameValue::new("tag", "two words"),
                NameValue::new("tag", "")
            ]
        );
        assert_eq!(
            compose_url_query(&base, &parameters).unwrap(),
            "{{host}}:{{port}}/{{prefix}}/health-check?tag=two+words&tag=#section"
        );
    }

    #[test]
    fn composing_query_keeps_variable_references_resolvable() {
        let fields = [NameValue::new("{{key}}", "a {{value}}")];
        assert_eq!(
            compose_url_query("https://example.test/path#part", &fields).unwrap(),
            "https://example.test/path?{{key}}=a+{{value}}#part"
        );
        assert_eq!(
            compose_url_query("{{host}}/path", &fields).unwrap(),
            "{{host}}/path?{{key}}=a+{{value}}"
        );
    }

    #[test]
    fn parsing_preserves_pair_order_repeated_keys_and_empty_values() {
        let (base, parameters) =
            parse_url_query("https://example.test/path?tag=one&tag=&blank#section").unwrap();

        assert_eq!(base, "https://example.test/path#section");
        assert_eq!(
            parameters
                .iter()
                .map(|parameter| (parameter.name.as_str(), parameter.value.as_str()))
                .collect::<Vec<_>>(),
            [("tag", "one"), ("tag", ""), ("blank", "")]
        );
    }

    #[test]
    fn composing_encodes_values_and_omits_disabled_rows() {
        let mut parameters = vec![NameValue::new("q", "two words"), NameValue::new("x", "1")];
        parameters[1].enabled = false;

        assert_eq!(
            compose_url_query("https://example.test/path", &parameters).unwrap(),
            "https://example.test/path?q=two+words"
        );
    }

    #[test]
    fn composing_no_parameters_does_not_add_an_empty_query_marker() {
        assert_eq!(
            compose_url_query("https://example.test/path?old=value", &[]).unwrap(),
            "https://example.test/path"
        );
    }
}
