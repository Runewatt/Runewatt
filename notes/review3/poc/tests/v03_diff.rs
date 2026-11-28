//! Differential: run the Rust validators over the same cases as review3/ts/run.mjs.
use serde_json::{Map, Value};
#[test]
fn rust_vs_ts() {
    let dir = "/home/claude/review3/ts";
    let read = |f: &str| -> Map<String, Value> { serde_json::from_str(&std::fs::read_to_string(format!("{dir}/{f}")).unwrap()).unwrap() };
    let mut out = Map::new();
    for (k, v) in read("theme_cases.json") {
        out.insert(k, Value::from(match runewatt_pkg::dashboard_theme::validate_theme(&v, None) { Ok(_) => "ACCEPT".into(), Err(e) => format!("REJECT {}", e[0]) }));
    }
    for (k, v) in read("theme_raw.json") {
        let v: Value = serde_json::from_str(v.as_str().unwrap()).unwrap();
        out.insert(k, Value::from(match runewatt_pkg::dashboard_theme::validate_theme(&v, None) { Ok(_) => "ACCEPT".into(), Err(e) => format!("REJECT {}", e[0]) }));
    }
    for (k, v) in read("dash_cases.json") {
        out.insert(k, Value::from(match runewatt_pkg::dashboard::validate_dashboard(&v) { Ok(_) => "ACCEPT".into(), Err(e) => format!("REJECT {}", e[0]) }));
    }
    let ts = read("ts_results.json");
    let mut diffs = 0;
    for (k, r) in &out {
        let t = ts[k].as_str().unwrap();
        let (ra, ta) = (r.as_str().unwrap().starts_with("ACCEPT"), t.starts_with("ACCEPT"));
        if ra != ta {
            diffs += 1;
            println!("DISAGREE {k}: rust={r} | ts={t}");
        }
    }
    println!("{diffs} disagreements");
}
