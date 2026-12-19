# APIMAN assistant and call details

## Upgrade

Rebuild management, gateway and dashboard from the same checkout. Start management first to apply migration 0015. The migration creates one protected **apiman** application with a production environment per organization. If an application already owns the slug, the new application gets a unique suffix. Existing keys are never transferred. The built-in application uses the oldest active connection per provider and picks up newly configured providers. Review the assignments before issuing credentials. Connection replacement, provider credentials, quotas and access policies remain under operator control.

## Using the dashboard

Overview and Analytics open on **Today** in your browser's calendar time zone. Click a chart point or use the arrow keys and Enter to filter a bucket. Pick a preset to widen the range again. Incoming WATI webhooks are events, separate from outbound gateway call totals. One batch request can address multiple recipients. HTTP success alone does not prove delivery.

Open the robot and try these questions.

- “Who used Gemini most yesterday?”
- “Show failed calls this week”
- “WATI videos last month”
- “WATI 9000012345 yesterday”
- “WATI \"Karthi\" last month”
- “Explain this chart” in Analytics

The assistant opens available menus, highlights controls and applies filters. Click outside the panel to interrupt navigation. Enable the speaker for browser speech synthesis. The browser or operating system may use an online voice. Keep voice off for private results. The assistant cannot send messages, manage keys, modify policies or control the desktop.

General usage totals and application rankings use the full selected interval. Search results and exports examine **at most 1,000 recent calls** after filtering by date, application, provider, WATI channel and outcome. Phone, filename, media and text matches are clues in recorded request data. They do not verify a person's identity, the contents of a video, or that a message was delivered. WATI assistant searches focus on send operations, or on send and webhook routes together. The outcome filter applies to call rows. Charts include both outcomes. Choose PDF, Excel XML, CSV or JSON for the current results. Exports can contain sensitive data.

## Optional exchange capture

Capture is off by default. To enable it for **all organizations on this gateway**, set `APIMAN_CAPTURE_JSON=1` in the gateway environment and recreate the gateway. Only organization owners and admins can read captured exchanges. Open **Analytics → Recent gateway calls → Request & reply**. Requests that predate capture cannot be reconstructed.

The gateway stores bounded JSON (32 KiB per side), selected WATI query parameters and numeric targets, and metadata for the first recognized WATI multipart upload. Headers are excluded. Recognized secret fields and bearer strings are masked. Arbitrary text or uncommon secret formats may still contain confidential data. Streaming, non-JSON, truncated and early failure responses may have no body. No binary attachments are stored.

Captured data is ordinary PostgreSQL JSON in `gateway_request_logs.exchange`. There is no automatic expiration. Before enabling capture, review tenant consent, database access, backups, retention and export practices. Disabling capture stops future collection and leaves existing records intact.

To search inside documents, select up to 20 local text PDFs in the assistant (12 MiB, 100 pages and one million extracted characters each). Use HTTPS or localhost. Files are read in the browser and cleared on closing the assistant. Search by a quoted name. A matching SHA-256 digest links an identical uploaded file. A filename match without a digest is only a possible link. The assistant does not download links or perform OCR.

## Optional Groq and Gemini

1. Configure active Groq and Gemini provider connections and check the built-in application's assignments.
2. As owner, open **Applications → apiman → Assistant connection → Issue assistant key**. Select and copy the masked value before leaving. The new key has only `chat:groq` and `chat:gemini` scopes.
3. Set the management server's `APIMAN_ASSISTANT_KEY`, `APIMAN_GROQ_MODEL` and `APIMAN_GEMINI_MODEL` to that key and available model IDs. Compose passes these settings and uses the internal gateway. Outside Compose, set `APIMAN_ASSISTANT_GATEWAY` to the trusted gateway origin (default http://127.0.0.1:2008). For multiple organizations, explicitly pass `APIMAN_ASSISTANT_KEY_<organization UUID without hyphens in lowercase>` per organization. The server checks the key belongs to the organization's built-in application.
4. Recreate management. Open the robot as owner and switch **Local only** to **Groq / Gemini**. The service attempts Groq first, then Gemini. Model calls consume gateway quota and appear in traffic.

AI mode sends the question and screen name to the provider for menu and filter interpretation. The browser computes results from authorized analytics. Recognized local searches and searches with selected PDFs bypass cloud planning. Keep local mode on for sensitive questions because automated detection is incomplete. No model training occurs.
