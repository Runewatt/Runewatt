// One polite live region for the whole app: screen readers read what's put here
// without moving focus (a card moved, a page opened).
let region: HTMLElement | null = null

/** Say `text` to a screen reader. Saying the same thing twice reads it twice. */
export function announce(text: string) {
  if (typeof document === 'undefined') return
  if (!region || !region.isConnected) {
    region = document.createElement('div')
    region.id = 'announcer'
    region.className = 'visually-hidden'
    region.setAttribute('role', 'status')
    region.setAttribute('aria-live', 'polite')
    region.setAttribute('aria-atomic', 'true')
    document.body.appendChild(region)
  }
  // A no-break space tells a repeat apart from the last message, so it's read again.
  region.textContent = region.textContent === text ? `${text} ` : text
}
