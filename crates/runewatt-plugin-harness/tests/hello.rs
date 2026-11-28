use runewatt_harness::*;
use std::time::Duration;

#[test]
fn hello_registers_and_ticks() {
    let mut h = Harness::new("hello").build().unwrap();
    h.init().unwrap();
    let id = h.find("sensor", "greeting");
    assert_eq!(h.state(&id).state, "hello");
    h.advance(Duration::from_secs(125)).unwrap();
    assert_eq!(h.state(&id).state, "still here");
    assert_eq!(h.attr(&id, "ticks"), json!(2));
    assert!(h.core_only(), "imports: {:?}", h.imports());
    println!("imports: {:#?}", h.imports());
}
