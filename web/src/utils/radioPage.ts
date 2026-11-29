// A radio program's own web page (Zigbee2MQTT's, Z-Wave JS UI's), opened through Runewatt in a
// new tab: `runewatt/radios/<radio>/ui` hands out a link that works for a few hours.

interface Conn {
  sendMessagePromise<T>(msg: Record<string, unknown>): Promise<T>
}

/** Opens the page. The tab is opened at once, while the click still counts, so it isn't taken
 *  for a pop-up. Gives back the link if the browser opened no tab, to show instead. */
export async function openRadioPage(conn: Conn, radio: 'zigbee' | 'zwave'): Promise<string | null> {
  const tab = window.open('about:blank', '_blank')
  try {
    const { path } = await conn.sendMessagePromise<{ path: string }>({ type: `runewatt/radios/${radio}/ui` })
    if (!tab) return path
    tab.opener = null
    tab.location.href = path
    return null
  } catch (e) {
    tab?.close()
    throw e
  }
}
