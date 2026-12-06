# Samsung Frame gallery

First implementation: a local gallery backed by the TV's **My Photos** library.
It supports browsing, lazy thumbnail previews, selecting a photo, Art Mode on/off,
JPEG uploads and the TV's slideshow with interval and shuffle controls.

## Try it

Install/update the Samsung TV (local) plugin to 0.2.0 on a host containing this
change, enter its address, and enable **Frame Art Mode**. Approve its added
device-transfer permission. Pair with `samsung_tv.pair` and accept Runewatt on the
TV. Open the TV entity, then **Frame gallery**. The gallery also offers pairing
when a request fails. Uploading does not automatically replace the displayed art;
choose **Show** after upload.

The gallery is a [declarative interface](plugin-ui.md) in Samsung TV’s signed
manifest, rendered by Runewatt’s reusable gallery component. It also provides a
compact dashboard card. Use Refresh/Load photos to start; device changes and
uploads require confirmation. No plugin JavaScript runs in the browser.

Without hardware, open `/plugin-pages/dev.runewatt.examples.samsung_tv/gallery?entity=media_player.living_room_frame&demo`. The demo
uses bundled images and the same browser job/chunk client. Uploaded demo photos
exist only in the current browser session.

## Data and permissions

- The browser re-encodes JPEG/PNG/WebP into JPEG, removes EXIF/location metadata,
  retains the aspect ratio and fits within 3840 pixels / 8.3 megapixels / 2 MiB.
- Input files are limited to 25 MiB. Uploads are split into 24 KiB chunks with
  checked offsets. The plugin bounds the upload buffer and expires abandoned
  transfers after two minutes. Photos are not stored on the Runewatt server.
- The chunk service marks image bytes `writeOnly`; core delivers those bytes to
  the plugin but removes them from `call_service` events and activity subscribers.
- Requests must target the plugin's own TV entity. Jobs/uploads are tied to the
  calling user, with one operation at a time per TV.
- Art control uses the existing paired token over port 8002 with host-mediated
  TOFU TLS. Photo transfers use `lan:tcp:{config.host}:1024-65535`, explicitly
  reviewed on installation/update. The plugin ignores transfer IP addresses sent
  by the TV and always connects to the configured host. Privileged ports are denied.
- Samsung's transfer protocol is not uniformly encrypted: uploads honor the
  offered TLS flag; single-thumbnail downloads use plain TCP as in Easel's tested
  implementation. Neither operation goes through a cloud service.
- Slow requests run as timer jobs, not long blocking service calls. Result chunks
  also stay below host JSON limits. Gallery rows reserve their full layout extent;
  thumbnails load only near the viewport, without paging or automatic retry loops.

## Protocol reference and limits

Protocol behavior was adapted from the working Easel (`samsung-frame`, MIT)
implementation in `D:\azazel_labs\SamsungPictures`, principally `src/art.rs` and
`src/protocol.rs`. Runewatt uses its own sandboxed SDK transport and permissions.
This implementation has not been tested against a physical TV yet.

The first upload implementation uses the modern socket protocol (2019+ Frames).
Legacy 2017/2018 inline binary uploads/thumbnails are not implemented. Slideshow
requests fall back from `slideshow` to the older `auto_rotation` name. Some TVs
do not acknowledge select/mode setters; the UI distinguishes a sent request from
a confirmed change. Firmware differences still need hardware validation.

Shared server albums, guest QR upload links, matte editing, deletion and temporary
dashboard/QR artwork with restoration are follow-up features, not part of this
first gallery. Existing artwork is never deleted by this implementation.
