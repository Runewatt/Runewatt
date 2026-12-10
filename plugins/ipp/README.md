# Printers (IPP)

Your network printers: whether each is idle, printing or stopped, problems like paper jams, empty trays and open covers, and how much ink or toner is left in each cartridge. Works with any printer that does AirPrint or IPP Everywhere (nearly every network printer since about 2010), and with printers shared from a print server.

- Package id: `dev.runewatt.examples.ipp`
- Domain: `ipp` (service `ipp.discover` looks for new printers)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real printer yet.
- **finding printers**: printers announce themselves over mDNS as `_ipp._tcp` (AirPrint needs it), so most are found on their own. Type an address for one on another network: `192.168.1.40` (asks `/ipp/print` on port 631), or a full URI like `ipp://print-server:631/printers/office` for a queue a print server shares.
- **protocol**: IPP over HTTP on port 631. Each poll posts one `Get-Printer-Attributes` request and reads `printer-state`, `printer-state-reasons`, `printer-state-message` and the `marker-*` lists (one entry per cartridge, toner, drum or waste box).
- **entities**, per printer, as one device named from the printer's description:
  - `sensor` Status: `idle`, `printing`, `stopped` or `unknown`, with the printer's state reasons as `reasons` and its message (like "Load paper in tray 1") as `message`.
  - `binary_sensor` Problem: on while the printer reports an error (`media-jam`, `media-empty-error`, `cover-open`...), with `errors` and `warnings` in words. Warnings alone (low ink) don't turn it on.
  - `sensor` per supply, in percent, named as the printer names it, with `color` (like `#00FFFF`), `type` (`ink-cartridge`, `toner`, `opc`...) and `low` once it's at or below the printer's low mark. Printers that only know "some left" show `unknown` with `remaining: some`.
  - `sensor` Pages printed (diagnostic), on printers that count them.
- **unavailable**: after three polls in a row the printer doesn't answer. Printers that sleep deeply may drop off now and then; they come back on the next answer.
- **contract**: `lan:discover:mdns:_ipp._tcp.local.`, `lan:http:{discovered}`, `lan:http:{config.hosts}`.
- **settings**: `hosts` (optional), `discover` (on), `poll_seconds` (60).
- **not yet**: printers that answer only over TLS (`ipps`), paper tray levels, printing.

## Testing

Deterministic tests against a fake printer: `cargo test -p runewatt-plugin-harness --test plugins ipp::`
