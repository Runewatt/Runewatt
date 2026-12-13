//! Bounded GET response streaming using the existing `network:http` permission.
//! Declare `runewatt:http-stream@0.1.0`. No redirects are followed. Dropping the
//! response closes it; reconfiguration also invalidates open responses.
use crate::bindings::runewatt::http_stream::http_stream as host;
use crate::{Error, Result};
pub use host::ResponseHead;
use std::time::Duration;

pub struct Response(host::Response);
impl Response {
    pub fn open(url: &str, headers: &[(String, String)], timeout: Duration) -> Result<Self> {
        host::Response::open(url, headers, timeout.as_millis().min(u32::MAX as u128) as u32)
            .map(Self)
            .map_err(Error::msg)
    }
    pub fn head(&self) -> ResponseHead {
        self.0.head()
    }
    /// None: EOF. Some(empty): no data before timeout. Maximum wait: one second.
    pub fn read(&self, max_bytes: u32, timeout: Duration) -> Result<Option<Vec<u8>>> {
        self.0.read(max_bytes, timeout.as_millis().min(1000) as u32).map_err(Error::msg)
    }
}
