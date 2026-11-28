//! Print the module-shape report for components: `cargo run -p runewatt-pkg --example wasm_shape -- a.wasm b.rwp`
fn main() {
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).expect("read");
        let wasm = if path.ends_with(".rwp") {
            let pkg = runewatt_pkg::Package::from_bytes(&bytes, &Default::default()).expect("package");
            pkg.wasm().to_vec()
        } else {
            bytes
        };
        if wasm.is_empty() {
            println!("{path}: no component (a theme pack)");
            continue;
        }
        let limits = runewatt_pkg::ShapeLimits { max_component_bytes: usize::MAX, ..Default::default() };
        let unlimited = runewatt_pkg::ShapeLimits {
            max_core_modules: usize::MAX,
            max_component_depth: usize::MAX,
            max_component_imports: usize::MAX,
            max_component_exports: usize::MAX,
            max_functions: usize::MAX,
            max_function_body_bytes: usize::MAX,
            max_locals: u64::MAX,
            max_function_operators: usize::MAX,
            max_code_bytes: usize::MAX,
            max_br_table_targets: u32::MAX,
            max_nesting_depth: usize::MAX,
            max_imports: usize::MAX,
            max_exports: usize::MAX,
            max_memories: usize::MAX,
            max_tables: usize::MAX,
            max_types: usize::MAX,
            max_globals: usize::MAX,
            max_data_segments: usize::MAX,
            max_data_bytes: usize::MAX,
            max_element_segments: usize::MAX,
            ..limits
        };
        match runewatt_pkg::check_component(&wasm, &unlimited) {
            Ok(r) => {
                let verdict = match runewatt_pkg::check_component(&wasm, &runewatt_pkg::ShapeLimits::default()) {
                    Ok(_) => "passes default caps".to_string(),
                    Err(e) => format!("REFUSED by default caps: {e}"),
                };
                println!("{path}: {verdict}\n  {}", serde_json::to_string(&r).unwrap());
            }
            Err(e) => println!("{path}: ERROR {e}"),
        }
    }
}
