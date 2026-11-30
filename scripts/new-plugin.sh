#!/usr/bin/env bash
# Scaffold a new LAN plugin with a passing harness test:
#   scripts/new-plugin.sh my-device [my_device]
# Creates plugins/<name>/ (crate + pkg/runewatt-plugin.json), adds it to the plugins
# workspace, and writes crates/runewatt-plugin-harness/tests/plugins/<name>.rs.
set -euo pipefail
name="${1:?usage: new-plugin.sh <crate-name> [domain]}"
domain="${2:-${name//-/_}}"
root="$(cd "$(dirname "$0")/.." && pwd)"
dir="$root/plugins/$name"
test_name="${name//-/_}"
[ -e "$dir" ] && { echo "$dir exists"; exit 1; }
mkdir -p "$dir/src" "$dir/pkg"
cat > "$dir/Cargo.toml" <<TOML
[package]
name = "$name"
version.workspace = true
edition.workspace = true
license.workspace = true
publish.workspace = true

[lib]
crate-type = ["cdylib"]

[dependencies]
runewatt-plugin-sdk.workspace = true
serde.workspace = true
TOML
cat > "$dir/pkg/runewatt-plugin.json" <<JSON
{
  "manifest_version": 1,
  "id": "dev.runewatt.examples.$test_name",
  "name": "$name",
  "version": "0.0.1",
  "api": "0.1.0",
  "extensions": ["runewatt:lan@0.1.0"],
  "description": "TODO",
  "authors": ["you"],
  "license": "MIT-0",
  "entry": "plugin.wasm",
  "domains": ["$domain"],
  "entity_domains": ["sensor"],
  "capabilities": [
    { "capability": "lan:http:{config.host}", "reason": "Talks to the device at the address you enter." }
  ],
  "config_schema": {
    "type": "object", "required": ["host"], "additionalProperties": false,
    "properties": { "host": { "type": "string" }, "poll_seconds": { "type": "integer", "default": 30 } }
  }
}
JSON
cat > "$dir/src/lib.rs" <<'RS'
use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default = "poll")]
    poll_seconds: u64,
}
fn poll() -> u64 {
    30
}

struct Device {
    cfg: Cfg,
    status: Entity,
}

impl Device {
    fn refresh(&mut self) -> Result<()> {
        let r = Request::get(format!("http://{}/", self.cfg.host)).send_lan(Trust::PublicRoots)?;
        self.status.set(if r.ok() { "online" } else { "error" }, json!({ "http_status": r.status }))?;
        Ok(())
    }
}

impl Plugin for Device {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let desc = EntityDescription::new("sensor", format!("{}-status", cfg.host)).name("Device Status");
        let status = Entity::register(desc, "unknown", json!({}))?;
        timers::set_interval(Duration::from_secs(cfg.poll_seconds))?;
        let mut me = Device { cfg, status };
        me.refresh()?;
        Ok(me)
    }
    fn on_timer(&mut self, _id: u64) -> Result<()> {
        self.refresh()
    }
}

export_plugin!(Device);
RS
cat > "$root/crates/runewatt-plugin-harness/tests/plugins/$test_name.rs" <<RS
use runewatt_harness::*;

#[test]
fn reports_online() {
    let dev = |_r: &Req| Resp::text(200, "ok");
    let mut h = Harness::new("$name")
        .config(json!({ "host": "192.168.1.60" }))
        .net(FakeNet::new().http("192.168.1.60", dev))
        .build()
        .unwrap();
    h.init().unwrap();
    assert_eq!(h.state(&h.find("sensor", "192.168.1.60-status")).state, "online");
}
RS
# Register the crate in the plugins workspace (before the members list's closing bracket).
awk -v n="$name" 'done != 1 && /^]/ && inm { print "    \"" n "\","; done = 1 } /^members/ { inm = 1 } { print }' \
  "$root/plugins/Cargo.toml" > "$root/plugins/Cargo.toml.tmp" && mv "$root/plugins/Cargo.toml.tmp" "$root/plugins/Cargo.toml"
# Add it to the one test binary (tests/plugins/main.rs keeps its modules sorted).
main="$root/crates/runewatt-plugin-harness/tests/plugins/main.rs"
{ grep -v '^mod ' "$main"; { grep '^mod ' "$main"; echo "mod $test_name;"; } | sort -u; } > "$main.tmp" && mv "$main.tmp" "$main"
echo "created $dir and crates/runewatt-plugin-harness/tests/plugins/$test_name.rs"
echo "next: cargo test -p runewatt-plugin-harness --test plugins $test_name::"
