use crate::model::HttpHeader;

/// Returns a cross-platform safe filename suggested by a response's Content-Disposition header.
pub fn suggested_response_filename(headers: &[HttpHeader]) -> Option<String> {
    for header in headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case("content-disposition"))
    {
        let Ok(value) = std::str::from_utf8(&header.value) else {
            continue;
        };
        let parameters = disposition_parameters(value);
        let extended = parameters
            .iter()
            .find(|(name, _)| name == "filename*")
            .and_then(|(_, value)| decode_extended_filename(value));
        let regular = parameters
            .iter()
            .find(|(name, _)| name == "filename")
            .map(|(_, value)| value.clone());
        if let Some(filename) = extended
            .as_deref()
            .and_then(sanitize_filename)
            .or_else(|| regular.as_deref().and_then(sanitize_filename))
        {
            return Some(filename);
        }
    }
    None
}

fn disposition_parameters(value: &str) -> Vec<(String, String)> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for character in value.chars() {
        current.push(character);
        if escaped {
            escaped = false;
        } else if quoted && character == '\\' {
            escaped = true;
        } else if character == '"' {
            quoted = !quoted;
        } else if character == ';' && !quoted {
            current.pop();
            segments.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
        .into_iter()
        .skip(1)
        .filter_map(|segment| {
            let (name, value) = segment.split_once('=')?;
            let name = name.trim().to_ascii_lowercase();
            if name != "filename" && name != "filename*" {
                return None;
            }
            let value = unquote(value.trim())?;
            Some((name, value))
        })
        .collect()
}

fn unquote(value: &str) -> Option<String> {
    if !value.starts_with('"') {
        return Some(value.to_owned());
    }
    if !value.ends_with('"') || value.len() < 2 {
        return None;
    }
    let mut unquoted = String::new();
    let mut characters = value[1..value.len() - 1].chars();
    while let Some(character) = characters.next() {
        if character == '\\' {
            unquoted.push(characters.next()?);
        } else {
            unquoted.push(character);
        }
    }
    Some(unquoted)
}

fn decode_extended_filename(value: &str) -> Option<String> {
    let mut parts = value.splitn(3, '\'');
    if !parts.next()?.eq_ignore_ascii_case("utf-8") {
        return None;
    }
    parts.next()?;
    let encoded = parts.next()?;
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut characters = encoded.chars();
    while let Some(character) = characters.next() {
        if character == '%' {
            let high = characters.next()?.to_digit(16)? as u8;
            let low = characters.next()?.to_digit(16)? as u8;
            bytes.push((high << 4) | low);
        } else if character.is_ascii() {
            bytes.push(character as u8);
        } else {
            return None;
        }
    }
    String::from_utf8(bytes).ok()
}

fn sanitize_filename(value: &str) -> Option<String> {
    let filename = value.rsplit(['/', '\\']).next()?.trim();
    let mut sanitized = filename
        .chars()
        .map(|character| {
            if character.is_control() || "<>:\"|?*".contains(character) {
                '_'
            } else {
                character
            }
        })
        .collect::<String>();
    sanitized = sanitized.trim_end_matches(['.', ' ']).to_owned();
    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        return None;
    }

    let basename = sanitized
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if is_windows_reserved_name(&basename) {
        sanitized.insert(0, '_');
    }
    while sanitized.len() > 240 {
        sanitized.pop();
    }
    (!sanitized.is_empty()).then_some(sanitized)
}

fn is_windows_reserved_name(name: &str) -> bool {
    matches!(name, "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            name.strip_prefix(prefix).is_some_and(|number| {
                number.len() == 1
                    && number
                        .as_bytes()
                        .first()
                        .is_some_and(|digit| (b'1'..=b'9').contains(digit))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::suggested_response_filename;
    use crate::model::HttpHeader;

    fn content_disposition(value: &str) -> HttpHeader {
        HttpHeader::new("Content-Disposition", value.as_bytes().to_vec())
    }

    #[test]
    fn prefers_utf8_extended_filename_and_decodes_percent_encoding() {
        let headers = [content_disposition(
            "attachment; filename=plain.json; filename*=UTF-8''r%C3%A9ponse.json",
        )];
        assert_eq!(
            suggested_response_filename(&headers).as_deref(),
            Some("réponse.json")
        );
    }

    #[test]
    fn strips_path_components_and_replaces_cross_platform_invalid_characters() {
        let headers = [content_disposition(
            r#"attachment; filename="../../bad:<name>.json""#,
        )];
        assert_eq!(
            suggested_response_filename(&headers).as_deref(),
            Some("bad__name_.json")
        );
    }

    #[test]
    fn falls_back_to_regular_filename_when_extended_value_is_invalid() {
        let headers = [content_disposition(
            "attachment; filename=fallback.json; filename*=ISO-8859-1'en'%E9.json",
        )];
        assert_eq!(
            suggested_response_filename(&headers).as_deref(),
            Some("fallback.json")
        );
    }

    #[test]
    fn rejects_empty_names_and_protects_windows_device_names() {
        assert_eq!(
            suggested_response_filename(&[content_disposition("attachment; filename=..")]),
            None
        );
        assert_eq!(
            suggested_response_filename(&[content_disposition("attachment; filename=CON.txt",)])
                .as_deref(),
            Some("_CON.txt")
        );
    }
}
