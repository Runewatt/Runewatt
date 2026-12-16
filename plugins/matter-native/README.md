# Matter, native (in development)

A Matter controller compiled into the plugin itself: no Matter server, Node.js
or native daemon. It is **not in the catalog** and not built by `build.sh`; the
supported Matter integration is still `runewatt.matter`, which talks to a
user-run Matter server. Track the remaining gates in
[docs/matter-native.md](../../docs/matter-native.md).

**Tested only against software.** Every protocol test runs this controller
against rs-matter's own on/off light with Level Control (an independent device
implementation) over an in-memory scoped IPv6 link. No physical Matter device
has been commissioned or controlled with it, and the Wasm build has not yet
run in the plugin harness or a real host.

## Setup

1. Put the device in pairing mode (a new device usually is; otherwise open a
   pairing window from the app that already controls it).
2. Call `dev_runewatt_matter_native.commission` with `code`: the text of its QR
   code (`MT:...`) or its 11- or 21-digit manual pairing code.

The plugin browses `_matterc._udp` for a device whose discriminator matches the
code and whose window is open. With a manual code several devices can match;
it then asks for the QR code instead of guessing. Commissioning runs in the
background; `dev_runewatt_matter_native.status` reports the result, the
fabric id and the paired nodes. Only devices already on your IP network
(Wi-Fi or Ethernet) can be commissioned: no Bluetooth provisioning and no
Thread.

## Entities and services

- One `light` per endpoint with the On/Off cluster: `turn_on`, `turn_off`,
  `toggle`. With Level Control too, `brightness` / `brightness_pct` dim it
  (MoveToLevelWithOnOff, Matter level 1–254 shown as brightness 1–255).
- The device name comes from Basic Information (node label, else product
  name), with vendor, product and serial number.
- States are read every 30 seconds and after each command. Subscriptions are
  not implemented yet.
- `commission` (`code`) and `status` under `dev_runewatt_matter_native`.

## Security

- **Attestation is always on.** A device is refused unless its DAC → PAI →
  PAA chain verifies against the production roots below, its attestation
  signature binds the evidence to this PASE session, and its Certification
  Declaration verifies and matches its vendor and product ids. Test vendor
  ids (0xFFF1–0xFFF4) and development Certification Declarations are refused.
  Revocation lists are not checked.
- The operational CSR must be signed by the attested DAC.
- The fabric (root and intermediate certificates, the intermediate's key,
  the controller's key and certificate, the IPK and node ids) lives in the
  plugin's private storage and is written before anything is sent that
  depends on it. A record that cannot be read stops the plugin; it is never
  replaced with new credentials.
- Network access is only what the manifest grants: the two mDNS browses and
  UDP to the endpoints they returned.

## Sources

- [rs-matter](https://github.com/project-chip/rs-matter) 0.5.1
  (Apache-2.0, Project CHIP Authors) supplies the secure channel, interaction
  model, certificates and crypto. The commissioning steps follow its
  `rs-matter-onboard` commissioner, with attestation added; the test device
  follows its `tests/commissioning.rs` and `onoff_light` example.
- Matter Core Specification: commissioning flows (5.5), onboarding payloads
  (5.1), device attestation (6.2) and the Certification Declaration (6.3),
  operational discovery (4.3).
- Production PAA roots: `paa/production`, copied unchanged from
  [connectedhomeip](https://github.com/project-chip/connectedhomeip)
  `credentials/production/paa-root-certs` (Apache-2.0), its mirror of the
  roots approved on the CSA Distributed Compliance Ledger, at commit
  `94a754b8a8329a6526690afacc40e19e526cb9c0` (2026-12-16). Each file matched its
  git blob hash; `paa/production/SHA256SUMS` lists them. Refresh from the same
  path only.
- Test roots for the native tests: `tests/fixtures`, connectedhomeip's
  development PAAs as shipped in rs-matter-cert 0.5.1. They are never part of
  the plugin's trust store.

## Tests

From `plugins/`:

```sh
cargo test -p matter-native --lib --target x86_64-pc-windows-msvc
```

(use the host target on Linux or macOS).
