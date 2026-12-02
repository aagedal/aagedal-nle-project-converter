use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DraftError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Media probe error: {0}")]
    Probe(String),
    #[error("Transcript parse error ({path}): {message}")]
    Transcript { path: String, message: String },
    #[error("Validation failed with {0} error(s)")]
    ValidationFailed(usize),
    #[error("{0}")]
    Other(String),
}

pub type DraftResult<T> = Result<T, DraftError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: DiagnosticSeverity,
    pub code: String,
    /// JSON-pointer-like path inside the DraftSpec (e.g. `sequences[0].spine[2].out`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub message: String,
}

impl Diagnostic {
    pub fn error(
        code: impl Into<String>,
        path: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: DiagnosticSeverity::Error,
            code: code.into(),
            path,
            message: message.into(),
        }
    }

    pub fn warning(
        code: impl Into<String>,
        path: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: DiagnosticSeverity::Warning,
            code: code.into(),
            path,
            message: message.into(),
        }
    }

    pub fn info(code: impl Into<String>, path: Option<String>, message: impl Into<String>) -> Self {
        Self {
            severity: DiagnosticSeverity::Info,
            code: code.into(),
            path,
            message: message.into(),
        }
    }
}
