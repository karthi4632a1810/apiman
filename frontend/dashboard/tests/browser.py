"""Smoke-test an already running local dashboard, gateway and management API."""
import os

from playwright.sync_api import expect, sync_playwright


def check_dashboard(page):
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.clock.install()
    page.goto("http://127.0.0.1:1008/")
    page.wait_for_load_state("networkidle")
    expect(page.get_by_text("Both services ready")).to_be_visible()
    switch = page.get_by_role("switch")
    switch.click()
    expect(switch).to_have_attribute("aria-checked", "false")
    page.clock.fast_forward(31_000)
    rows = page.locator("summary")
    expect(rows).to_have_count(2)

    rows.first.click()
    page.get_by_role("button", name="Copy request ID").first.click()
    expect(page.get_by_text("Copied", exact=True)).to_be_visible()
    rows.nth(1).click()
    ids = page.locator(".identifier code").all_text_contents()
    assert page.evaluate("navigator.clipboard.readText()") == ids[0]
    assert ids[0] != ids[2] and ids[1] == ids[3] and "Unavailable" not in ids

    for width in (320, 390, 768, 1024, 1440):
        page.set_viewport_size({"width": width, "height": 840})
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), width

    # Simulate one lost response in this tab without interrupting a shared service.
    page.route("**/status/management-api", lambda route: route.abort(), times=1)
    switch.click()
    page.clock.fast_forward(31_000)
    expect(page.get_by_text("1 service needs attention")).to_be_visible()
    page.get_by_role("button", name="Check now").click()
    expect(page.get_by_text("Both services ready")).to_be_visible()
    page.get_by_label("Issues only").check()
    expect(rows).to_have_count(1)
    page.get_by_label("Filter by service").select_option("gateway")
    expect(page.get_by_text("No issues in the selected checks.")).to_be_visible()
    assert not errors, errors


if __name__ == "__main__":
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(
            headless=True, channel=os.getenv("PLAYWRIGHT_CHROMIUM_CHANNEL")
        )
        try:
            check_dashboard(browser.new_page(permissions=["clipboard-write", "clipboard-read"]))
            print("Dashboard smoke checks passed")
        finally:
            browser.close()
