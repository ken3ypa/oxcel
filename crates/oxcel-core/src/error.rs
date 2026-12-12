use thiserror::Error;

/// Errors returned while rendering an XLSX template package.
#[derive(Debug, Error)]
pub enum TemplateError {
    /// Input bytes could not be opened as a valid ZIP/OOXML archive.
    #[error("Invalid xlsx zip: {0}")]
    InvalidZip(String),
    /// Template expansion, XML rewriting, or limit validation failed.
    #[error("{0}")]
    Render(String),
    /// Strict data-loss guard rejected a cell value (e.g., string truncation).
    #[error("{0}")]
    DataLoss(String),
}

impl From<String> for TemplateError {
    fn from(msg: String) -> Self {
        Self::Render(msg)
    }
}

/// Errors returned while opening a workbook from a file path or byte buffer.
#[derive(Debug, Error)]
pub enum OpenError {
    /// Caller explicitly requested an unrecognized spreadsheet format.
    #[error("{0}")]
    UnsupportedFormat(String),
    /// File I/O, decryption, ZIP preflight, or workbook parsing failed.
    #[error("{0}")]
    IoOrFormat(String),
}
