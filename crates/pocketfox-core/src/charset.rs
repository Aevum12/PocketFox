use crate::HttpHeader;
use encoding_rs::Encoding;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResponseCharsetSource {
    Override,
    Bom,
    ContentType,
    DefaultUtf8,
}

impl ResponseCharsetSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Override => "override",
            Self::Bom => "BOM",
            Self::ContentType => "Content-Type",
            Self::DefaultUtf8 => "default UTF-8",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DecodedResponseText {
    pub text: String,
    pub charset: String,
    pub source: ResponseCharsetSource,
    pub had_errors: bool,
}

pub fn decode_response_text(
    body: &[u8],
    headers: &[HttpHeader],
    override_charset: Option<&str>,
) -> Result<DecodedResponseText, String> {
    let (encoding, bom_length, source) = response_encoding(body, headers, override_charset)?;
    let bytes = if bom_length > 0 && std::ptr::eq(encoding, response_bom(body).0.unwrap()) {
        &body[bom_length..]
    } else {
        body
    };
    let (text, had_errors) = encoding.decode_without_bom_handling(bytes);
    Ok(DecodedResponseText {
        text: text.into_owned(),
        charset: encoding.name().to_owned(),
        source,
        had_errors,
    })
}

pub(crate) fn response_encoding(
    body: &[u8],
    headers: &[HttpHeader],
    override_charset: Option<&str>,
) -> Result<(&'static Encoding, usize, ResponseCharsetSource), String> {
    let content_type_charset = headers
        .iter()
        .rev()
        .find(|header| header.name.eq_ignore_ascii_case("content-type"))
        .map(|header| String::from_utf8_lossy(&header.value).into_owned())
        .map(|content_type| {
            charset_from_content_type(&content_type).map(|charset| charset.map(str::to_owned))
        })
        .transpose()?
        .flatten();
    let (bom_encoding, bom_length) = response_bom(body);
    let (label, source) = match override_charset
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(label) => (Some(label.to_owned()), ResponseCharsetSource::Override),
        None if bom_encoding.is_some() => (
            Some(
                bom_encoding
                    .expect("checked BOM encoding")
                    .name()
                    .to_owned(),
            ),
            ResponseCharsetSource::Bom,
        ),
        None if content_type_charset.is_some() => {
            (content_type_charset, ResponseCharsetSource::ContentType)
        }
        None => (None, ResponseCharsetSource::DefaultUtf8),
    };
    let encoding = match (label.as_deref(), bom_encoding) {
        (Some(label), _) => Encoding::for_label(label.as_bytes())
            .ok_or_else(|| format!("unsupported response charset `{label}`"))?,
        (None, Some(encoding)) => encoding,
        (None, None) => encoding_rs::UTF_8,
    };
    let skip_bom =
        usize::from(bom_encoding.is_some_and(|bom| std::ptr::eq(bom, encoding))) * bom_length;
    Ok((encoding, skip_bom, source))
}

fn response_bom(body: &[u8]) -> (Option<&'static Encoding>, usize) {
    if body.starts_with(&[0xef, 0xbb, 0xbf]) {
        (Some(encoding_rs::UTF_8), 3)
    } else if body.starts_with(&[0xff, 0xfe]) {
        (Some(encoding_rs::UTF_16LE), 2)
    } else if body.starts_with(&[0xfe, 0xff]) {
        (Some(encoding_rs::UTF_16BE), 2)
    } else {
        (None, 0)
    }
}

pub(crate) fn charset_from_content_type(content_type: &str) -> Result<Option<&str>, String> {
    let mut charset = None;
    for parameter in content_type.split(';').skip(1) {
        let Some((name, value)) = parameter.trim().split_once('=') else {
            continue;
        };
        if !name.trim().eq_ignore_ascii_case("charset") {
            continue;
        }
        if charset.is_some() {
            return Err("Content-Type contains more than one charset parameter".into());
        }
        let value = value.trim();
        let value = if value.starts_with('"') && value.ends_with('"') && value.len() >= 2 {
            &value[1..value.len() - 1]
        } else {
            value
        };
        if value.is_empty() || value.contains('"') {
            return Err("Content-Type has an invalid charset parameter".into());
        }
        charset = Some(value);
    }
    Ok(charset)
}

