//! Read-only P2/P2S protocol building blocks. See README.md for reviewed sources and limits.
pub mod alarm;
pub mod discovery;
pub mod peripheral;
pub mod rpc;
pub mod status;
pub mod wire;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    TooLarge,
    TooManyFrames,
    InvalidJson,
    InvalidResponse,
    InvalidRequest,
    InvalidStatus,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::TooLarge => "xTool response exceeds the size limit",
            Self::TooManyFrames => "xTool sent too many frames in one read",
            Self::InvalidJson => "xTool returned invalid JSON",
            Self::InvalidResponse => "xTool returned an invalid response envelope",
            Self::InvalidRequest => "Invalid xTool monitoring request",
            Self::InvalidStatus => "xTool returned an invalid status snapshot",
        })
    }
}
impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
