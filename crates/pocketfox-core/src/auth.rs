use base64::{Engine as _, engine::general_purpose::STANDARD};

use crate::model::{HttpHeader, NameValue};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum AuthorizationDraft {
    #[default]
    None,
    Bearer {
        token: String,
    },
    Basic {
        username: String,
        password: String,
    },
    ApiKey {
        name: String,
        value: String,
        placement: AuthPlacement,
    },
    Custom {
        name: String,
        value: String,
        placement: AuthPlacement,
    },
    Unsupported {
        kind: String,
        raw: serde_json::Value,
    },
}

pub fn validate_saved_authorization(authorization: &AuthorizationDraft) -> Result<(), String> {
    let require_reference = |value: &str, field: &str| {
        let name = value
            .strip_prefix("{{")
            .and_then(|value| value.strip_suffix("}}"))
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.contains(['{', '}']));
        if name.is_some() {
            Ok(())
        } else {
            Err(format!(
                "saved authorization {field} must be a {{variable}} reference; literal credentials are kept only in the local draft"
            ))
        }
    };
    match authorization {
        AuthorizationDraft::None => Ok(()),
        AuthorizationDraft::Bearer { token } => require_reference(token, "token"),
        AuthorizationDraft::Basic { username, password } => {
            require_reference(username, "username")?;
            require_reference(password, "password")
        }
        AuthorizationDraft::ApiKey { value, .. } => require_reference(value, "API key"),
        AuthorizationDraft::Custom { value, .. } => require_reference(value, "value"),
        AuthorizationDraft::Unsupported { kind, .. } => Err(format!(
            "authorization scheme `{kind}` is unsupported; choose a supported scheme before sending"
        )),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthPlacement {
    Header,
    Query,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PreparedAuthorization {
    pub headers: Vec<HttpHeader>,
    pub query: Vec<NameValue>,
}

pub fn prepare_authorization(draft: &AuthorizationDraft) -> PreparedAuthorization {
    match draft {
        AuthorizationDraft::None => PreparedAuthorization::default(),
        AuthorizationDraft::Bearer { token } => PreparedAuthorization {
            headers: vec![HttpHeader::new(
                "Authorization",
                format!("Bearer {token}").into_bytes(),
            )],
            query: Vec::new(),
        },
        AuthorizationDraft::Basic { username, password } => PreparedAuthorization {
            headers: vec![HttpHeader::new(
                "Authorization",
                format!(
                    "Basic {}",
                    STANDARD.encode(format!("{username}:{password}"))
                )
                .into_bytes(),
            )],
            query: Vec::new(),
        },
        AuthorizationDraft::ApiKey {
            name,
            value,
            placement,
        }
        | AuthorizationDraft::Custom {
            name,
            value,
            placement,
        } => match placement {
            AuthPlacement::Header => PreparedAuthorization {
                headers: vec![HttpHeader::new(name, value.as_bytes().to_vec())],
                query: Vec::new(),
            },
            AuthPlacement::Query => PreparedAuthorization {
                headers: Vec::new(),
                query: vec![NameValue::new(name, value)],
            },
        },
        AuthorizationDraft::Unsupported { .. } => PreparedAuthorization::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::{AuthPlacement, AuthorizationDraft, prepare_authorization};

    #[test]
    fn no_auth_adds_no_fields() {
        assert!(
            prepare_authorization(&AuthorizationDraft::None)
                .headers
                .is_empty()
        );
        assert!(
            prepare_authorization(&AuthorizationDraft::None)
                .query
                .is_empty()
        );
    }

    #[test]
    fn bearer_token_becomes_authorization_header() {
        let prepared = prepare_authorization(&AuthorizationDraft::Bearer {
            token: "abc".to_owned(),
        });
        assert_eq!(prepared.headers[0].name, "Authorization");
        assert_eq!(prepared.headers[0].value, b"Bearer abc");
    }

    #[test]
    fn basic_credentials_are_base64_encoded() {
        let prepared = prepare_authorization(&AuthorizationDraft::Basic {
            username: "user".to_owned(),
            password: "pass".to_owned(),
        });
        assert_eq!(prepared.headers[0].value, b"Basic dXNlcjpwYXNz");
    }

    #[test]
    fn api_key_can_be_added_to_query() {
        let prepared = prepare_authorization(&AuthorizationDraft::ApiKey {
            name: "key".to_owned(),
            value: "secret".to_owned(),
            placement: AuthPlacement::Query,
        });
        assert!(prepared.headers.is_empty());
        assert_eq!(prepared.query[0].name, "key");
        assert_eq!(prepared.query[0].value, "secret");
    }

    #[test]
    fn custom_header_keeps_the_requested_name() {
        let prepared = prepare_authorization(&AuthorizationDraft::Custom {
            name: "X-Token".to_owned(),
            value: "secret".to_owned(),
            placement: AuthPlacement::Header,
        });
        assert_eq!(prepared.headers[0].name, "X-Token");
    }
}
