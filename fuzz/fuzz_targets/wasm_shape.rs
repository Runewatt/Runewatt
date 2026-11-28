//! The module-shape check runs on untrusted wasm before any compiler: it must never panic,
//! hang or allocate in proportion to declared (rather than actual) sizes.
#![no_main]
use libfuzzer_sys::fuzz_target;
use runewatt_pkg::{ShapeLimits, check_component};

fuzz_target!(|data: &[u8]| {
    let _ = check_component(data, &ShapeLimits::default());
    // Also as a component body: the header plus fuzz bytes reaches the section parsers.
    let mut c = b"\0asm\x0d\0\x01\0".to_vec();
    c.extend_from_slice(data);
    let _ = check_component(&c, &ShapeLimits::default());
    let tight = ShapeLimits {
        max_functions: 4,
        max_br_table_targets: 4,
        max_nesting_depth: 4,
        max_locals: 4,
        ..Default::default()
    };
    let _ = check_component(&c, &tight);
});
