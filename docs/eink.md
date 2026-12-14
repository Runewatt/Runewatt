# E-ink frames

Runewatt can keep e-ink picture frames supplied with your photos. Upload pictures once
in **Settings → E-ink frames**; every frame gets them resized, cropped and dithered for
its own panel.

## Is there a standard?

No. Each e-ink frame maker has its own cloud and its own app, and none of them has
published a protocol for anyone else to serve. The closest thing to an open standard is
the device protocol of **TRMNL**: the firmware is open source, the protocol is small
(the frame asks a server what to show, downloads a picture and sleeps), and it is
documented well enough that several self-hosted servers speak it. Runewatt speaks it too.

For small screens there is **OpenEPaperLink**: open firmware for electronic shelf labels
(the 1.5" to 7.5" price tags shops use, sold cheaply second hand), with an access point on
your network that hands each tag its picture by radio. Runewatt sends pictures to that
access point.

Everything else (ESPHome's `online_image`, Inkplate sketches, an ESP32 with a panel you
wired yourself) can fetch a picture from a URL. Runewatt gives those a **picture link**.

## A TRMNL frame (or a BYOS build)

1. Hold the frame's button to start its setup, join its Wi-Fi network from your phone,
   and on the setup page choose a **custom server**. Enter Runewatt's address as shown at
   the top of the E-ink frames page, for example `http://192.168.1.20:9288`.
2. After it joins your Wi-Fi, the frame shows a short **code**.
3. On the E-ink frames page, type the code and choose **Add**. Frames that have asked
   but are not added yet are also listed under the code box.

The frame reports its size and model, so you don't enter them. Runewatt answers the
frame with its own screens: the code while the frame waits, "No photos yet" before
anything is uploaded, and photos after that.

Runewatt never tells a frame to reset itself. TRMNL's firmware wipes its Wi-Fi and
server settings when a server asks for a reset or fails in certain ways, so an unknown
or removed frame gets the pairing screen again instead.

## OpenEPaperLink tags

1. Set up the access point and its tags with OpenEPaperLink's own instructions, and note the
   access point's address (its web page shows the tags).
2. On the E-ink frames page choose **Add OpenEPaperLink tags**, enter the address, and choose
   **Find tags**. Runewatt lists the tags the access point knows, with each one's type, size
   and inks.
3. Choose **Add** beside a tag.

A tag then works like any frame: photos in turn or a dashboard, with its own refresh time.
Runewatt checks each tag every minute and sends the access point a new picture only when the
picture changed (the next photo once the refresh time has passed, a dashboard whose readings
changed), so the tags' batteries aren't spent redrawing the same thing. The access point fits
the picture to the tag's inks (black, white and red on most tags): photos are dithered, text
is kept crisp. A tag shows its new picture at its next check-in, usually within a minute.

The tag's battery, signal and last check-in come from the access point and show up as
sensors. Runewatt only talks to the access point's web interface (`/get_db`, `/tagtypes/`,
`/imgupload`); the tags' own settings stay with OpenEPaperLink.

## A frame that fetches a link

Choose **Add a frame by link**, give it a name, its panel size in pixels and its colors.
The frame's card then shows a URL like:

```
http://192.168.1.20:8123/api/eink/<secret>/latest
```

