use thiserror::Error;

/// IO-specific errors
#[derive(Debug, Error)]
pub enum IoError {
    #[error("I/O error from file {0}")]
    Io(#[from] std::io::Error),

    #[error("Error parsing RINEX file: {0}")]
    RinexParse(String),

    #[error("RINEX file contains unexpected data type (e.g. OBS instead of NAV)")]
    UnexpectedRinexType,

    #[error("Invalid or incomplete RINEX header: {0}")]
    InvalidHeader(String),
}
