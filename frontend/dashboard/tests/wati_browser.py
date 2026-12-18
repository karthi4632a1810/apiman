"""Run against isolated services and a WATI mock after building the dashboard."""

import os
import secrets
import socket
import subprocess
import sys
import time
import unittest
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "database/tests"))
import gateway  # noqa: E402

gateway.management_binary = str(ROOT / "target/release/apiman-management-api")
gateway.gateway_binary = str(ROOT / "target/release/apiman-gateway")

# Serve the built app on an isolated origin, with only these local test upstreams.
PREVIEW = """
import {preview} from "vite";
const target = port => "http://127.0.0.1:" + port;
const health = port => ({target:target(port), rewrite:()=>"/health/ready"});
await preview({configFile:false,preview:{
  port:Number(process.env.UI), host:"127.0.0.1", strictPort:true,
  proxy:{"/api/v1":target(process.env.MANAGEMENT),
   "/status/management-api":health(process.env.MANAGEMENT),
   "/status/gateway":health(process.env.GATEWAY)}
}});
"""


def screen(page, name):
    if os.getenv("WATI_SCREEN_DIR"):
        page.screenshot(
            path=str(Path(os.environ["WATI_SCREEN_DIR"]) / (name + ".png")),
            full_page=not page.get_by_role("dialog").count(),
        )
    for width in (320, 390, 768, 1024, 1440):
        page.set_viewport_size({"width": width, "height": 960})
        page.evaluate("() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))")
        if os.getenv("WATI_SCREEN_DIR") and width in (320, 390) and page.locator(".traffic").count():
            if not page.get_by_role("dialog").count():
                page.locator(".traffic").first.evaluate(
                    "el => window.scrollBy({top:el.getBoundingClientRect().top - 110,behavior:'instant'})"
                )
            page.screenshot(
                path=str(Path(os.environ["WATI_SCREEN_DIR"]) / f"{name}-{width}.png"),
            )
        dialog = page.get_by_role("dialog")
        if dialog.count():
            assert dialog.evaluate("d => d.scrollWidth <= d.clientWidth"), (name, width)
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), (
            name,
            width,
        )


