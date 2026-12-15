//! Handing a song to a speaker without handing it the account.
//!
//! A Subsonic stream address carries the sign-in (`apiKey`, or `u`, `t` and `s`, which is as
//! good as the password for as long as the server accepts it), so it must never reach a
//! speaker, its logs or the network between them. The speaker gets an address Runewatt
//! serves itself instead (`runewatt:media-relay`): unguessable, living only until the song
//! should have played, and fetching the music on the server under this plugin's own network
//! permissions.
use runewatt_plugin_sdk::media_relay;
use runewatt_plugin_sdk::prelude::*;

/// Why nothing plays on a Runewatt without the relay.
pub const MISSING: &str = "This Runewatt can't hand music from your server to a speaker without showing the speaker your server's sign-in. Update Runewatt to play on speakers; search and browsing work meanwhile.";

/// The most addresses Runewatt keeps for the plugin at once (publishing more drops the
/// oldest), so the most songs one play request sends.
pub const MAX_ADDRESSES: usize = 64;

/// How long a song's address lives past the moment it should have finished playing, for
/// pauses and a slow start.
const SLACK_S: u64 = 3 * 3600;
/// The length assumed for a song whose length the server doesn't give.
pub const UNKNOWN_S: u64 = 10 * 60;
/// Songs added to the end of a queue are assumed to start within this many seconds.
pub const QUEUED_AHEAD_S: u64 = 6 * 3600;
/// The longest an address may live.
const MAX_TTL_S: u64 = 86_400;

/// What the relay fetches for one address it serves.
pub struct Source<'a> {
    /// The stream address, with its sign-in. Never logged.
    pub url: &'a str,
    /// Fetched over the local network grant (else the internet one).
    pub local: bool,
    /// The file type the address ends in (`flac`, `mp3`, ...).
    pub ext: &'a str,
    /// When the song should start, in seconds from now (the songs queued before it).
    pub starts_in: u64,
    /// The song's length, if the server gave it.
    pub secs: Option<u64>,
}

/// Whether the host serves addresses for this plugin.
pub fn available() -> Result<()> {
    if runewatt_plugin_sdk::host_info::has_feature("media-relay") { Ok(()) } else { Err(Error::unsupported(MISSING)) }
}

/// How long the address for a song starting in `starts_in` seconds and lasting `secs` lives.
pub fn ttl(starts_in: u64, secs: Option<u64>) -> u32 {
    let end = starts_in.saturating_add(secs.unwrap_or(UNKNOWN_S)).saturating_add(SLACK_S);
    u32::try_from(end.min(MAX_TTL_S)).unwrap_or(u32::MAX)
}

/// The suffix the address ends in: the file type if it's a plain one, else `audio` (the
/// content type the speaker is told comes separately).
fn suffix(ext: &str) -> String {
    let e = ext.to_ascii_lowercase();
    if (1..=8).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()) { e } else { "audio".into() }
}

/// An address the speaker can play `source` from, served by Runewatt.
pub fn publish(source: &Source) -> Result<String> {
    let src = media_relay::Source { url: source.url.to_owned(), headers: vec![], local: source.local };
    media_relay::publish(&src, ttl(source.starts_in, source.secs), &suffix(source.ext))
}

/// Stop serving addresses [`publish`] gave out (a speaker's queue was replaced).
pub fn revoke(addresses: &[String]) {
    for a in addresses {
        media_relay::revoke(a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_live_until_the_song_should_have_played() {
        assert_eq!(ttl(0, Some(200)), 200 + 3 * 3600);
        assert_eq!(ttl(600, None), 600 + 600 + 3 * 3600);
        assert_eq!(ttl(80_000, Some(10_000)), 86_400);
        assert_eq!(ttl(u64::MAX, None), 86_400);
    }

    #[test]
    fn suffixes_are_plain() {
        assert_eq!(suffix("FLAC"), "flac");
        assert_eq!(suffix("mp3"), "mp3");
        assert_eq!(suffix("../x"), "audio");
        assert_eq!(suffix(""), "audio");
        assert_eq!(suffix("waytoolong"), "audio");
    }
}
