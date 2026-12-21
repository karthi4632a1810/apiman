# APIMAN assistant and call details

## Upgrade

Rebuild management, gateway and dashboard from the same checkout. Start management first to apply migrations through 0018. Migration 0015 creates one protected **apiman** application with a production environment per organization. If an application already owns the slug, the new application gets a unique suffix. Existing keys are never transferred. The built-in application uses the oldest active connection per provider and picks up newly configured providers. Review the assignments before issuing credentials. Connection replacement, provider credentials, quotas and access policies remain under operator control.

## Using the dashboard

Overview and Analytics open on **Today** in your browser's calendar time zone. Click a chart point or use the arrow keys and Enter to filter a bucket. Pick a preset to widen the range again. Incoming WATI webhooks are events, separate from outbound gateway call totals. One batch request can address multiple recipients. HTTP success alone does not prove delivery.

Open the robot and try these questions.

- “Who used Gemini most yesterday?”
- “Show failed calls this week”
- “WATI videos last month”
- “WATI 9000012345 yesterday”
- “WATI \"Karthi\" last month”
- “Explain this chart” in Analytics

## Quiet chat and optional help

While chat is open, changing menus or filters only updates the context label. The assistant responds when you ask. After a question, closing chat enables silent suggestions in this tab. Four filter changes within a minute, a visible error, a slow load, a narrow table or a long pause can prompt an offer. A request taking longer than eight seconds does not establish a network fault. The offline message uses the browser’s connectivity signal.

After three minutes without input, you may see a check-in. Returning after three minutes in a background tab can trigger a recap offer. Tips disappear after 24 seconds and are spaced at least 90 seconds apart. Dismiss one with × or choose **Mute tips**. You can turn them back on in chat. Suggestions never download a report without a click. A PDF offer creates a summary for the current chart range, distinct from exporting individual result rows.

## Conversation memory

Migration 0016 creates a PostgreSQL archive of encrypted questions and answers, scoped by authenticated user and organization. Memory starts on. The last 30 saved exchanges load when you open the panel. Older turns can be searched with “What did I ask this morning?”, “What did we discuss last month?”, “Do you remember that phone number?” or “What did I ask about WATI two months ago?”. Dates use your browser's local calendar. A saved phone mention cannot establish the owner's identity.

**Memory paused** stops saving and retrieval on this browser. Previous messages remain visible in this tab. Use **Clear conversation → Delete my chats** to remove saved exchanges for your account in this organization and reset the local history. Conversation records have no automatic expiry. Keep the server master key and version available to read saved chats. Deletion does not remove backups or independent gateway logs.

Conversation text can contain names, numbers, and report summaries. Do not enter credentials. The archive excludes raw result rows, PDF contents, tip messages, and passive interaction history. The browser keeps the last 80 navigation states and 60 visible messages in memory. Closing the panel clears PDF text and result rows. Reloading, signing out or changing organizations clears the in-tab navigation history. The guide observes supported controls and activity timestamps inside APIMAN. It does not record screenshots, typed keystrokes, or mouse coordinates.

Try “What is this?”, “What did I do?”, “Go back 2 steps”, or “Go back to my webhook filter”. Back restores supported views and selections. It never undoes a write. Choose Slow, Natural or Fast to set the animated pointer speed.

The shared WATI callback is displayed under the built-in **apiman** receiver, including for historical events. Select WATI and Webhook only to see incoming event totals and outgoing webhook management calls separately. The event list identifies the sending application when matched. The original sender keeps the delivery result on its outgoing call. Filtering the event list by status leaves the overall chart unchanged.

The assistant opens available menus, highlights controls and applies filters. Click outside the panel to interrupt navigation. Enable the speaker for browser speech synthesis. The browser or operating system may use an online voice. Keep voice off for private results. The assistant cannot send messages, manage keys, modify policies or control the desktop.

