//! Addresses a speaker can play a plugin's media from, without the plugin's credentials in
//! them. Declare `runewatt:media-relay@0.1.0` in the manifest's `extensions`, and check
//! `host_info::has_feature("media-relay")` before relying on it.
//!
//! The server fetches the source under the plugin's own grants (`lan:http` for a local source,
//! `network:http` and `network.allow` otherwise), passes the speaker's `Range` on, follows no
//! redirects and serves only `audio/*` and `image/*`. The source address and headers stay on
//! the server.

/// What a relay address plays.
#[derive(Clone)]
pub struct Source {
    /// An http:// or https:// address; it may carry credentials in its query.
    pub url: String,
    /// `Authorization`, `Cookie` or `X-API-Key` headers, at most 8.
    pub headers: Vec<(String, String)>,
    /// Reach it through the plugin's `lan:http` grants rather than the internet allowlist.
    pub local: bool,
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Source").field("local", &self.local).finish_non_exhaustive()
    }
}

/// An absolute address speakers can fetch `source` from for `ttl` seconds (1 to 86400), ending
/// in `.{suffix}` (1 to 8 lowercase letters or digits). A plugin holds at most 64: publishing
/// another drops its oldest. They all stop when the plugin stops or is reconfigured.
pub fn publish(source: &Source, ttl: u32, suffix: &str) -> crate::Result<String> {
    use crate::bindings::runewatt::media_relay::media_relay as w;
    let source = w::Source { url: source.url.clone(), headers: source.headers.clone(), local: source.local };
    w::publish(&source, ttl, suffix).map_err(crate::Error::msg)
}

/// Stop serving an address [`publish`] returned.
pub fn revoke(url: &str) {
    crate::bindings::runewatt::media_relay::media_relay::revoke(url);
}
