use crate::HttpHeader;
use reqwest::Url;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HttpCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub host_only: bool,
    pub path: String,
    pub expires: Option<String>,
    pub max_age: Option<String>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CookieJar {
    cookies: Vec<StoredCookie>,
    next_sequence: u64,
}

#[derive(Clone, Debug)]
struct StoredCookie {
    cookie: HttpCookie,
    expires_at: Option<SystemTime>,
    sequence: u64,
}

impl CookieJar {
    /// Stores each response cookie independently. Invalid headers are returned as diagnostics.
    pub fn store_response_headers(
        &mut self,
        headers: &[HttpHeader],
        response_url: &str,
    ) -> Vec<String> {
        let mut diagnostics = Vec::new();
        for header in headers
            .iter()
            .filter(|header| header.name.eq_ignore_ascii_case("set-cookie"))
        {
            let value = match std::str::from_utf8(&header.value) {
                Ok(value) => value,
                Err(error) => {
                    diagnostics.push(format!("invalid Set-Cookie header encoding: {error}"));
                    continue;
                }
            };
            match parse_set_cookie_header(value, response_url) {
                Ok(cookie) => self.store(cookie),
                Err(error) => diagnostics.push(error),
            }
        }
        diagnostics
    }

    /// Returns matching cookies ordered by decreasing path length and then creation order.
    pub fn cookies_for_url(&mut self, url: &str) -> Result<Vec<HttpCookie>, String> {
        let url = Url::parse(url).map_err(|error| format!("invalid request URL: {error}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("cookies require an HTTP or HTTPS request URL".into());
        }
        self.remove_expired(SystemTime::now());
        let host = url
            .host_str()
            .ok_or("request URL has no host")?
            .trim_matches(['[', ']'])
            .to_ascii_lowercase();
        let path = url.path();
        let secure = url.scheme() == "https";
        let mut matches = self
            .cookies
            .iter()
            .filter(|stored| {
                let cookie = &stored.cookie;
                let domain_matches = if cookie.host_only {
                    host == cookie.domain
                } else {
                    domain_matches(&host, &cookie.domain)
                };
                domain_matches
                    && cookie_path_matches(path, &cookie.path)
                    && (!cookie.secure || secure)
            })
            .collect::<Vec<_>>();
        matches.sort_by(|left, right| {
            right
                .cookie
                .path
                .len()
                .cmp(&left.cookie.path.len())
                .then_with(|| left.sequence.cmp(&right.sequence))
        });
        Ok(matches
            .into_iter()
            .map(|stored| stored.cookie.clone())
            .collect())
    }

    pub fn list(&mut self) -> Vec<HttpCookie> {
        self.remove_expired(SystemTime::now());
        self.cookies
            .iter()
            .map(|stored| stored.cookie.clone())
            .collect()
    }

    pub fn clear_domain(&mut self, domain: &str) -> usize {
        let domain = domain.trim().trim_start_matches('.').to_ascii_lowercase();
        let previous_len = self.cookies.len();
        self.cookies.retain(|stored| stored.cookie.domain != domain);
        previous_len - self.cookies.len()
    }

    pub fn remove(&mut self, name: &str, domain: &str, path: &str) -> bool {
        let domain = domain.trim().trim_start_matches('.').to_ascii_lowercase();
        let previous_len = self.cookies.len();
        self.cookies.retain(|stored| {
            stored.cookie.name != name
                || stored.cookie.domain != domain
                || stored.cookie.path != path
        });
        previous_len != self.cookies.len()
    }

    pub fn clear(&mut self) {
        self.cookies.clear();
    }

    pub fn set_manual(&mut self, mut cookie: HttpCookie) -> Result<(), String> {
        if !valid_cookie_name(&cookie.name) {
            return Err("cookie name is invalid".into());
        }
        if cookie.value.bytes().any(|byte| {
            !(byte == b'!'
                || (b'#'..=b'+').contains(&byte)
                || (b'-'..=b':').contains(&byte)
                || (b'<'..=b'[').contains(&byte)
                || (b']'..=b'~').contains(&byte))
        }) {
            return Err(
                "cookie value contains a character that cannot be sent in a Cookie header".into(),
            );
        }
        if !cookie.path.starts_with('/') || cookie.path.bytes().any(|byte| byte.is_ascii_control())
        {
            return Err("cookie path must start with `/` and contain no control characters".into());
        }

        let domain_input = cookie.domain.trim().trim_start_matches('.');
        let is_ipv6 = domain_input.parse::<std::net::Ipv6Addr>().is_ok();
        if !is_ipv6 && domain_input.contains(':') {
            return Err("cookie domain must not include a port".into());
        }
        let url_host = if is_ipv6 {
            format!("[{domain_input}]")
        } else {
            domain_input.to_owned()
        };
        let url = Url::parse(&format!("https://{url_host}/"))
            .map_err(|_| "cookie domain is invalid".to_owned())?;
        if url.port().is_some() {
            return Err("cookie domain must not include a port".into());
        }
        cookie.domain = url
            .host_str()
            .ok_or("cookie domain is invalid")?
            .trim_matches(['[', ']'])
            .to_ascii_lowercase();
        if !cookie.host_only && cookie.domain.parse::<std::net::IpAddr>().is_ok() {
            return Err("domain cookies cannot use an IP address".into());
        }
        if let Some(max_age) = cookie.max_age.as_deref()
            && max_age.trim().parse::<i64>().is_err()
        {
            return Err("cookie Max-Age must be an integer number of seconds".into());
        }
        if cookie.max_age.is_none()
            && cookie
                .expires
                .as_deref()
                .is_some_and(|expires| parse_http_date(expires).is_none())
        {
            return Err("cookie Expires must be a valid HTTP date".into());
        }
        if let Some(same_site) = cookie.same_site.as_deref() {
            let normalized = match same_site.to_ascii_lowercase().as_str() {
                "strict" => "Strict",
                "lax" => "Lax",
                "none" => "None",
                _ => return Err("SameSite must be Strict, Lax, or None".into()),
            };
            cookie.same_site = Some(normalized.into());
        }
        self.store(cookie);
        Ok(())
    }

    fn store(&mut self, cookie: HttpCookie) {
        let key_matches = |stored: &StoredCookie| {
            stored.cookie.name == cookie.name
                && stored.cookie.domain == cookie.domain
                && stored.cookie.path == cookie.path
        };
        let previous_sequence = self
            .cookies
            .iter()
            .find(|stored| key_matches(stored))
            .map(|stored| stored.sequence);
        self.cookies.retain(|stored| !key_matches(stored));
        let now = SystemTime::now();
        let expires_at = cookie_expiry(&cookie, now);
        if expires_at.is_some_and(|expiry| expiry <= now) {
            return;
        }
        let sequence = previous_sequence.unwrap_or_else(|| {
            let sequence = self.next_sequence;
            self.next_sequence = self.next_sequence.saturating_add(1);
            sequence
        });
        self.cookies.push(StoredCookie {
            cookie,
            expires_at,
            sequence,
        });
    }

    fn remove_expired(&mut self, now: SystemTime) {
        self.cookies
            .retain(|stored| stored.expires_at.is_none_or(|expiry| expiry > now));
    }
}

fn cookie_expiry(cookie: &HttpCookie, now: SystemTime) -> Option<SystemTime> {
    if let Some(max_age) = cookie.max_age.as_deref()
        && let Ok(seconds) = max_age.trim().parse::<i64>()
    {
        return if seconds <= 0 {
            Some(UNIX_EPOCH)
        } else {
            now.checked_add(Duration::from_secs(seconds as u64))
        };
    }
    cookie.expires.as_deref().and_then(parse_http_date)
}

fn cookie_path_matches(request_path: &str, cookie_path: &str) -> bool {
    request_path == cookie_path
        || request_path
            .strip_prefix(cookie_path)
            .is_some_and(|suffix| cookie_path.ends_with('/') || suffix.starts_with('/'))
}

fn parse_http_date(value: &str) -> Option<SystemTime> {
    let value = value.trim();
    let date = value
        .rsplit_once(',')
        .map_or(value, |(_, date)| date.trim());
    let normalized = date.replace('-', " ");
    let parts = normalized.split_whitespace().collect::<Vec<_>>();
    let (day, month, year, time) = match parts.as_slice() {
        [weekday, month, day, time, year] if weekday.ends_with(',') || weekday.len() == 3 => {
            (*day, *month, *year, *time)
        }
        [day, month, year, time, ..] => (*day, *month, *year, *time),
        _ => return None,
    };
    let day = day.parse::<u32>().ok()?;
    let month = month_number(month)?;
    let mut year = year.parse::<i32>().ok()?;
    if year < 100 {
        year += if year >= 70 { 1900 } else { 2000 };
    }
    let mut clock = time.split(':');
    let hour = clock.next()?.parse::<u32>().ok()?;
    let minute = clock.next()?.parse::<u32>().ok()?;
    let second = clock.next()?.parse::<u32>().ok()?;
    if clock.next().is_some()
        || hour > 23
        || minute > 59
        || second > 60
        || day == 0
        || day > days_in_month(year, month)?
    {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    let seconds = days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour * 3600 + minute * 60 + second))?;
    (seconds >= 0).then(|| UNIX_EPOCH + Duration::from_secs(seconds as u64))
}