General usage totals and application rankings use the full selected interval. Search results and exports examine **at most 1,000 recent calls** after filtering by date, application, provider, WATI channel and outcome. Phone, filename, media and text matches are clues in recorded request data. They do not verify a person's identity, the contents of a video, or that a message was delivered. WATI assistant searches focus on send operations, or on send and webhook routes together. The outcome filter applies to call rows. Charts include both outcomes. Choose PDF, Excel XML, CSV or JSON for the current results. Exports can contain sensitive data.

## Optional exchange capture

Capture is off by default. To enable it for **all organizations on this gateway**, set `APIMAN_CAPTURE_JSON=1` in the gateway environment and recreate the gateway. Only organization owners and admins can read captured exchanges. Open **Analytics → Recent gateway calls → Request & reply**. Requests that predate capture cannot be reconstructed.

The gateway stores bounded JSON (32 KiB per side), selected WATI query parameters and numeric targets, and metadata for the first recognized WATI multipart upload. Headers are excluded. Recognized secret fields and bearer strings are masked. Arbitrary text or uncommon secret formats may still contain confidential data. Streaming, non-JSON, truncated and early failure responses may have no body. JSON capture does not store binary attachments. The [optional encrypted WATI archive](wati-archive.md) stores files separately.

Captured data is ordinary PostgreSQL JSON in `gateway_request_logs.exchange`. There is no automatic expiration. Before enabling capture, review tenant consent, database access, backups, retention and export practices. Disabling capture stops future collection and leaves existing records intact.

To search inside documents, select up to 20 local text PDFs in the assistant (12 MiB, 100 pages and one million extracted characters each). Use HTTPS or localhost. Files are read in the browser and cleared on closing the assistant. Search by a quoted name. A matching SHA-256 digest links an identical uploaded file. A filename match without a digest is only a possible link. The assistant does not download links or perform OCR.

## Optional Groq and Gemini

1. Configure active Groq and Gemini provider connections and check the built-in application's assignments.
2. As owner, open **Applications → apiman → Assistant connection → Issue assistant key**. Select and copy the masked value before leaving. The new key has only `chat:groq` and `chat:gemini` scopes.
3. Set the management server's `APIMAN_ASSISTANT_KEY`, `APIMAN_GROQ_MODEL` and `APIMAN_GEMINI_MODEL` to that key and available model IDs. Compose passes these settings and uses the internal gateway. Outside Compose, set `APIMAN_ASSISTANT_GATEWAY` to the trusted gateway origin (default http://127.0.0.1:2008). For multiple organizations, explicitly pass `APIMAN_ASSISTANT_KEY_<organization UUID without hyphens in lowercase>` per organization. The server checks the key belongs to the organization's built-in application.
4. Recreate management. Open the robot as owner and switch **Local only** to **Groq / Gemini**. The service attempts Groq first, then Gemini. Model calls consume gateway quota and appear in traffic.

AI mode sends the question, screen name and up to five recent menu and filter summaries (period, provider, channel, outcome and event status) to the provider for menu and filter interpretation. The browser computes results from authorized analytics. Recognized local searches and searches with selected PDFs bypass cloud planning. Keep local mode on for sensitive questions because automated detection is incomplete. No model training occurs.

## Captions and call details

Captions start enabled. New replies appear above the open assistant one phrase at a time. **Speak replies** controls audio separately. With audio off, captions advance at a timed reading pace. Turn **Captions** off to keep the chat transcript alone.

Select the provider badge and application in Recent calls or assistant results, or expand a WATI call and select its badge. The detail window includes timing, provider status, delivery events, diagnostics and trace IDs. When capture is enabled, expand the request and response JSON for recorded fields. WATI previews use template text available in the connection’s cached catalog at send time. They can differ from the delivered message. Unresolved placeholders stay visible. For supported short Gemini and chat-completion streams, only the first result’s visible text is reconstructed from up to 32 KiB of stream data. Unified non-streaming successes show the normalized reply. Upstream errors may include the provider’s JSON error body.
