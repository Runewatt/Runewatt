//! Review 4 (v0.4 gate), data services, finding M1.
//! Belongs in: crates/runewatt-automation/tests/review4_template_regex_cpu.rs
//! No sockets. CPU-bound: about 30 s on a desktop in release, longer in debug.
//!
//! PROOF: passes while the bug reproduces.
//!
//! The fuel budget (FUEL = 100,000) counts template instructions, but `regex_match`,
//! `regex_search` and `regex_replace` compile their pattern on every call
//! (`template.rs` `fn regex`, no cache), and that compile isn't charged. A pattern just under
//! MAX_REGEX (`\w{3}`, Unicode classes) takes a few ms to compile, so one template that calls it
//! in a loop runs for tens of seconds before the fuel runs out.
//!
//! The server renders `POST /api/template` inline in its async handler (templates.rs
//! `render_once`) and the first render of a `render_template` subscription inline in the
//! WebSocket loop; `follow` re-renders on a runtime task. Each needs only `Need::StatesRead`,
//! which any `states:read:<glob>` satisfies. A handful of these requests occupy every tokio
//! worker thread.

use runewatt_automation::template::{Reader, Renderer};
use std::time::{Duration, Instant};

#[test]
fn one_template_burns_seconds_of_cpu_within_its_fuel() {
    let r = Renderer::new(Reader::empty(), &serde_json::Map::new());
    let src = r"{% for i in range(100000) %}{% if 'x' | regex_match('\w{3}') %}{% endif %}{% endfor %}";
    let t = Instant::now();
    let out = r.render_str(src);
    let took = t.elapsed();
    eprintln!("render took {took:?}: {out:?}");
    assert!(out.is_err(), "it does end, by running out of fuel");
    assert!(took > Duration::from_secs(5), "but only after {took:?} of CPU on the calling thread");
}