fn days_in_month(year: i32, month: u32) -> Option<u32> {
    Some(match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => return None,
    })
}

fn month_number(month: &str) -> Option<u32> {
    [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|candidate| candidate.eq_ignore_ascii_case(month))
    .map(|index| index as u32 + 1)
}

fn days_from_civil(year: i32, month: u32, day: u32) -> Option<i64> {
    let year = year - i32::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let adjusted_month = month as i32 + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + day as i32 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(i64::from(era * 146_097 + day_of_era - 719_468))
}

/// Parses one `Set-Cookie` header using the response URL to fill host-only and path defaults.
pub fn parse_set_cookie_header(value: &str, response_url: &str) -> Result<HttpCookie, String> {
    let url = Url::parse(response_url).map_err(|error| format!("invalid response URL: {error}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("cookies require an HTTP or HTTPS response URL".into());
    }
    let (pair, attributes) = value
        .split_once(';')
        .map_or((value, ""), |(pair, attributes)| (pair, attributes));
    let (name, cookie_value) = pair
        .trim()
        .split_once('=')
        .ok_or("Set-Cookie header must contain a name and value")?;
    let name = name.trim();
    if !valid_cookie_name(name) {
        return Err("Set-Cookie header has an invalid cookie name".into());
    }

    let response_host = url
        .host_str()
        .ok_or("response URL has no host")?
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    let mut domain = response_host.clone();
    let mut host_only = true;
    let mut path = default_cookie_path(url.path());
    let mut expires = None;
    let mut max_age = None;
    let mut secure = false;
    let mut http_only = false;
    let mut same_site = None;

    for section in attributes.split(';').map(str::trim) {
        if section.is_empty() {
            continue;
        }
        if section.eq_ignore_ascii_case("secure") {
            secure = true;
            continue;
        }
        if section.eq_ignore_ascii_case("httponly") {
            http_only = true;
            continue;
        }
        let Some((key, attribute_value)) = section.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let attribute_value = attribute_value.trim().trim_matches('"');
        if key.eq_ignore_ascii_case("domain") {
            let candidate = attribute_value
                .strip_prefix('.')
                .unwrap_or(attribute_value)
                .to_ascii_lowercase();
            if candidate.is_empty() || !domain_matches(&response_host, &candidate) {
                return Err("Set-Cookie Domain does not match the response host".into());
            }
            domain = candidate;
            host_only = false;
        } else if key.eq_ignore_ascii_case("path") {
            if attribute_value.starts_with('/') {
                path = attribute_value.to_owned();
            }
        } else if key.eq_ignore_ascii_case("expires") {
            expires = Some(attribute_value.to_owned());
        } else if key.eq_ignore_ascii_case("max-age") {
            max_age = Some(attribute_value.to_owned());
        } else if key.eq_ignore_ascii_case("samesite") {
            same_site = Some(attribute_value.to_owned());
        }
    }

    Ok(HttpCookie {
        name: name.to_owned(),
        value: cookie_value.trim().to_owned(),
        domain,
        host_only,
        path,
        expires,
        max_age,
        secure,
        http_only,
        same_site,
    })
}

fn valid_cookie_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        ..=b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
                )
        })
}

fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain
        || (host.parse::<std::net::IpAddr>().is_err()
            && domain.parse::<std::net::IpAddr>().is_err()
            && host
                .strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.')))
}

fn default_cookie_path(request_path: &str) -> String {
    if !request_path.starts_with('/') || request_path == "/" {
        return "/".into();
    }
    match request_path.rfind('/') {
        Some(0) => "/".into(),
        Some(index) => request_path[..index].to_owned(),
        None => "/".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::{CookieJar, parse_set_cookie_header};
    use crate::{HttpCookie, HttpHeader};

    #[test]
    fn parses_attributes_and_keeps_equals_and_expires_commas_in_values() {
        let cookie = parse_set_cookie_header(
            "session=a=b; Domain=.Example.test; Path=/v1; Expires=Wed, 21 Oct 2030 07:28:00 GMT; Max-Age=3600; Secure; HttpOnly; SameSite=Strict",
            "https://api.example.test/v1/login",
        )
        .unwrap();
        assert_eq!(cookie.name, "session");
        assert_eq!(cookie.value, "a=b");
        assert_eq!(cookie.domain, "example.test");
        assert!(!cookie.host_only);
        assert_eq!(cookie.path, "/v1");
        assert_eq!(
            cookie.expires.as_deref(),
            Some("Wed, 21 Oct 2030 07:28:00 GMT")
        );
        assert_eq!(cookie.max_age.as_deref(), Some("3600"));
        assert!(cookie.secure && cookie.http_only);
        assert_eq!(cookie.same_site.as_deref(), Some("Strict"));
    }

    #[test]
    fn derives_host_only_domain_and_default_path_from_url() {
        let cookie =
            parse_set_cookie_header("id=value", "https://Api.Example.test:8443/v1/users?id=2")
                .unwrap();
        assert_eq!(cookie.domain, "api.example.test");
        assert!(cookie.host_only);
        assert_eq!(cookie.path, "/v1");
    }

    #[test]
    fn rejects_malformed_cookie_names_and_mismatched_domains() {
        assert!(parse_set_cookie_header("=value", "https://example.test/").is_err());
        assert!(
            parse_set_cookie_header("id=value; Domain=evil.test", "https://example.test/").is_err()
        );
    }

    #[test]
    fn jar_applies_domain_path_secure_and_creation_order_matching() {
        let mut jar = CookieJar::default();
        let headers = [
            HttpHeader::new(
                "Set-Cookie",
                b"root=1; Domain=example.test; Path=/".to_vec(),
            ),
            HttpHeader::new("Set-Cookie", b"scoped=2; Path=/v1".to_vec()),
            HttpHeader::new("Set-Cookie", b"secure=3; Secure; Path=/v1".to_vec()),
            HttpHeader::new("Set-Cookie", b"other=4; Path=/v1".to_vec()),
        ];
        assert!(
            jar.store_response_headers(&headers, "https://api.example.test/v1/login")
                .is_empty()
        );

        let secure_request = jar
            .cookies_for_url("https://api.example.test/v1/items")
            .unwrap();
        assert_eq!(
            secure_request
                .iter()
                .map(|cookie| cookie.name.as_str())
                .collect::<Vec<_>>(),
            ["scoped", "secure", "other", "root"]
        );
        let plain_request = jar
            .cookies_for_url("http://api.example.test/v1/items")
            .unwrap();
        assert_eq!(
            plain_request
                .iter()
                .map(|cookie| cookie.name.as_str())
                .collect::<Vec<_>>(),
            ["scoped", "other", "root"]
        );
        let sibling_path = jar.cookies_for_url("https://api.example.test/v10").unwrap();
        assert_eq!(sibling_path.len(), 1);
        assert_eq!(sibling_path[0].name, "root");
    }

    #[test]
    fn jar_replaces_and_deletes_cookies_using_max_age() {
        let mut jar = CookieJar::default();
        let original = [HttpHeader::new(
            "Set-Cookie",
            b"session=one; Path=/; Max-Age=3600".to_vec(),
        )];
        jar.store_response_headers(&original, "https://example.test/");
        let replacement = [HttpHeader::new(
            "Set-Cookie",
            b"session=two; Path=/; Max-Age=3600".to_vec(),
        )];
        jar.store_response_headers(&replacement, "https://example.test/");
        assert_eq!(
            jar.cookies_for_url("https://example.test/").unwrap()[0].value,
            "two"
        );

        let delete = [HttpHeader::new(
            "Set-Cookie",
            b"session=gone; Path=/; Max-Age=0".to_vec(),
        )];
        jar.store_response_headers(&delete, "https://example.test/");
        assert!(
            jar.cookies_for_url("https://example.test/")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn manual_cookie_updates_validate_and_replace_by_key() {
        let mut jar = CookieJar::default();
        let cookie = HttpCookie {
            name: "session".into(),
            value: "first".into(),
            domain: "Example.Test".into(),
            host_only: true,
            path: "/api".into(),
            expires: None,
            max_age: Some("3600".into()),
            secure: true,
            http_only: true,
            same_site: Some("lAx".into()),
        };
        jar.set_manual(cookie.clone()).unwrap();
        let mut replacement = cookie.clone();
        replacement.value = "second".into();
        jar.set_manual(replacement).unwrap();
        let stored = jar.list();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].domain, "example.test");
        assert_eq!(stored[0].same_site.as_deref(), Some("Lax"));
        assert_eq!(stored[0].value, "second");
    }

    #[test]
    fn manual_cookie_rejects_invalid_scope_and_values_without_mutating_jar() {
        let mut jar = CookieJar::default();
        let mut cookie = HttpCookie {
            name: "session".into(),
            value: "unsafe; value".into(),
            domain: "example.test".into(),
            host_only: true,
            path: "/".into(),
            expires: None,
            max_age: None,
            secure: false,
            http_only: false,
            same_site: None,
        };
        assert!(jar.set_manual(cookie.clone()).is_err());
        cookie.value = "safe".into();
        cookie.domain = "example.test:443".into();
        assert!(jar.set_manual(cookie.clone()).is_err());
        cookie.domain = "example.test".into();
        cookie.path = "relative".into();
        assert!(jar.set_manual(cookie).is_err());
        assert!(jar.list().is_empty());
    }

    #[test]
    fn parses_imf_fixdate_and_asctime_expiration_formats() {
        let mut jar = CookieJar::default();
        let expired = [HttpHeader::new(
            "Set-Cookie",
            b"old=value; Expires=Wed, 21 Oct 2015 07:28:00 GMT".to_vec(),
        )];
        jar.store_response_headers(&expired, "https://example.test/");
        assert!(
            jar.cookies_for_url("https://example.test/")
                .unwrap()
                .is_empty()
        );

        let future = [HttpHeader::new(
            "Set-Cookie",
            b"new=value; Expires=Wed Oct 21 07:28:00 2030".to_vec(),
        )];
        jar.store_response_headers(&future, "https://example.test/");
        assert_eq!(
            jar.cookies_for_url("https://example.test/").unwrap().len(),
            1
        );
    }
}
