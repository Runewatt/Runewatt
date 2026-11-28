// The demo site (GitHub Pages) is only the demo house: it never asks for a server or a token,
// since a token typed into a page on someone else's domain is a token given away.
export const demoSite = import.meta.env.VITE_DEMO_SITE === '1'

/** A file in public/, wherever the app is served from. */
export const publicUrl = (path: string) => import.meta.env.BASE_URL + path
