use thiserror::Error;

#[derive(Debug, Error)]
pub enum TemplateError {
    #[error("Invalid xlsx zip: {0}")]
    InvalidZip(String),
    #[error("{0}")]
    Render(String),
}

impl From<String> for TemplateError {
    fn from(msg: String) -> Self {
        Self::Render(msg)
    }
}

#[derive(Debug, Error)]
pub enum OpenError {
    #[error("{0}")]
    UnsupportedFormat(String),
    #[error("{0}")]
    IoOrFormat(String),
}
