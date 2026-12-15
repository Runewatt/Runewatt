# Spotify

Spotify on your Spotify Connect devices, through Spotify's Web API: a media player with what is playing (title, artist or show, album, album art, length and position, the playlist it came from), the device it plays on, volume, shuffle and repeat. With Spotify Premium it also plays, pauses, skips, seeks, sets the volume, moves playback to another device, and starts playlists, albums, songs and podcast episodes, from the player card or from the **Play on Spotify** page, which searches Spotify and lists your own playlists.

- Package id: `runewatt.spotify`
- Domain: `spotify`
- Core contract only (`network:http`); no LAN access. Album art shows on the card with a Runewatt server newer than v0.9.57, which fetches it from Spotify's image servers.

## Setup

Spotify only lets an app you register yourself sign in, so you make a developer app and give Runewatt its Client ID. Sign-in is the Authorization Code flow with PKCE: there is no client secret, and nothing goes through a third party.

1. Open [Spotify's developer dashboard](https://developer.spotify.com/dashboard), sign in with the account that will own the app, and choose **Create app**. Name and description are up to you.
2. Under **Redirect URIs** add exactly `http://127.0.0.1:8888/callback`, tick **Web API**, accept the terms and save. Spotify accepts HTTPS addresses, or plain HTTP only on a loopback address with a port (`127.0.0.1` or `[::1]`); it refuses `localhost`. Nothing has to answer at the address: you copy it back by hand. To use another address, register it and enter the same text under **Redirect URI**.
3. Open the app's settings and copy its **Client ID** into the plugin's **Client ID** setting, and save. The app's owner can sign in; anyone else's Spotify account must first be added under **User Management** in the app (Spotify caps how many).
4. Choose **Start sign-in**, open the Spotify link and agree. The browser then goes to the redirect address and shows an error page: copy the whole address from the address bar (it has `code=` and `state=` in it).
5. Paste it into **Callback URL** (kept like a password), save, and choose **Finish sign-in** within 10 minutes. The player appears, with your Spotify Connect devices as its sources.

**Default device** (optional) names the device to start playback on when nothing is playing; empty means the last device that played. **Refresh while playing** sets how often what is playing is read while music plays (5 to 120 seconds, default 10). **Test connection** reads Spotify again and checks Premium again.

## Free and Premium

Spotify decides this, not Runewatt:

- **The developer app's owner must have Premium.** Since February 2026 Spotify's free (Development Mode) apps require the owner's account to have Premium, with a small number of allowed users added by hand.
- **Controlling playback needs Premium.** Every Web API command (play, pause, skip, seek, volume, shuffle, repeat, moving playback, starting something) answers `403 PREMIUM_REQUIRED` for a free account. Spotify no longer says up front whether an account has Premium, so the plugin finds out on the first command: from then on the player shows what plays with no controls, and the connection sensor says why. **Test connection** or signing in again tries once more.
- **Reading works on both**: what plays and where, the device list, search and your playlists.

## Notes

- **status**: functional prototype with native unit tests and harness tests against a fake Spotify; not yet tried against a live account.
- **entities**: `media_player.spotify` (unique id `player`) on a "Spotify" device, and a `connection` diagnostic sensor (`connected`, `needs_setup`, `needs_pairing`, `unavailable`) that the Setup panel reads. The player is `idle` when nothing plays, else `playing` or `paused`, and `unavailable` while Spotify can't be reached. Attributes follow the other media players: `source` and `source_list` (the Connect devices), `volume_level`, `shuffle`, `repeat` (`off`, `all`, `one`), `media_title`, `media_artist`, `media_album_name`, `media_series_title` (a podcast's show), `media_content_id` (the `spotify:` URI), `media_content_type` (`music`, `podcast`), `entity_picture`, `media_duration`, `media_position` and `media_position_updated_at`, `media_playlist` and `app_name`. An advertisement shows as "Advertisement". `supported_features` follows what Spotify allows right now (`actions.disallows`, a restricted device, a device without volume control), and is 0 on a free account.
- **services**: `media_player.media_play`, `media_pause`, `media_play_pause`, `media_next_track`, `media_previous_track`, `media_seek`, `volume_set`, `volume_up` and `volume_down` (5 % steps), `shuffle_set`, `repeat_set`, `select_source` (moves playback with `PUT /me/player`, keeping it playing if it was) and `play_media`. `play_media` takes a `spotify:` URI or an `open.spotify.com` link to a track, episode, album, playlist, artist or show; `enqueue: add` or `next` queues a track or episode instead. A command with no active device is sent to the default device, else the last one, and retried there once if Spotify answers `NO_ACTIVE_DEVICE`. `spotify.search {query}` (used by the page) lists your playlists for an empty query, else your matching playlists followed by Spotify's songs, albums, artists and playlists; `spotify.play {id}` plays one. `spotify.authorize`, `spotify.finish` and `spotify.test_connection` are the Setup panel's buttons.
- **polling**: Spotify's Web API pushes nothing, so `GET /me/player` is read every **Refresh while playing** seconds while playing, and just after the current song should end; every 30 seconds while paused; every minute when idle, and every 2 minutes after 10 idle minutes. The device list is read every 5 minutes, and 1.5 seconds after each command. Your playlists are kept for 5 minutes, and a playlist's name is looked up once.
- **rate limits**: a `429` is waited out for its `Retry-After` (5 seconds when it has none) before anything else is sent. A used-up quota (`QUOTA_EXCEEDED`) waits at least a minute and says so on the connection sensor. Other failures retry after 10 seconds, doubling to 5 minutes, with the player unavailable meanwhile.
- **tokens**: kept in the plugin's private storage, refreshed a minute before they end (keeping the refresh token when Spotify doesn't send a new one), and deleted when Spotify refuses them or when the Client ID or Redirect URI changes. Sign-in state is 32 random bytes, the PKCE verifier 48, both single-use and good for 10 minutes; the callback must come back to the registered redirect address with the same state. Tokens, codes and the callback are never logged.
- **album art**: Spotify's cover art is on `i.scdn.co` (and a few other Spotify image hosts), listed under the plugin's network allowlist. The web app can't load pictures from other sites, so Runewatt's server fetches the picture for the card, only from an HTTPS address on the plugin's granted allowlist, through the plugin's own internet client.
- **devices**: Spotify lists only devices that are on and reachable for the account: a phone, computer or web player with Spotify open, and speakers and TVs with Spotify Connect (Sonos, Cast devices and many TVs). Some speakers only appear after a Spotify app on the same network has seen them recently. A restricted device shows what plays but takes no playback commands; playback can still be moved to another device.
- **why not the Spotify embed**: Spotify's web player embed (`open.spotify.com/embed`) plays in the browser tab, not on your speakers; it needs a Spotify login in that browser (third-party cookies) for more than 30-second previews; and it runs Spotify's own scripts in a frame. Runewatt's pages allow neither frames nor scripts from other sites, and plugins can't ship browser code, so this plugin drives Spotify Connect instead.
- **not yet**: transferring the queue's contents, liking songs, browsing albums or artists beyond search, and podcasts' resume points.
- **reference**: Spotify Web API reference (Player: Get Playback State, Get Available Devices, Start/Resume Playback, Pause, Skip, Seek, Set Volume, Toggle Shuffle, Set Repeat Mode, Transfer Playback, Add to Queue; Playlists: Get Current User's Playlists, Get Playlist; Search), the Authorization Code with PKCE tutorial, the redirect URI and rate limit concept pages, and the Web API changelog (February, July and December 2026).

## Testing

Unit tests: `cargo test --target <host triple> -p spotify --lib` in `plugins/`. Deterministic tests against a fake Spotify: `cargo test -p runewatt-plugin-harness --test plugins spotify::`
