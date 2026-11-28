# Changelog

## v0.3.1 (2026-11-28)

The first release from this repository. It has everything in v0.3.0, plus the hardening work done
since. That work is part of the v0.4 security pass, whose independent review hasn't run yet
([STATUS.md](STATUS.md)).

**Security**

- `call_service` events no longer reach limited tokens through area or device targets.
- Secret plugin settings are write-only and never returned by `plugins:read`.
- `plugins:manage` can only grant capabilities its own scopes cover; sensitive domains need an
  admin.
- Dashboard actions can't hide targets in their data, and garage doors, valves and buttons ask
  for confirmation. Cards added by someone else show who added them.
- MCP batches are capped at 8 calls and 1 MiB of output.
- Audit log fields are escaped.
- Fuzzing harnesses for packages, schemas, themes and images (`fuzz/`, `scripts/fuzz.sh`).

**Also new**

- Home Assistant bridge mode: mirror and control a running Home Assistant (docs/ha-bridge.md).
- Automations: save-time checks, dry runs, replay against recorded history, traces and versions,
  with a web editor (docs/automations.md).
- History is recorded to disk (`history.db`).
- MIT-0 license.

**Images**

- `ghcr.io/runewatt/runewatt:0.3.1` and `:latest`, for amd64 and arm64.
