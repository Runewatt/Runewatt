"""The radio programs' own pages, through Runewatt's proxy, in real browsers (radio-pages.yml).

Runewatt runs those pages sandboxed, in an origin of their own (crates/runewatt-server/src/
radio_ui.rs). This checks they still work there: each page loads, draws itself, has no
uncaught errors, and really is sandboxed. Z-Wave JS UI runs for real; Zigbee2MQTT's page is
served from its files (Zigbee2MQTT itself won't start without a stick), so it draws its
"connecting" state.

    python3 scripts/radio-pages.py <links file>
"""

import sys
import time
import json

from playwright.sync_api import sync_playwright

links = dict(line.split(" ", 1) for line in open(sys.argv[1]).read().split("\n") if line)
cookies = json.load(open(sys.argv[1] + '.cookies.json'))
BASE = "http://127.0.0.1:18080"
failed = []

# What tells each page drew itself.
DRAWN = {
    "zwave": "() => (document.querySelector('#app')?.innerText ?? '').trim().length > 20",
    "zigbee": "() => (document.querySelector('#root, #app, main')?.innerText ?? '').trim().length > 0",
}

with sync_playwright() as p:
    for name in ("chromium", "firefox"):
        browser = getattr(p, name).launch()
        for radio, path in links.items():
            page = browser.new_page()
            # Copying the link into a clean browser must not grant access.
            denied = page.request.get(BASE + path.strip())
            assert denied.status == 401, f'{radio}: copied URL granted access'
            raw = cookies[radio].split(';', 1)[0]
            cookie_name, cookie_value = raw.split('=', 1)
            page.context.add_cookies([dict(name=cookie_name, value=cookie_value, domain='127.0.0.1',
                path=path.strip(), httpOnly=True, secure=True, sameSite='None')])
            errors = []
            page.on("pageerror", lambda e, errors=errors: errors.append(f"uncaught: {e}"))
            # What the sandbox would break shows up as these.
            def console(m, errors=errors):
                if any(k in m.text for k in ("CORS", "Cross-Origin", "Content Security Policy", "SecurityError", "sandbox")):
                    errors.append(f"console {m.type}: {m.text}")

            page.on("console", console)
            page.on("requestfailed", lambda r, errors=errors: errors.append(f"request failed: {r.url} {r.failure}"))
            page.goto(BASE + path.strip(), wait_until="load")
            drawn = False
            for _ in range(60):
                if page.evaluate(DRAWN[radio]):
                    drawn = True
                    break
                time.sleep(0.5)
            time.sleep(3)
            origin = page.evaluate("() => window.origin")
            # Runewatt's sign-in lives in this origin's storage; the page mustn't reach the real thing.
            storage = page.evaluate(
                "() => { localStorage.setItem('x', '1'); return Object.getPrototypeOf(localStorage) === Storage.prototype ? 'real' : 'stand-in' }"
            )
            text = page.evaluate("() => document.body.innerText.slice(0, 300)").replace("\n", " | ")
            page.screenshot(path=f"radio-pages/{name}-{radio}.png", full_page=True)
            print(f"{name} {radio}: origin={origin} storage={storage} drawn={drawn}: {text}")
            for e in errors:
                print(f"  {e}")
            # requests the page itself gave up on (navigating away, websockets closing) aren't failures
            aborted = ("ERR_ABORTED", "NS_BINDING_ABORTED")
            bad = [e for e in errors if not (e.startswith("request failed") and any(a in e for a in aborted))]
            if origin != "null":
                failed.append(f"{name} {radio}: not sandboxed (origin {origin})")
            if storage != "stand-in":
                failed.append(f"{name} {radio}: has the origin's real storage")
            if not drawn:
                failed.append(f"{name} {radio}: didn't draw itself")
            if bad:
                failed.append(f"{name} {radio}: {len(bad)} errors")
            page.close()
        browser.close()

if failed:
    print("\nFAILED:\n" + "\n".join(failed))
    sys.exit(1)
print("\nok")
