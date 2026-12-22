// What a TV in the 3D floor plan shows for the app or input it's on: the app's own logo from the icon
// sets Runewatt already has (Simple Icons and Material Design Icons), in its color, or its name in
// letters when there's no logo for it.
import type { HassEntity } from '@/ha/types'

export interface AppLook {
  name: string
  /** An icon by its full name (`si:netflix`), or null to write the name. */
  icon: string | null
  /** The screen behind it, and the logo on it. */
  back: string
  ink: string
}

/** Each app's icon, screen and logo color, by its name in small letters and digits only. */
const APPS: Record<string, [icon: string, ink: string, back?: string]> = {
  netflix: ['si:netflix', '#e50914'],
  youtube: ['si:youtube', '#ffffff', '#e00000'],
  youtubetv: ['si:youtubetv', '#ffffff', '#e00000'],
  youtubekids: ['si:youtubekids', '#ffffff', '#e00000'],
  youtubemusic: ['si:youtubemusic', '#ffffff', '#e00000'],
  hbomax: ['si:hbomax', '#ffffff'],
  max: ['si:hbomax', '#ffffff'],
  hbo: ['si:hbo', '#ffffff'],
  hulu: ['mdi:hulu', '#1ce783'],
  plex: ['si:plex', '#ebaf00', '#1f2326'],
  jellyfin: ['si:jellyfin', '#00a4dc'],
  emby: ['si:emby', '#52b54b'],
  kodi: ['si:kodi', '#17b2e7'],
  stremio: ['si:stremio', '#ffffff', '#4b3fc4'],
  vlc: ['si:vlcmediaplayer', '#ff8800'],
  spotify: ['si:spotify', '#1ed760'],
  applemusic: ['si:applemusic', '#ffffff', '#fa243c'],
  appletv: ['si:appletv', '#ffffff'],
  tidal: ['si:tidal', '#ffffff'],
  pandora: ['si:pandora', '#ffffff', '#224099'],
  deezer: ['si:deezer', '#a238ff'],
  soundcloud: ['si:soundcloud', '#ffffff', '#ff5500'],
  iheartradio: ['si:iheartradio', '#ffffff', '#c6002b'],
  twitch: ['si:twitch', '#ffffff', '#9146ff'],
  crunchyroll: ['si:crunchyroll', '#ffffff', '#ff5e00'],
  paramount: ['si:paramountplus', '#ffffff', '#0064ff'],
  tubi: ['si:tubi', '#ffffff', '#7408ff'],
  starz: ['si:starz', '#ffffff', '#082125'],
  showtime: ['si:showtime', '#ffffff', '#b10000'],
  mubi: ['si:mubi', '#ffffff'],
  dazn: ['si:dazn', '#f8f8f5'],
  fubo: ['si:fubo', '#ffffff', '#c83d1e'],
  viaplay: ['si:viaplay', '#ffffff', '#fe365f'],
  itvx: ['si:itvx', '#deeb52'],
  channel4: ['si:channel4', '#aaff89'],
  cbs: ['si:cbs', '#ffffff', '#033963'],
  nbc: ['si:nbc', '#ffffff'],
  fox: ['si:fox', '#ffffff'],
  ted: ['si:ted', '#e62b1e'],
  vimeo: ['si:vimeo', '#ffffff', '#1ab7ea'],
  tiktok: ['si:tiktok', '#ffffff'],
  roku: ['si:roku', '#ffffff', '#662d91'],
  googletv: ['si:googletv', '#ffffff'],
  chromecast: ['si:googlecast', '#ffffff'],
  googlecast: ['si:googlecast', '#ffffff'],
  airplay: ['si:airplayvideo', '#ffffff'],
  playstation: ['si:playstation', '#ffffff', '#0070d1'],
  xbox: ['mdi:microsoft-xbox', '#ffffff', '#107c10'],
  switch: ['mdi:nintendo-switch', '#ffffff', '#e60012'],
  steam: ['si:steam', '#ffffff', '#171a21'],
  steamdeck: ['si:steamdeck', '#1a9fff'],
  hdmi: ['mdi:hdmi-port', '#c9d4df'],
  livetv: ['mdi:antenna', '#c9d4df'],
  tv: ['mdi:antenna', '#c9d4df'],
}
/** Names that say one of those another way. */
const ALSO: [RegExp, string][] = [
  [/^(hdmi|av|component|displayport|dp)\d*(arc|earc)?$/, 'hdmi'],
  [/^(tv|livetv|tuner|antenna|dtv|atv|cabletv|satellite)$/, 'livetv'],
  [/^(playstation|ps)[345]?(pro|slim)?$/, 'playstation'],
  [/^xbox/, 'xbox'],
  [/^nintendo/, 'switch'],
  [/^paramount/, 'paramount'],
  [/^(comgoogleandroid)?youtubetv/, 'youtubetv'],
  [/^youtube(leanback|app)?$/, 'youtube'],
  [/^vlc/, 'vlc'],
  [/^appletv/, 'appletv'],
  [/^airplay/, 'airplay'],
  [/^spotify/, 'spotify'],
  [/^plex/, 'plex'],
]

const DARK = '#0d1117'

/** The look of an app or an input by the name a player gives it. */
export function appLook(name: string): AppLook {
  const key = name.toLowerCase().replace(/[^a-z0-9]/g, '')
  const known = Object.hasOwn(APPS, key) ? key : ALSO.find(([re]) => re.test(key))?.[1]
  if (!known) return { name, icon: null, back: '#1b2838', ink: '#f2f5f8' }
  const [icon, ink, back] = APPS[known]!
  return { name, icon, back: back ?? DARK, ink }
}

/** What a player that's on says it's showing: its app, else its input. */
export function appOf(e: HassEntity): string | null {
  for (const x of [e.attributes.app_name, e.attributes.source]) {
    if (typeof x === 'string' && x.trim()) return x.trim().slice(0, 40)
  }
  return null
}
