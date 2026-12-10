//! E-ink frames for Runewatt.
//!
//! - [`render`]: fit a photo to a panel and reduce it to the panel's colors (black and white,
//!   4 or 16 grays, the six Spectra inks, or full color), dithered so it keeps its shading.
//! - [`text`]: headings and paragraphs for screens that aren't photos.
//! - [`board`]: a dashboard screen of readings (the weather, doors, temperatures).
//! - [`trmnl`]: the TRMNL device protocol, so TRMNL frames can use Runewatt as their server.
//! - [`oepl`]: the OpenEPaperLink access point's HTTP API, for pushing pictures to e-ink tags.
//!
//! There's no common standard for e-ink frames. TRMNL's open protocol is the nearest thing:
//! its own frames, and DIY ones running its firmware, poll a server for a picture. Other frames
//! (ESPHome's `online_image`, Inkplate, ...) fetch a picture from a URL, which the same
//! renderer serves.

pub mod board;
pub mod oepl;
pub mod render;
pub mod text;
pub mod trmnl;
