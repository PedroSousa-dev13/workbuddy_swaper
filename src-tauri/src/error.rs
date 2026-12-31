use serde::Serialize;
use std::fmt;

/// Erro de domínio devolvido aos comandos Tauri e à CLI.
/// `code` é estável e consumido pela UI; `message` é sempre em PT-PT.
#[derive(Debug, Clone, Serialize)]
pub struct AppError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }

    pub fn with_details(mut self, details: impl Into<String>) -> Self {
        self.details = Some(details.into());
        self
    }

    pub fn io(context: impl fmt::Display, err: impl fmt::Display) -> Self {
        Self::new("io_error", format!("{context}: {err}"))
    }

    pub fn vault_locked() -> Self {
        Self::new(
            "vault_locked",
            "O cofre está bloqueado. Introduza a frase-passe para continuar.",
        )
    }

    pub fn busy() -> Self {
        Self::new(
            "operation_in_progress",
            "Já existe uma operação em curso. Aguarde que termine.",
        )
    }

    pub fn not_found(what: impl fmt::Display) -> Self {
        Self::new("not_found", format!("{what} não encontrado."))
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_input", message)
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(value: std::io::Error) -> Self {
        Self::new("io_error", value.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(value: serde_json::Error) -> Self {
        Self::new("serialization_error", value.to_string())
    }
}

impl From<walkdir::Error> for AppError {
    fn from(value: walkdir::Error) -> Self {
        Self::new("io_error", value.to_string())
    }
}
