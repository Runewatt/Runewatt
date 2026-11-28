//! PluginState::new uses StoreLimits{ memory_size(cap), memories(4) }. memory_size is per linear
//! memory; memories(4) is per store. A component with 4 memories gets 4x the advertised cap.
use wasmtime::*;

struct S {
    limits: StoreLimits,
}

#[test]
fn memory_cap_is_per_memory_not_per_plugin() {
    let mut cfg = Config::new();
    cfg.consume_fuel(true); // same engine config as runewatt-plugin-host::manager::engine()
    cfg.max_wasm_stack(1 << 20);
    let engine = Engine::new(&cfg).unwrap();
    let cap: usize = 16 << 20; // manifest memory_mb = 16
    let limits = StoreLimitsBuilder::new()
        .memory_size(cap)
        .memories(4)
        .instances(64)
        .tables(64)
        .table_elements(200_000)
        .trap_on_grow_failure(true)
        .build();
    let mut store = Store::new(&engine, S { limits });
    store.limiter(|s| &mut s.limits);
    store.set_fuel(1_000_000).unwrap();
    // 4 memories, each grown to the full 16 MiB cap (256 pages).
    let m = Module::new(
        &engine,
        r#"(module
            (memory $a 0) (memory $b 0) (memory $c 0) (memory $d 0)
            (func (export "grow") (result i32)
              (i32.add (i32.add (memory.grow $a (i32.const 256)) (memory.grow $b (i32.const 256)))
                       (i32.add (memory.grow $c (i32.const 256)) (memory.grow $d (i32.const 256))))))"#,
    )
    .unwrap();
    let i = Instance::new(&mut store, &m, &[]).unwrap();
    let r = i.get_typed_func::<(), i32>(&mut store, "grow").unwrap().call(&mut store, ()).unwrap();
    let total: usize = (0..4).map(|n| i.get_export(&mut store, ["a","b","c","d"][n]).map(|_| 0).unwrap_or(0)).sum::<usize>();
    let _ = total;
    println!("memory.grow results summed = {r} (0 means all four grows succeeded) -> {} MiB of linear memory under a 16 MiB cap", 4 * 16);
    assert_eq!(r, 0);
}
