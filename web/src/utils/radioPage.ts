// A radio program's own web page (Zigbee2MQTT's, Z-Wave JS UI's), opened through Runewatt in a
// new tab after an authenticated bootstrap installs a Secure, HttpOnly browser credential.
import { saveJSON } from '@/utils/storage'

interface Session {
  mode?: string | null
  freshHttpSession(): Promise<{ baseUrl: string; token: string } | null>
}

/** Opens the page. The tab is opened at once, while the click still counts, so it isn't taken
 *  for a pop-up. Gives back the link if the browser opened no tab, to show instead. */
export async function openRadioPage(session: Session, radio: 'zigbee' | 'zwave'): Promise<string | null> {
  const tab = window.open('about:blank', '_blank')
  try {
    if (session.mode === 'demo') throw new Error('Radio interfaces are available on your server, not in the demo.')
    const auth = await session.freshHttpSession()
    if (!auth) throw new Error('Sign in as an administrator to open the radio interface.')
    const base = new URL(auth.baseUrl, location.href)
    if (base.protocol !== 'https:') throw new Error('Open Runewatt over HTTPS to securely access the radio interface.')
    const response = await fetch(new URL(`/api/radios/${radio}/session`, base), {
      method: 'POST', credentials: 'include', headers: { Authorization: `Bearer ${auth.token}` },
    })
    if (!response.ok) throw new Error(response.status === 401 || response.status === 403 ? 'A current administrator sign-in is required.' : 'Could not open the radio interface. Check that the radio is running.')
    const { path } = await response.json() as { path: string }
    saveJSON('runewatt.radio-session.v1', base.origin)
    if (!path.startsWith(`/api/radios/${radio}/ui/`)) throw new Error('Invalid radio interface address.')
    const link = new URL(path, base).href
    if (!tab) return link
    tab.opener = null
    tab.location.href = link
    return null
  } catch (e) {
    tab?.close()
    throw e
  }
}