Point the frame at it. The URL needs no login (frames can't log in), so treat it like a
password: anyone who has it can see the current picture, nothing more. Removing the frame
retires the link.

An ESPHome example for a 7.5" mono panel:

```yaml
online_image:
  - id: photo
    url: http://192.168.1.20:8123/api/eink/<secret>/latest
    format: png
    type: binary

http_request:
  verify_ssl: false
```

For color panels choose **Color** and `format: jpeg`.

Each fetch of `latest` after the frame's refresh time has passed shows the next photo;
fetching sooner returns the same picture.

## Colors

| Choice | For | What Runewatt sends |
|---|---|---|
| Black and white | most 2-color panels (TRMNL, 7.5" Waveshare) | 1-bit PNG, Atkinson dithering |
| 4 grays | panels with 2-bit gray (TRMNL X) | 2-bit PNG, error diffusion |
| 16 grays | Kindle-style and 4-bit panels | 4-bit PNG, error diffusion |
| Spectra 6 | 6-color panels (black, white, yellow, red, blue, green) | 4-bit indexed PNG |
| Full color | anything that does its own dithering | JPEG |

Gray photos are stretched to the full range first (the darkest and lightest 1% clipped),
because e-ink has little contrast to spare. Spectra 6 dithering matches the colors as
the panel actually shows them, which are duller than the ideal inks.

A TRMNL frame can't take a picture over 90 KB. If a photo dithered to grays would be
bigger, it is sent in black and white instead.

## Order and timing

Each frame has its own refresh time (1 minute to a day, 15 minutes by default) and shows
the photos in order or shuffled. **Next photo** changes it at the frame's next check-in.
A TRMNL frame sleeps between check-ins, so a change can take up to its refresh time to
show; pressing the frame's button wakes it sooner.

## Picture sources

A frame showing photos takes turns through the photos on the E-ink frames page by default. Its
**Pictures from** picker can point it at any picture source instead (docs/dashboards.md,
[Picture sources](dashboards.md#picture-sources)): an album from the picture library, a folder
on the server, or an image address. The same sources feed slideshow cards. Order, fit and timing
still come from the frame. Frames made before sources keep showing their own photos, and the
frame's own photos are the `eink` source a slideshow can show. Removing a source a frame shows
asks first; with `force`, the frame goes back to its own photos.

## Dashboards

Instead of photos, a frame can show a dashboard (v0.6.25): set **Shows** to **A dashboard**
and pick up to 24 entities, in order. The screen has the day and date at the top, the first
weather entity big under it (temperature, condition, humidity and wind), and a tile for every
other entity with its name and state, in two to four columns depending on the panel's width.
Whatever doesn't fit is counted ("+3 more").

States are written the way people say them: a door sensor shows Open or Closed, motion
Detected or Clear, a person Home or Away, a thermostat its current temperature and mode, a
playing media player its title, and numbers at most one decimal with their unit. Times and
dates follow the home's settings: US units get 2:05 PM and December 10, metric
14:05 and 10 December. An entity that's unavailable shows a dash.

A dashboard is drawn afresh each time the frame checks in (or, for a link frame, once its
refresh time has passed), so the refresh time is how stale it can get. TRMNL frames sleep
in between; 15 minutes is a fair trade between freshness and battery.

## Sensors and automations

Each added frame is a device with diagnostic sensors:

| Sensor | TRMNL | Link frame |
|---|---|---|
| Battery (%, with the voltage as an attribute) | yes | no |
| Signal strength (dBm) | yes | no |
| Last seen (when it last checked in or fetched its picture) | yes | yes |

So an automation can warn you when a frame's battery runs low, or when one hasn't checked in
for a day. The `eink.next_photo` service moves frames on to their next photo, naming them by
`device_id` or by any of their sensors' `entity_id`:

```yaml
action: eink.next_photo
target:
  device_id: 3f2a9c...
```

## Limits

- Up to 2,000 photos and 50 frames. Photos up to 40 MiB each, in JPEG, PNG or WebP;
  Runewatt keeps a copy no larger than 2048 pixels on the long edge, turned upright.
- Photos are stored in `eink-photos/` in Runewatt's config folder and included in its
  backups. Pictures from a folder source stay where they are, and aren't backed up.
- Panels up to 2560 pixels on a side.
- The frame screens are in English for now.
- Dashboards are text and numbers only: no graphs, icons or calendars yet.
- An OpenEPaperLink tag gets its picture the way up its access point expects; a tag you
  turned (its `rotate` setting) isn't turned back yet.
