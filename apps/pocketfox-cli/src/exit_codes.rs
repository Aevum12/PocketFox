use pocketfox_core::ApplicationError;
use std::{error::Error, fmt};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub(crate) enum ExitCode {
    InternalError = 1,
    InvalidInput = 2,
    FailedAssertions = 3,
    TransportError = 4,
    VariableResolutionError = 5,
    Cancelled = 130,
}

#[derive(Debug)]
pub(crate) struct CliFailure {
    pub(crate) code: ExitCode,
    message: String,
}

impl CliFailure {
    pub(crate) fn new(code: ExitCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn preparation(message: impl Into<String>) -> Self {
        let message = message.into();
        let code = if message.contains("variable resolution failed:") {
            ExitCode::VariableResolutionError
        } else {
            ExitCode::InvalidInput
        };
        Self::new(code, message)
    }
}

impl fmt::Display for CliFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for CliFailure {}

pub(crate) fn classify(error: &(dyn Error + 'static)) -> ExitCode {
    if let Some(error) = error.downcast_ref::<CliFailure>() {
        return error.code;
    }
    if let Some(error) = error.downcast_ref::<ApplicationError>() {
        return match error {
            ApplicationError::InvalidRequest(_) => ExitCode::InvalidInput,
            ApplicationError::Transport(_) => ExitCode::TransportError,
        };
    }
    let message = error.to_string().to_ascii_lowercase();
    if message.starts_with("http transport:") {
        ExitCode::TransportError
    } else if message == "one or more script tests failed" {
        ExitCode::FailedAssertions
    } else if is_input_error(&message) {
        ExitCode::InvalidInput
    } else {
        ExitCode::InternalError
    }
}

fn is_input_error(message: &str) -> bool {
    message.starts_with("usage:")
        || message.starts_with("unknown command")
        || message.starts_with("unknown workspace command")
        || message.starts_with("unknown ")
        || message.starts_with("--")
        || message.starts_with("a ") && message.contains(" must ")
        || message.starts_with("invalid ")
        || message.starts_with("unsupported ")
        || message.contains(" was not found in this collection")
        || message.contains("did not match any saved request")
        || message.contains("cannot be combined")
        || message.contains("must not be empty")
        || message.contains("must be collection-relative")
        || message.contains("not in this workspace")
        || message.contains("could not read body file")
        || message.contains(" requires ")
        || message.contains(" must be ")
}

#[cfg(test)]
mod tests {
    use super::{CliFailure, ExitCode, classify};
    use pocketfox_core::{ApplicationError, RequestValidationError};

    #[test]
    fn classifies_the_stable_cli_error_categories() {
        assert_eq!(
            classify(&CliFailure::new(ExitCode::InvalidInput, "bad option")),
            ExitCode::InvalidInput
        );
        assert_eq!(
            classify(&CliFailure::new(
                ExitCode::FailedAssertions,
                "script assertion failed"
            )),
            ExitCode::FailedAssertions
        );
        assert_eq!(
            classify(&CliFailure::new(ExitCode::TransportError, "request failed")),
            ExitCode::TransportError
        );
        assert_eq!(
            classify(&CliFailure::preparation(
                "variable resolution failed:\n- url: unresolved variable `host`"
            )),
            ExitCode::VariableResolutionError
        );
        assert_eq!(
            classify(&CliFailure::new(ExitCode::InternalError, "internal")),
            ExitCode::InternalError
        );
    }

    #[test]
    fn classifies_core_validation_and_transport_errors() {
        let validation = ApplicationError::InvalidRequest(RequestValidationError {
            field: "url",
            message: "invalid URL".into(),
        });
        let transport = ApplicationError::Transport("connection refused".into());
        assert_eq!(classify(&validation), ExitCode::InvalidInput);
        assert_eq!(classify(&transport), ExitCode::TransportError);
    }

    #[test]
    fn classifies_common_cli_parse_errors_and_unknown_errors() {
        assert_eq!(
            classify(&std::io::Error::other("--timeout-ms must be positive")),
            ExitCode::InvalidInput
        );
        assert_eq!(
            classify(&std::io::Error::other("an unexpected failure")),
            ExitCode::InternalError
        );
    }
}
