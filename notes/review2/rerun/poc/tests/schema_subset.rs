//! Inside the "safe subset": can an attacker-chosen schema + its own defaults still burn CPU,
//! blow the stack, or allocate a lot during validation?
use runewatt_plugin_host::manager::validate_config;
use serde_json::{Value, json};
use std::time::Instant;

fn run(name: &str, schema: Value, config: Value) {
    let chk = runewatt_pkg::config_schema::check(&schema);
    let size = serde_json::to_vec(&schema).unwrap().len();
    let t = Instant::now();
    let r = validate_config(Some(&schema), &config);
    println!("{name:34} schema={size:>6}B check={:<5} validate {:>9.1?} -> {:?}", chk.is_ok(), t.elapsed(),
        r.map_err(|e| e.to_string().chars().take(110).collect::<String>()));
}

fn props(n: usize, f: impl Fn(usize) -> Value) -> Value {
    Value::Object((0..n).map(|i| (format!("p{i}"), f(i))).collect())
}

#[test]
fn subset() {
    // Rejected shapes (should be refused by check before the validator ever runs).
    run("allOf $ref #", json!({"allOf":[{"$ref":"#"}]}), json!({}));
    run("$defs cycle", json!({"$defs":{"a":{"$ref":"#/$defs/b"},"b":{"$ref":"#/$defs/a"}},"$ref":"#/$defs/a"}), json!({}));
    run("patternProperties", json!({"type":"object","patternProperties":{"(a|a)*b":{"type":"string"}}}), json!({}));
    let mut deep = json!({"type":"string"});
    for _ in 0..60 { deep = json!({"type":"object","properties":{"x": deep}}); }
    run("deep nesting 60", deep, json!({}));
    run("huge enum 5000", json!({"type":"object","properties":{"e":{"type":"string","enum": (0..5000).map(|i| json!(i.to_string())).collect::<Vec<_>>()}}}), json!({}));

    // In-subset: catastrophic patterns over attacker-chosen defaults (string arrays).
    let evil = "^(a|a|aa)*(a|a|aa)*(a|a|aa)*$";
    let arr: Vec<Value> = (0..40).map(|_| json!(format!("{}b", "a".repeat(40)))).collect();
    let s = json!({"type":"object","properties": props(8, |_| json!({"type":"array","items":{"type":"string","pattern": evil},"default": arr}))});
    let n = serde_json::to_vec(&s).unwrap().len();
    println!("(subset schema bytes {n})");
    let cfg = json!({"p0": arr, "p1": arr, "p2": arr, "p3": arr, "p4": arr, "p5": arr, "p6": arr, "p7": arr});
    run("8x40 strings x evil pattern", s, cfg);

    // fancy-regex specific: backrefs/lookaround force the backtracking VM.
    let fancy = r"^(?=(a+)+b)\1*$";
    let arr2: Vec<Value> = (0..60).map(|_| json!("a".repeat(28))).collect();
    let s2 = json!({"type":"object","properties": props(4, |_| json!({"type":"array","items":{"type":"string","pattern": fancy}}))});
    run("fancy lookahead+backref", s2, json!({"p0": arr2, "p1": arr2, "p2": arr2, "p3": arr2}));

    // Pattern compile cost within 256 chars.
    for p in [r"(?:(?:(?:a{100}){100}){100})", r"(?=(?:(?:a{200}){200}){200})x", r"\w{1000}\w{1000}\w{1000}", r"(\1|a){1000}"] {
        run(&format!("compile {p}"), json!({"type":"object","properties":{"s":{"type":"string","pattern": p}}}), json!({"s": "a"}));
    }

    // format: regex under draft-07 ($schema is allowed): the *instance* becomes a regex.
    for draft in ["http://json-schema.org/draft-07/schema#", "https://json-schema.org/draft/2020-12/schema"] {
        let nested = format!("{}a{}", "(".repeat(5000), ")".repeat(5000));
        let s = json!({"$schema": draft, "type":"object","properties":{"r":{"type":"string","format":"regex"}}});
        run(&format!("format:regex nested5000 {}", &draft[..30]), s.clone(), json!({"r": nested}));
        let big = format!("(?:{}){{1000}}", "a{1000}");
        run(&format!("format:regex size {}", &draft[..30]), s, json!({"r": big}));
    }
    // uniqueItems over a 60 KB admin config (64 KiB cap).
    let items: Vec<Value> = (0..12000).map(|i| json!(i)).collect();
    run("uniqueItems 12k numbers", json!({"type":"object","properties":{"u":{"type":"array","items":{"type":"number"},"uniqueItems":true}}}), json!({"u": items}));
}
