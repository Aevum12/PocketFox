use std::collections::BTreeMap;

use serde_json::json;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NetworkEvent {
    pub timestamp_unix_ms: u128,
    pub correlation_id: String,
    pub level: NetworkEventLevel,
    pub component: NetworkEventComponent,
    pub message: String,
    pub fields: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetworkEventLevel {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetworkEventComponent {
    Validation,
    Runner,
    Script,
    Assertion,
    Transport,
    Storage,
}

impl NetworkEvent {
    pub(crate) fn new(
        correlation_id: &str,
        level: NetworkEventLevel,
        component: NetworkEventComponent,
        message: impl Into<String>,
    ) -> Self {
        Self {
            timestamp_unix_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            correlation_id: correlation_id.to_owned(),
            level,
            component,
            message: message.into(),
            fields: BTreeMap::new(),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        json!({
            "schema_version": 1,
            "timestamp_unix_ms": self.timestamp_unix_ms,
            "correlation_id": self.correlation_id,
            "level": match self.level {
                NetworkEventLevel::Info => "info",
                NetworkEventLevel::Warning => "warning",
                NetworkEventLevel::Error => "error",
            },
            "component": match self.component {
                NetworkEventComponent::Validation => "validation",
                NetworkEventComponent::Runner => "runner",
                NetworkEventComponent::Script => "script",
                NetworkEventComponent::Assertion => "assertion",
                NetworkEventComponent::Transport => "transport",
                NetworkEventComponent::Storage => "storage",
            },
            "message": self.message,
            "fields": self.fields,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_json_has_a_versioned_shape_without_request_payload_fields() {
        let event = NetworkEvent::new(
            "execution-1",
            NetworkEventLevel::Info,
            NetworkEventComponent::Transport,
            "HTTP response received",
        );
        let json = event.to_json();
        assert_eq!(json["schema_version"], 1);
        assert_eq!(json["correlation_id"], "execution-1");
        assert_eq!(json["component"], "transport");
        assert!(json.get("body").is_none());
        assert!(json.get("headers").is_none());
        assert!(json.get("url").is_none());
    }

    #[test]
    fn storage_events_use_the_versioned_component_name() {
        let event = NetworkEvent::new(
            "execution-2",
            NetworkEventLevel::Info,
            NetworkEventComponent::Storage,
            "execution history recorded",
        );
        assert_eq!(event.to_json()["component"], "storage");
    }
}
