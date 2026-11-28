//! Real heap vs runewatt's memcost estimate, per attribute shape (each near the 2048-node cap).
use runewatt_plugin_host::memcost::json_cost;
use serde_json::Value;

fn rss() -> usize {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    s.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<usize>().ok()).unwrap() * 1024
}

fn measure(name: &str, text: String) {
    if std::env::var("SHAPE").map(|v| !name.starts_with(&v)).unwrap_or(false) { return; }
    let one: Value = serde_json::from_str(&text).unwrap();
    let (est, nodes) = json_cost(&one);
    let n = 2000;
    // parsed copies (as the host parses plugin JSON) and clones (as stored/copied later)
    let before = rss();
    let parsed: Vec<Value> = (0..n).map(|_| serde_json::from_str(&text).unwrap()).collect();
    let mid = rss();
    let clones: Vec<Value> = (0..n).map(|_| one.clone()).collect();
    let after = rss();
    let (p, c) = ((mid - before) / n, (after - mid) / n);
    println!("{name:32} text={:>6}B nodes={nodes:>5} est={est:>7}B  real parsed={p:>7}B ({:.2}x)  clone={c:>7}B ({:.2}x)  est/text={:.1}",
        text.len(), p as f64 / est as f64, c as f64 / est as f64, est as f64 / text.len() as f64);
    std::hint::black_box((parsed, clones));
}

#[test]
fn shapes() {
    let j = |v: Vec<String>, open: &str, close: &str| format!("{{\"a\":{open}{}{close}}}", v.join(","));
    measure("ints [0,0,..] x2000", j((0..2000).map(|i| (i % 10).to_string()).collect(), "[", "]"));
    measure("1-key objects [{\"a\":0}] x1000", j((0..1000).map(|_| "{\"a\":0}".into()).collect(), "[", "]"));
    measure("2-key objects x680", j((0..680).map(|_| "{\"a\":0,\"b\":1}".into()).collect(), "[", "]"));
    measure("flat object 2000 short keys", j((0..2000).map(|i| format!("\"{i}\":0")).collect(), "{", "}"));
    measure("1-char strings x2000", j((0..2000).map(|_| "\"x\"".into()).collect(), "[", "]"));
    measure("[[0]] x1000", j((0..1000).map(|_| "[0]".into()).collect(), "[", "]"));
    measure("[[]] x2000", j((0..2000).map(|_| "[]".into()).collect(), "[", "]"));
    measure("[{}] x2000", j((0..2000).map(|_| "{}".into()).collect(), "[", "]"));
    measure("floats 1.5e300 x2000", j((0..2000).map(|_| "1.5e300".into()).collect(), "[", "]"));
    measure("unicode-escaped 7-char strs x2000", j((0..2000).map(|_| "\"\\u00e9\\u00e9\\u00e9\\u00e9\\u00e9\\u00e9\\u00e9\"".into()).collect(), "[", "]"));
    let mut nest = String::from("0");
    for _ in 0..120 { nest = format!("{{\"a\":{nest}}}"); }
    measure("nested objects x16 of depth 120", j((0..16).map(|_| nest.clone()).collect(), "[", "]"));
}
