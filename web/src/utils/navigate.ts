/** Leaves Runewatt for `href` in this tab (a provider's sign-in page that sends the browser back). */
export function openHere(href: string) {
  window.location.assign(href)
}
