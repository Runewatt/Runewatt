//! Handing a song to a speaker without handing it the account.
//!
//! A Subsonic stream address carries the sign-in (`apiKey`, or `u`, `t` and `s`, which is as
//! good as the password for as long as the server accepts it), so it must never reach a
//! speaker, its logs or the network between them. The speaker needs an address Runewatt
//! serves itself instead: short-lived, unguessable, and fetching the music server-side.
//!
//! Plugins can't serve such an address yet: the plugin contract has no media relay. Until the
//! host offers one (the `media-relay` feature), `publish` refuses and nothing is played. All
//! the rest of a play request (the speaker check, the songs, the order) works already, so
//! only this module changes when the relay lands.
use runewatt_plugin_sdk::prelude::*;

/// Why nothing plays yet.
pub const MISSING: &str = "Runewatt can't hand music from your server to a speaker yet: that needs a media relay in Runewatt itself, so the speaker never sees your server's sign-in. Search and browsing work; playing follows in a later Runewatt release.";

/// What the relay fetches for one address it serves.
#[allow(dead_code, reason = "read by the host's relay once it has one")]
pub struct Source<'a> {
    /// The stream address, with its sign-in. Never logged.
    pub url: &'a str,
    /// Fetched over the local network grant (else the internet one).
    pub local: bool,
    /// The file type the address ends in (`flac`, `mp3`, ...).
    pub ext: &'a str,
}

/// Whether the host serves addresses for this plugin.
pub fn available() -> Result<()> {
    Err(Error::unsupported(MISSING))
}

/// An address the speaker can play `source` from, served by Runewatt for a few hours.
pub fn publish(_source: &Source) -> Result<String> {
    Err(Error::unsupported(MISSING))
}
