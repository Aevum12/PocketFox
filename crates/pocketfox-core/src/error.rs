use std::fmt;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestValidationError {
    pub field: &'static str,
    pub message: String,
}

impl fmt::Display for RequestValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for RequestValidationError {}

#[derive(Debug)]
pub enum ApplicationError {
    InvalidRequest(RequestValidationError),
    Transport(String),
}

impl fmt::Display for ApplicationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRequest(error) => error.fmt(formatter),
            Self::Transport(message) => write!(formatter, "HTTP transport: {message}"),
        }
    }
}

impl std::error::Error for ApplicationError {}
