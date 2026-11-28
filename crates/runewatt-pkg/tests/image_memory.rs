//! v0.3 review L9: re-encoding a theme-pack image must stay inside a fixed memory budget.
//! `resize` used to allocate an f32 intermediate of width × new height (about 125 MB for a
//! 4096² input) that `image::Limits` didn't cover.
//!
//! Its own test binary, because it swaps in a counting global allocator.
#![allow(unsafe_code, reason = "a counting allocator that forwards to System")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;
static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let now = NOW.fetch_add(l.size(), Relaxed) + l.size();
            PEAK.fetch_max(now, Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        NOW.fetch_sub(l.size(), Relaxed);
    }
}

#[global_allocator]
static A: Counting = Counting;

#[test]
fn largest_image_stays_within_budget() {
    let dim = runewatt_pkg::theme_pack::MAX_IMAGE_DIM;
    // A gradient, so it compresses under the file limit but isn't trivially uniform.
    let img = image::RgbaImage::from_fn(dim, dim, |x, y| image::Rgba([(x / 16) as u8, (y / 16) as u8, 128, 255]));
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    drop(img);
    assert!(png.len() <= runewatt_pkg::theme_pack::MAX_IMAGE_FILE_BYTES, "{} bytes", png.len());

    let base = NOW.load(Relaxed);
    PEAK.store(base, Relaxed);
    let out = runewatt_pkg::theme_pack::process_image("assets/big.png", &png).unwrap();
    let peak = PEAK.load(Relaxed) - base;
    assert_eq!(out.width.max(out.height), runewatt_pkg::theme_pack::OUTPUT_LONG_EDGE);

    // The decoded RGBA8 image is 64 MiB; the output and the encoder's buffers are another
    // ~30 MiB. The old f32 intermediate alone was 120 MiB.
    let budget = 112 << 20;
    assert!(peak < budget, "peak {} MiB, budget {} MiB", peak >> 20, budget >> 20);
}
