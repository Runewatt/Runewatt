//! Estimates of what plugin-supplied JSON costs in **host heap**, once parsed.
//!
//! Budgets used to be charged by JSON text length, but the host keeps attributes
//! as `serde_json::Value` trees. With `preserve_order` every `Value` is ~80
//! bytes, so `[0,0,0,...]` costs ~40x its text size; v0.2's gate review pinned
//! +2.6 GiB while every counter stayed under its limit (finding H1-a). Charging
//! this estimate instead makes the budgets mean real memory.

use serde_json::Value;

/// Size of one `serde_json::Value` slot (depends on serde_json's features).
pub fn value_size() -> usize {
    size_of::<Value>()
}

/// Per object entry beyond the `Value` itself: the key `String`, the stored hash,
/// and the hash-index slot (IndexMap with `preserve_order`; a BTreeMap node is
/// comparable).
const ENTRY_OVERHEAD: usize = 24 + 8 + 16;
/// malloc rounds every allocation up and adds a header.
const ALLOC_OVERHEAD: usize = 16;

/// Estimated heap bytes held by `v` (including its own slot), plus its node count.
///
/// Iterative, so a deeply nested document can't overflow the stack.
pub fn json_cost(v: &Value) -> (usize, usize) {
    let vs = value_size();
    let mut bytes = vs;
    let mut nodes = 0usize;
    let mut stack = vec![v];
    while let Some(v) = stack.pop() {
        nodes += 1;
        match v {
            Value::String(s) => {
                if s.capacity() > 0 {
                    bytes += s.capacity() + ALLOC_OVERHEAD;
                }
            }
            Value::Array(a) => {
                if a.capacity() > 0 {
                    bytes += a.capacity() * vs + ALLOC_OVERHEAD;
                }
                stack.extend(a.iter());
            }
            Value::Object(m) => {
                // Hash tables keep ~12.5% headroom and grow by doubling: charge 1.5x.
                let entries = m.len() + m.len() / 2;
                bytes += entries * (vs + ENTRY_OVERHEAD) + ALLOC_OVERHEAD * 2;
                for (k, v) in m {
                    if !k.is_empty() {
                        bytes += k.len() + ALLOC_OVERHEAD;
                    }
                    stack.push(v);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
    (bytes, nodes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn small_number_arrays_cost_far_more_than_their_text() {
        let arr: Value = serde_json::from_str(&format!("[{}]", vec!["0"; 7290].join(","))).unwrap();
        let text = 7290 * 2;
        let (cost, nodes) = json_cost(&arr);
        assert_eq!(nodes, 7291);
        assert!(cost >= 7290 * value_size(), "{cost}");
        assert!(cost > 20 * text, "cost {cost} vs text {text}");
    }

    #[test]
    fn strings_cost_about_their_length() {
        let v = json!({"pad": "x".repeat(10_000)});
        let (cost, _) = json_cost(&v);
        assert!((10_000..12_000).contains(&cost), "{cost}");
    }

    #[test]
    fn estimate_tracks_the_real_allocator() {
        // Allocate many copies, measure RSS growth, and check the estimate isn't low.
        fn rss() -> usize {
            let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0)
                * 1024
        }
        let text = format!(
            "{{\"a\":[{}],\"b\":{{\"k\":\"v\",\"n\":1.5}}}}",
            (0..2000).map(|i| (i % 10).to_string()).collect::<Vec<_>>().join(",")
        );
        let one: Value = serde_json::from_str(&text).unwrap();
        let (est, _) = json_cost(&one);
        let before = rss();
        let copies: Vec<Value> = (0..400).map(|_| serde_json::from_str(&text).unwrap()).collect();
        let grown = rss().saturating_sub(before);
        std::hint::black_box(&copies);
        // RSS is page-granular and other tests run in parallel, so only check the estimate
        // is not wildly optimistic (it must be at least ~half the measured cost per copy).
        if grown > 0 {
            assert!(est * 400 * 2 >= grown, "estimate {est}/copy, measured {}/copy", grown / 400);
        }
    }
}
