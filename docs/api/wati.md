# WhatsApp through APIMAN

The following screenshots come from the isolated browser test with a mock WATI account.

[APIs and limits](wati-previews/apis.png) · [Templates](wati-previews/templates.png) · [Call log](wati-previews/calls.png)

## Getting started

1. Under **Providers**, create an active WATI connection. Enter the regional API host and numeric workspace ID from WATI, for example `https://live-mt-server.wati.io/123456`. Omit the trailing API path. Supply the token without the Bearer prefix. Keep the token in the APIMAN vault.
2. Open **WATI Apps → New application**. Choose a name, generate a unique password, and save it in the consuming application's secret store before creating the application. Choose the appropriate connection. The form creates a production environment and a credential scoped to `proxy:wati`. Existing applications assigned through Providers also appear here. Use **Set password** or an existing WATI-scoped application key.
3. Expand an operation in **APIs & limits** to copy the URL or cURL example. Replace placeholders and refer to WATI for required payloads. For multiple connections use the connection picker and keep the `X-APIMAN-Connection-ID` header in the copied example. The application password goes to APIMAN only. Never include the WATI credential in the consuming application.
4. Open **Templates** to read the selected WATI connection's default channel. **New template** submits a standard utility or marketing text template for review. Use named variables such as `{{name}}` with fictional samples. After approval, **Use in API** fills in the send example with the template and parameter names. Replace placeholder values in the consuming app. This action sends no message and grants no extra permissions.
5. Choose **Set limit** next to a specific operation. For example, set **Send template message** to 60 for HRMS and 10 for CRM. Click the count to inspect calls for that operation. In **Call log** choose the current application or **All applications**, filter by result and enable **Live** to refresh the first page every 15 seconds. Expand a row for status, latency, connection and trace IDs.
6. **Change password** invalidates the old bearer password across the application. The replacement issued by this screen is WATI-only. Existing separately issued API keys are unaffected. Choose unique generated passwords, especially if different organizations use the same application name.

App creation requires application and key management permissions plus provider read access. Owners and organization admins can change limits and submit templates. Other roles can view the catalog, templates and call history according to organization permissions. Use access policies on every assigned connection to restrict the underlying transparent routes. The catalog describes documented operations. It does not grant access or verify the subscription, token scopes, channel or WATI plan.

## Sending from another service

For a local app with slug `hrms`, set `APIMAN_APP_PASSWORD` in the calling service's environment. Replace the recipient and template fields before use. Use HTTPS outside isolated development. The following request can send a real WhatsApp message and incur provider charges.

```sh
curl -X POST 'http://localhost:2008/wati/hrms/api/ext/v3/messageTemplates/send' \
  -H "Authorization: Bearer $APIMAN_APP_PASSWORD" \
  -H 'Content-Type: application/json' \
  --data '{"template_name":"order_update","broadcast_name":"hrms","recipients":[{"target":"<country_code_and_number>","custom_params":[{"name":"name","value":"<recipient_name>"}]}]}'
```

APIMAN forwards the provider response. Inspect recipient errors even on HTTP 200. A successful API call does not confirm delivery. Use WATI delivery events for that distinction. Review [the WATI API index](https://docs.wati.io/reference/introduction), [template list](https://docs.wati.io/reference/messagetemplate_getmessagetemplates), [template submission](https://docs.wati.io/reference/createwhatsapptemplatev1) and [send payload guide](https://docs.wati.io/reference/template-message-payload-guide) for provider requirements. The adapter was exercised with a local mock. Live regional behavior, approval and delivery remain unverified.

## Call analytics

**Overview → Application traffic** opens on Today. You can also choose Yesterday, 7 days or 30 days. Select a row to open the application report. Select a provider to narrow the chart and calls. Use **Analytics** in the main navigation to compare applications across the organization.

In **WATI Apps → Analytics**, choose the selected application or **All applications**. The **APIs** table separates operations such as **Send template message** and **List templates** by HTTP method and route. Select an operation to see its trend, success rate, latency, failures and recent calls. **Templates** groups requests that carried a named template. Listing templates can count as an API call without naming a template.

**Daily**, **Monthly** and **Yearly** show 30 days, 12 months and 5 years respectively, including the current partial period. **Custom** accepts dates and times in the browser’s time zone, including both selected minutes. It chooses hourly, daily, monthly or yearly groups based on the range. Hover or use the arrow keys on the chart to read individual counts. Click or press Enter to narrow the time range. The table button shows exact counts for every period, including zeroes. The outcome filter applies to the recent call log.

## Limits and logging

Each rule counts requests per application and WATI operation across keys and connections. A batch counts once. Limits use fixed minute windows and combine with existing policies. The v1 send, v3 send, scheduling and session APIs are distinct operations. Set a limit on each relevant operation and a broader app policy when a shared ceiling is needed. A rejected request returns 429 before WATI is contacted. If DragonflyDB cannot enforce an active limit, the gateway rejects the call with 503.

Application totals in the WATI sidebar count all recorded calls across connections. **APIs & limits** covers the last 24 hours. **Analytics** uses the selected time range. The call log is scoped to authenticated gateway traffic. Dashboard template administration is recorded in Audit. Login failures and invalid app credentials cannot be attributed to a verified app. By default, gateway logs omit query strings, bodies and recipient path values for recognized WATI operations. See [optional exchange capture](../assistant.md#optional-exchange-capture) for exceptions. Uncataloged WATI paths show as `/other` and only broader policies apply to them.

These logs use bounded, asynchronous PostgreSQL inserts. Database failures, abrupt termination and saturation can cause gaps. Check gateway logs for failed inserts. Provider responses larger than the 32 KiB inspection window may only have HTTP-level classification. These counts are unsuitable for billing.

## Upgrade

Back up the target database and check the resolved deployment settings before starting management. Rebuild both Rust services. The management API applies migrations 0008 and 0009 automatically. Creating the log index can temporarily block writes. Allow management readiness to succeed before updating the gateway, then refresh the dashboard. Older gateway instances cannot enforce endpoint limits. In a local Compose checkout with healthy dependencies, the following commands update only the application services.

```sh
docker compose build management-api gateway
docker compose up -d --no-deps --wait management-api
docker compose up -d --no-deps --wait gateway
```

The two service health probes should return 200 at `/health/ready`. See the [management contract](openapi.yaml) and [decision record](../architecture/decision-records/0010-wati-operations.md).

## Troubleshooting a catalog 404

A healthy management container can still be running an older build. Check the catalog route through the dashboard proxy without a session or a real application ID.

```sh
id=00000000-0000-0000-0000-000000000000
curl -sS -I -o /dev/null -w '%{http_code}\n' "http://localhost:1008/api/v1/organizations/$id/applications/$id/wati/endpoints"
```

- **401** means the route exists and requires authentication. If the signed-in catalog still returns 404, refresh the application list and check the selected organization's WATI assignment in **Providers**.
- **404** means the route is missing. Check the management logs for `route="unmatched"` using the original request ID. If port 3008 returns 401 for the same check, inspect the dashboard proxy. If both return 404, follow the upgrade steps above and click **Retry** in **WATI Apps → APIs & limits**. Existing applications and passwords can stay in place.
