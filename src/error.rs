use thiserror::Error;

#[derive(Error, Debug)]
pub enum SsgError {
    #[error("Configuration error: {0}")]
    Config(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("XML parse error: {0}")]
    XmlParse(String),
    #[error("RELAX NG validation error: {0}")]
    SchemaValidation(String),
    #[error("Markdown error: {0}")]
    Markdown(String),
    #[error("Template error: {0}")]
    Template(String),
    #[error("Asset error: {0}")]
    Asset(String),
    #[error("Security violation: {0}")]
    Security(String),
    #[error("Path traversal attempt: {0}")]
    PathTraversal(String),
    #[error("Feature disabled: {0}")]
    FeatureDisabled(String),
}

pub type Result<T> = std::result::Result<T, SsgError>;