pub(crate) fn encode_text(text: &str, charset: Option<&str>) -> Result<Vec<u8>, String> {
    let Some(label) = charset else {
        return Ok(text.as_bytes().to_vec());
    };
    let encoding = Encoding::for_label_no_replacement(label.trim().as_bytes())
        .ok_or_else(|| format!("unsupported Content-Type charset `{label}`"))?;
    if !encoding.is_ascii_compatible() || encoding.output_encoding() != encoding {
        return Err(format!(
            "Content-Type charset `{label}` is not supported for request bodies"
        ));
    }
    let (bytes, _, had_errors) = encoding.encode(text);
    if had_errors {
        return Err(format!(
            "request body contains characters that cannot be encoded using charset `{}`",
            encoding.name()
        ));
    }
    Ok(bytes.into_owned())
}

#[cfg(test)]
mod tests {
    use super::{
        ResponseCharsetSource, charset_from_content_type, decode_response_text, encode_text,
    };
    use crate::HttpHeader;

    #[test]
    fn reads_charset_case_insensitively_and_accepts_quoted_labels() {
        assert_eq!(
            charset_from_content_type("text/plain; Charset=\"windows-1252\"").unwrap(),
            Some("windows-1252")
        );
        assert_eq!(charset_from_content_type("application/json").unwrap(), None);
    }

    #[test]
    fn rejects_duplicate_or_empty_charset_parameters() {
        assert!(charset_from_content_type("text/plain;charset=utf-8;charset=utf-8").is_err());
        assert!(charset_from_content_type("text/plain;charset=\"\"").is_err());
    }

    #[test]
    fn encodes_windows_1252_and_rejects_unrepresentable_text() {
        assert_eq!(
            encode_text("café", Some("windows-1252")).unwrap(),
            b"caf\xe9"
        );
        assert!(encode_text("☃", Some("windows-1252")).is_err());
    }

    #[test]
    fn rejects_unknown_and_web_output_only_encodings() {
        assert!(encode_text("hello", Some("not-a-charset")).is_err());
        assert!(encode_text("hello", Some("utf-16le")).is_err());
    }

    #[test]
    fn decodes_response_from_content_type_and_reports_replacement_errors() {
        let headers = [HttpHeader::new(
            "Content-Type",
            b"text/plain; charset=windows-1252".to_vec(),
        )];
        let decoded = decode_response_text(b"caf\xe9", &headers, None).unwrap();
        assert_eq!(decoded.text, "café");
        assert_eq!(decoded.charset, "windows-1252");
        assert_eq!(decoded.source, ResponseCharsetSource::ContentType);
        assert!(!decoded.had_errors);

        let invalid = decode_response_text(&[0xff], &[], None).unwrap();
        assert!(invalid.had_errors);
        assert_eq!(invalid.source, ResponseCharsetSource::DefaultUtf8);
    }

    #[test]
    fn bom_precedes_content_type_and_explicit_override_precedes_bom() {
        let headers = [HttpHeader::new(
            "Content-Type",
            b"text/plain; charset=windows-1252".to_vec(),
        )];
        let body = [0xff, 0xfe, b'h', 0, b'i', 0];
        let bom_decoded = decode_response_text(&body, &headers, None).unwrap();
        assert_eq!(bom_decoded.text, "hi");
        assert_eq!(bom_decoded.charset, "UTF-16LE");
        assert_eq!(bom_decoded.source, ResponseCharsetSource::Bom);

        let overridden = decode_response_text(&body, &headers, Some("windows-1252")).unwrap();
        assert_eq!(overridden.charset, "windows-1252");
        assert_eq!(overridden.source, ResponseCharsetSource::Override);
    }

    #[test]
    fn unsupported_response_charset_is_reported() {
        let headers = [HttpHeader::new(
            "Content-Type",
            b"text/plain; charset=made-up-charset".to_vec(),
        )];
        assert!(decode_response_text(b"hello", &headers, None).is_err());
    }
}
