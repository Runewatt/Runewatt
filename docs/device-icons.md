# Device icons

Runewatt bundles its icon catalogs with the web app. The picker searches each pack by name
and upstream keywords, and uses a virtual grid with the full scroll extent reserved.
Saved icons use stable namespaced IDs, such as `mdi:printer`, `si:hp`, or `lucide:smartphone`.
The installed app caches the packs for offline use; there are no runtime CDN requests.

## Sources and licenses

| Pack | Pinned package | License | Bundled icons |
| --- | --- | --- | --- |
| Material Design | `@mdi/svg` 7.4.47 | Apache-2.0 | 7,447 |
| Simple Icons | `simple-icons` 16.40.0 | CC0 collection; see disclaimer | 3,263 |
| Lucide | `lucide-static` 1.89.0 | ISC, with MIT Feather attribution | 2,154 |

Simple Icons' [disclaimer](https://github.com/simple-icons/simple-icons/blob/16.40.0/DISCLAIMER.md)
explains that the collection license does not grant trademark rights or override an icon's
upstream license. The generator excludes every entry whose metadata declares terms other
than CC0. Missing individual license metadata is not a guarantee of unrestricted brand
rights. Brand marks are provided to identify products; no endorsement is implied.
The upstream disclaimer and both new packs' license texts are included in Settings › About.

`python scripts/icons.py` generates path-only catalogs from the pinned npm packages after
`npm ci` in `web`. Lucide primitives are converted to SVG paths; icons with mixed fill styles
are omitted rather than rendered inaccurately. CI's `--check` catches stale generated files.
Only icons named by app code ship in the initial bundle; the rest load on demand.
`python scripts/licenses.py` refreshes the About inventory.

Custom imports keep their own namespace. `mdi`, `rune`, `si`, and `lucide` are reserved.

## Network matching and choices

The Local network list and device inspector use a shared presentation matcher. Reported
console models, host models, and selected mDNS model fields take priority over hostnames
and friendly names. A name match is labeled as a suggestion in the inspector. Known printing
services establish the printer category. A MAC vendor can add a small brand badge, but
cannot establish an iPhone, printer, or other product on its own; randomized MAC vendors
are ignored. Unknown devices keep their category icon. These are display hints, not a claim
of verified hardware identity or a change to the scan's API data.

In Inspect, choose **Device icon** to override the automatic choice; **Use default** restores
matching. Choices are saved to the current account on the server (browser storage in the
demo). They follow the device's MAC address, or hostname when no MAC is available, across
rescans and DHCP address changes. Address-only hosts cannot be assigned an icon because
the address could later belong to someone else. A changed private MAC or hostname may
require choosing the icon again. Choices are personal rather than household-wide.

The network view groups devices by purpose and combines all `this` rows into one server
card. Its alternate addresses stay searchable. The API retains every address so the probe
guard still rejects all local interfaces. Container/VPN/virtual labels use the most specific
matching local interface name; `172.20.0.4` alone proves nothing. The legacy Docker MAC
pattern `02:42:<four IP octets>` is labeled only as a possible container. No Docker socket
access is needed. This cannot enumerate Docker containers whose interfaces are hidden
from Runewatt's network namespace.

Apple companion discovery alone identifies an Apple device, not a phone. The matcher reads
model fields including `rpMd`, mobile-sync services, and advertised instance names. A named
iPhone can override the old generic companion-service computer category when no desktop
services conflict. Private MACs without usable model, name or service evidence remain
unidentified. Awair and Onkyo use original `AW`/`ON` text badges with device silhouettes;
these are not official logos. Plex uses the bundled Simple Icons logo, including as a badge
on a computer or NAS running Plex.

Verified with model/false-positive fixtures, account persistence and connection-switch
tests, component assignment/reset tests, and a production build. Live browser inspection
was unavailable in the development session; matching has not been checked against physical
devices beyond the existing scan data and demo fixtures.
