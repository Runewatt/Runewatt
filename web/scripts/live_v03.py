"""v0.3 screenshots against a REAL Runewatt server: scoped tokens and the API/MCP page.

Usage: python3 scripts/live_v03.py http://127.0.0.1:8124 <owner token>
"""
import sys
from playwright.sync_api import sync_playwright, expect

BASE, TOKEN = sys.argv[1], sys.argv[2]
OUT = "screenshots"
errors = []

with sync_playwright() as p:
    b = p.chromium.launch(executable_path="/usr/bin/google-chrome", args=["--no-sandbox"])
    ctx = b.new_context(viewport={"width": 1440, "height": 1000}, reduced_motion="reduce")
    ctx.grant_permissions(["clipboard-read", "clipboard-write"])
    page = ctx.new_page()
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)

    page.goto(BASE + "/")
    page.wait_for_timeout(800)
    page.get_by_label("Server address").fill(BASE)
    page.get_by_label("Access token").fill(TOKEN)
    page.get_by_role("button", name="Connect").click()
    page.wait_for_timeout(2500)
    expect(page.get_by_text("Living Room").first).to_be_visible(timeout=5000)

    # Token list, from the real server (runewatt/tokens/list + runewatt/tokens/scopes).
    page.goto(BASE + "/settings/tokens")
    page.wait_for_timeout(2000)
    expect(page.get_by_text("Bedside remote").first).to_be_visible(timeout=5000)
    page.screenshot(path=f"{OUT}/v03-live-tokens.png", full_page=False)

    # Create an MCP-agent token through the real server; the one-time reveal.
    page.get_by_role("button", name="Create token").first.click()
    page.wait_for_timeout(600)
    dialog = page.get_by_role("dialog")
    dialog.locator("input.input").first.fill("Claude (MCP agent)")
    dialog.get_by_role("radio", name="MCP agent").click()
    page.wait_for_timeout(300)
    dialog.get_by_role("button", name="Create token").click()
    page.wait_for_timeout(1500)
    expect(dialog.get_by_text("runewatt_").first).to_be_visible(timeout=5000)
    page.screenshot(path=f"{OUT}/v03-live-token-reveal.png", full_page=False)
    dialog.get_by_role("button", name="Close").first.click()
    page.wait_for_timeout(800)
    page.screenshot(path=f"{OUT}/v03-live-tokens-after.png", full_page=False)

    # API explorer rendered from the real /api/openapi.json.
    page.goto(BASE + "/settings/developer")
    page.wait_for_timeout(2500)
    expect(page.get_by_text("/api/services/{domain}/{service}").first).to_be_visible(timeout=5000)
    page.screenshot(path=f"{OUT}/v03-live-developer.png", full_page=False)
    page.get_by_role("tab", name="WebSocket").click()
    page.wait_for_timeout(800)
    page.screenshot(path=f"{OUT}/v03-live-developer-ws.png", full_page=False)
    page.get_by_role("tab", name="MCP for agents").click()
    page.wait_for_timeout(800)
    page.screenshot(path=f"{OUT}/v03-live-developer-mcp.png", full_page=False)

print("errors:", errors)
