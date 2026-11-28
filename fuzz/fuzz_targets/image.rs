//! Theme-pack images: sniffing, header checks and the decode + re-encode pipeline that every
//! image goes through on install. The first byte picks the file name.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&sel, bytes)) = data.split_first() else { return };
    let path =
        ["assets/a.png", "assets/a.webp", "assets/a.jpg", "assets/a.jpeg", "assets/a.svg", "assets/a.gif", "assets/a"]
            [sel as usize % 7];
    let _ = runewatt_pkg::theme_pack::sniff(path, bytes);
    let _ = runewatt_pkg::theme_pack::check_image_header(path, bytes);
    if let Ok(p) = runewatt_pkg::theme_pack::process_image(path, bytes) {
        // Whatever we emit must itself pass the pipeline.
        let ext = match p.content_type {
            "image/png" => "png",
            "image/webp" => "webp",
            _ => "jpg",
        };
        let out = format!("assets/out.{ext}");
        runewatt_pkg::theme_pack::process_image(&out, &p.bytes).expect("re-encoded image must re-process");
    }
});