class WatiBrowser(gateway.GatewayTest):
    def test_screen(self):
        with self.mock_upstream() as mock, socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
            url = f"http://127.0.0.1:{port}"
            sock.close()
            fx = self.provision_fixture("wati_ui", mock["base_url"])
            with (
                self.management_service(
                    fx["db_url"], MANAGEMENT_ALLOWED_ORIGINS=url
                ) as management,
                self.gateway_service(fx["db_url"]) as gw,
            ):
                self.wait_gateway_ready(gw)
                server = subprocess.Popen(
                    ["node", "--input-type=module", "-e", PREVIEW],
                    cwd=ROOT / "frontend/dashboard",
                    env={
                        **os.environ,
                        "UI": str(port),
                        "MANAGEMENT": str(management),
                        "GATEWAY": str(gw),
                    },
                )
                try:
                    for _ in range(50):
                        try:
                            if gateway.http_call(port, "/")[0] == 200:
                                break
                        except OSError:
                            time.sleep(0.1)
                    with sync_playwright() as p:
                        browser = p.chromium.launch(
                            channel=os.getenv("PLAYWRIGHT_CHROMIUM_CHANNEL"),
                            headless=True,
                        )
                        page = browser.new_page(
                            permissions=["clipboard-write", "clipboard-read"],
                            timezone_id="Asia/Kolkata",
                            color_scheme="light",
                            reduced_motion="reduce",
                            viewport={"width": 1440, "height": 960},
                        )
                        page.set_default_timeout(6500)
                        errors = []
                        page.on("pageerror", lambda error: errors.append(str(error)))
                        try:
                            self.exercise(page, url, fx, gw)
                            self.assertFalse(errors, errors)
                        finally:
                            browser.close()
                finally:
                    server.terminate()
                    server.wait(timeout=10)

    def exercise(self, page, url, fx, gw):
        def button(name):
            return page.get_by_role("button", name=name, exact=True)

        page.goto(url, wait_until="networkidle")
        page.get_by_label("Email").fill("alpha-admin@apiman.test")
        page.get_by_label("Password", exact=True).fill(fx["admin_pw"])
        button("Sign in").click()
        expect(button("WATI Apps")).to_have_count(0)
        expect(button("Members")).to_have_count(0)
        button("Applications").click()
        page.get_by_label("Application name").fill("HRMS")
        password = secrets.token_hex(24)
        page.get_by_label("Password", exact=True).fill(password)
        button("Create application").click()
        expect(page.get_by_role("button", name="HRMS")).to_be_visible()
        button("Select application services").click()
        page.get_by_role("group", name="Available services").get_by_label("WATI").check()
        button("Select application services").click()
        expect(
            page.get_by_role("region", name="Application details and services").locator(".cp-services-table")
        ).to_contain_text("WATI")

        button("Services").click()
        page.get_by_role("complementary", name="Services").locator(".cp-list-item").filter(has_text="WATI").click()

        # A live dashboard can be newer than the running management image.
        catalog = "**/applications/*/wati/endpoints"
        request_id = "abababab-1111-4111-8111-222222222222"

        def missing_route(route):
            if route.request.method == "HEAD":
                route.fulfill(status=404)
            else:
                route.fulfill(
                    status=404,
                    headers={"X-Request-ID": request_id},
                    json={"error": {"code": "NOT_FOUND"}},
                )

        page.route(catalog, missing_route)
        page.get_by_role("region", name="Service details and application usage").locator(
            ".cp-services-table tr"
        ).filter(has_text="HRMS").locator("button.cp-app-open-btn").click()
        alert = page.locator(".wa-pane").get_by_role("alert")
        expect(alert).to_contain_text("Update management-api and gateway")
        expect(alert).to_contain_text(request_id)
        page.unroute(catalog, missing_route)
        button("Retry").click()
        button("Rate limit for Send template message").click()
        rpm = page.get_by_label("Requests per minute")
        rpm.fill("0")
        button("Save limit").click()
        expect(rpm).to_be_visible()
        rpm.fill("1")
        button("Save limit").click()
        expect(button("Rate limit for Send template message")).to_contain_text("1/min")
        screen(page, "apis")
        page.get_by_label("Search APIs").fill("getMessageTemplates")
        expect(page.locator(".wa-operation")).to_have_count(2)
        button("Templates").click()
        expect(button("Use in API")).to_have_count(1)
        screen(page, "templates")
        button("New template").click()
        page.get_by_label("Template name").fill("visit_reminder")
        page.get_by_label("Message", exact=True).fill(
            "Hello {{name}}, your appointment is tomorrow."
        )
        page.get_by_label("Example for name").fill("Sam")
        button("Submit to WATI").click()
        expect(page.get_by_role("status")).to_contain_text("Submitted")
        button("Use in API").click()
        expect(page.locator(".wa-detail pre")).to_contain_text("order_update")
        expect(page.locator(".wa-detail pre")).to_contain_text(
            "/wati/hrms/api/ext/v3/messageTemplates/send"
        )
        button("Copy cURL").click()
        snippet = page.evaluate("navigator.clipboard.readText()")
        self.assertIn("$APIMAN_APP_PASSWORD", snippet)
        self.assertNotIn(password, snippet)
        self.assertNotIn(fx["secrets"]["wati"], snippet)
        self.assertEqual(page.evaluate("Object.keys(sessionStorage)"), [])
        self.assertLessEqual(
            set(page.evaluate("Object.keys(localStorage)")), {"apiman-theme"}
        )
        page.get_by_label("Search APIs").fill("send template message (v2)")
        page.locator(".wa-expand").click()
        button("Template · order_update").click()
        button("Use in API").click()
        expect(page.locator(".wa-detail pre")).to_contain_text(
            "/api/v2/sendTemplateMessage"
        )
        page.get_by_label("Search APIs").fill("ext/v3/messageTemplates/send")
        if time.time() % 60 > 57:
            time.sleep(3)
        for status in (200, 429):
            code, _, _ = gateway.http_call(
                gw,
                "/wati/hrms/api/ext/v3/messageTemplates/send",
                "POST",
                '{"template_name":"order_update"}',
                {
                    "Authorization": "Bearer " + password,
                    "Content-Type": "application/json",
                },
            )
            self.assertEqual(code, status)
        button("View Send template message calls").click()
        expect(page.locator(".wa-call")).to_have_count(2)
        page.get_by_label("Filter by outcome").select_option("failed")
        expect(page.locator(".wa-call")).to_have_count(1)
        page.locator(".wa-call summary").click()
        expect(page.locator(".wa-call")).to_contain_text("RATE_LIMITED")
        screen(page, "calls")
        self.assertEqual(
            gateway.http_call(
                gw,
                "/api/wati/api/ext/v3/messageTemplates/send",
                "POST",
                '{"template_name":"order_update"}',
                {
                    "Authorization": "Bearer " + fx["key_a_all"],
                    "Content-Type": "application/json",
                },
            )[0],
            200,
        )
        page.get_by_label("Filter by outcome").select_option("all")
        page.get_by_label("Call source").select_option("all")
        expect(page.locator(".wa-call")).to_have_count(3)
        expect(page.locator(".wa-call").filter(has_text="alpha-app")).to_have_count(1)
        button("Back to WATI").click()
        svc_usage = page.get_by_role("region", name="Service details and application usage").locator(
            ".cp-services-table"
        )
        expect(svc_usage.locator("tr").filter(has_text="HRMS")).to_contain_text("2")
        svc_usage.locator("tr").filter(has_text="HRMS").locator("button.cp-app-open-btn").click()
        button("APIs & limits").click()
        expect(button("Rate limit for Send template message")).to_contain_text("1/min")

        self.analytics(page, fx)

    def analytics(self, page, fx):
        def button(name):
            return page.get_by_role("button", name=name, exact=True)

        # A few weeks of mixed traffic. One specific minute in 2021 also has
        # a WATI soft failure and a successful list, with no adjacent calls.
        self.sql(
            """
            INSERT INTO gateway_request_logs
            (organization_id, application_id, application_slug, provider_slug, mode,
             method, route_path, template_name, request_id, correlation_id, http_status,
             success, error_code, failure_reason, latency_ms, created_at)
            SELECT a.organization_id, a.id, a.slug,
                CASE WHEN n % 5 = 0 THEN 'groq' ELSE 'wati' END, 'transparent',
                CASE WHEN n % 5 <> 0 AND n % 3 = 0 THEN 'GET' ELSE 'POST' END,
                CASE WHEN n % 5 = 0 THEN '/v1/chat/completions'
                     WHEN n % 3 = 0 THEN '/api/ext/v3/messageTemplates'
                     ELSE '/api/ext/v3/messageTemplates/send' END,
                CASE WHEN n % 5 <> 0 AND n % 3 <> 0 THEN 'order_update' END,
                gen_random_uuid(), gen_random_uuid(), 200, n % 11 <> 0,
                CASE WHEN n % 11 = 0 THEN 'WATI_RESULT_FALSE' END,
                CASE WHEN n % 11 = 0 THEN 'Template paused' END, 120 + n % 110,
                now() - d * interval '1 day' - n * interval '1 second'
            FROM applications a, generate_series(0,29) d,
                 LATERAL generate_series(1, (25 + d * 7 % 31 + 15 * sin(d * .8))::int) n
            WHERE a.slug = 'hrms';
            INSERT INTO gateway_request_logs
            (organization_id, application_id, application_slug, provider_slug, mode,
             method, route_path, template_name, request_id, correlation_id, http_status,
             success, error_code, failure_reason, latency_ms, created_at)
            SELECT a.organization_id, a.id, a.slug, 'wati', 'transparent',
                CASE WHEN ok THEN 'GET' ELSE 'POST' END,
                '/api/ext/v3/messageTemplates' || CASE WHEN ok THEN '' ELSE '/send' END,
                CASE WHEN NOT ok THEN 'order_update' END,
                gen_random_uuid(), gen_random_uuid(), 200, ok,
                CASE WHEN NOT ok THEN 'WATI_RESULT_FALSE' END,
                CASE WHEN NOT ok THEN 'Template paused' END, 120,
                '2021-06-01 04:15:51+00'
            FROM applications a, (VALUES(true),(false)) x(ok)
            WHERE a.slug = 'hrms';
            """,
            fx["db_name"],
        )
        button("Switch to dark mode").click()
        expect(page.locator("html")).to_have_attribute("data-theme", "dark")
        button("Analytics").click()
        expect(page.get_by_role("slider", name="Daily API calls")).to_be_visible()
        expect(page.locator(".traffic-providers")).to_contain_text("Groq")
        expect(page.locator(".traffic-recent tbody tr")).to_have_count(20)
        screen(page, "analytics")
        button("Overview").click()
        row = page.locator(".traffic-apps button").filter(has_text="HRMS")
        expect(row.locator("svg").first).to_be_visible()
        screen(page, "overview")
        row.click()
        detail = page.get_by_role("region", name="HRMS analytics")
        expect(detail.get_by_role("slider")).to_have_attribute("aria-valuemax", "30")
        expect(detail.locator(".traffic-providers")).to_contain_text("WATI")
        screen(page, "application")
        slider = detail.get_by_role("slider")
        slider.focus()
        page.keyboard.press("Home")
        expect(slider).to_have_attribute("aria-valuenow", "1")
        page.keyboard.press("ArrowRight")
        expect(slider).to_have_attribute("aria-valuenow", "2")
        button("Monthly").click()
        expect(detail.get_by_role("slider")).to_have_attribute("aria-valuemax", "12")
        button("Yearly").click()
        expect(detail.get_by_role("slider")).to_have_attribute("aria-valuemax", "5")
        button("Show call counts as a table").click()
        expect(detail.locator(".traffic-table").first.locator("tbody tr")).to_have_count(5)
        button("API breakdown").click()
        detail.get_by_label("Filter provider").select_option("groq")
        expect(detail.locator(".traffic-usage")).not_to_contain_text("List templates")
        expect(detail.locator(".traffic-usage")).to_contain_text("Groq")
        detail.get_by_label("Filter provider").select_option("")
        button("Recent calls").click()
        expect(detail.locator(".traffic-recent")).to_be_visible()
        button("Back to application traffic").click()
        expect(detail).not_to_be_visible()
        button("Services").click()
        button("Back to WATI").click()
        page.get_by_role("complementary", name="Services").locator(".cp-list-item").filter(has_text="WATI").click()
        page.get_by_role("region", name="Service details and application usage").locator(
            ".cp-services-table tr"
        ).filter(has_text="HRMS").locator("button.cp-app-open-btn").click()
        button("WATI analytics").click()
        expect(button("List templates")).to_be_visible()
        expect(page.get_by_role("slider")).to_have_attribute("aria-valuemax", "30")
        active_pane = page.locator(".view-pane:not([hidden])")
        button("Switch to light mode").click()
        expect(page.locator("html")).to_have_attribute("data-theme", "light")
        screen(page, "wati-analytics")
        active_pane.get_by_label("From date and time").fill("2021-06-01T09:45")
        active_pane.get_by_label("To date and time").fill("2021-06-01T09:44")
        expect(active_pane.locator(".traffic-range-inline [role=alert]")).to_be_visible()
        active_pane.get_by_label("To date and time").fill("2021-06-01T09:45")
        screen(page, "custom")
        totals = active_pane.locator(".traffic-totals dd")
        expect(totals.first).to_have_text("2")
        expect(totals.nth(1)).to_have_text("1")
        expect(totals.nth(2)).to_have_text("1")
        expect(active_pane.locator(".traffic-recent tbody tr")).to_have_count(2)
        button("Send template message").click()
        expect(totals.first).to_have_text("1")
        expect(totals.nth(2)).to_have_text("1")
        expect(active_pane.locator(".traffic-recent tbody tr")).to_have_count(1)
        expect(active_pane.locator(".traffic-recent")).to_contain_text("Template paused")
        button("Clear Send template message filter").click()
        button("List templates").click()
        expect(totals.nth(1)).to_have_text("1")
        expect(totals.nth(2)).to_have_text("0")
        expect(active_pane.locator(".traffic-recent")).to_contain_text("GET /api/ext/v3/messageTemplates")
        active_pane.get_by_label("WATI analytics source").select_option(label="All applications")
        expect(totals.first).to_have_text("1")
        active_pane.get_by_label("Filter analytics by API").select_option("conversations_sendtext")
        expect(totals.first).to_have_text("0")
        expect(totals.nth(3)).to_have_text("—")
        expect(active_pane.locator(".traffic-recent")).to_have_count(0)
        button("Clear Send text message filter").click()
        expect(totals.first).to_have_text("2")
        button("Failures").click()
        expect(active_pane.locator(".traffic-failures")).to_contain_text("Template paused")


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0], "WatiBrowser.test_screen"], verbosity=2)
