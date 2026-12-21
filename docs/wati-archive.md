# WATI document archive

The archive is disabled by default. Enable it only for organizations authorized to store and search these records. The dashboard should use trusted HTTPS. An organization owner or admin with usage access can search and download original files. These actions are audited without recording the query or result in the audit log.

## Configure an existing installation

Use the existing APIMAN master key on both management and gateway. Protect it and back it up separately. Changing it without migrating the encrypted records can make the records unreadable. Reserve disk and backup space for originals, indexes, and PostgreSQL WAL.

In the deployment directory find the organization IDs with the existing Compose environment.

```sh
cd /opt/apiman
docker compose -f docker-compose.yml -f docker-compose.prod.yml exec -T postgres psql -U apiman -d apiman -c 'SELECT id, slug FROM organizations ORDER BY slug'
```

Set these in the existing .env file. Use only approved organization UUIDs and exact trusted HTTPS file hostnames, separated by commas. No wildcard or scheme.

```dotenv
APIMAN_WATI_ARCHIVE_ORGS=replace-with-authorized-org-uuid
APIMAN_WATI_FILE_HOSTS=ipreport.mapims.edu.in
APIMAN_WATI_RETENTION_DAYS=90
APIMAN_WATI_BACKFILL_DAYS=0
```

For a one-time import, set APIMAN_WATI_BACKFILL_DAYS to the desired number of days, at most the retention window, then reset to 0 after processing. Each gateway start with this option scans eligible older successful sends that have captured request JSON but no archive entries. It looks for complete HTTPS URL values on the approved hosts. This may include non-file links in parameters. Only enable it for hosts dedicated to trusted documents. Expired links, stripped query signatures and old multipart uploads without saved bytes cannot be recovered. Imported files reflect what the server returned at retrieval time. They might differ from the original.

After pulling this version, start the reader and management API first so migration 0018 is installed before sending files.

```sh
compose_archive() { docker compose --profile archive -f docker-compose.yml -f docker-compose.prod.yml "$@"; }
compose_archive up -d --build --no-deps --wait document-reader management-api
compose_archive up -d --build --no-deps --force-recreate gateway dashboard
compose_archive ps
```

Keep the archive profile enabled for future deployments. Do not expose the reader port publicly. The reader runs in a restricted container on a private network with temporary working files in memory. It has no database credentials. No extra cloud AI key or JSON capture is required for new sends.

## Search in chat

Rebuild the management API and dashboard together for patient search. The existing archive schema is sufficient. As an owner or admin, open the assistant and select **Find a patient report** or the **Patient search** icon. Typing “check patient data” also opens the search. Choose a filter or ask directly. Use synthetic values to test.

- “List patient reports today”
- “Patient name Sam Example”
- “Check UHID AB-12345”
- “Patient phone 9000012345”
- “What was the PCV for IP999001 last week?” followed by “above 30?” or “what about yesterday?”
- “Patients with haemoglobin below 11” or “HbA1c above 7”
- “Show archived WATI files last month”
- “When was IP999001 sent?”
- “Patients with packed cell volume above 30% last month”
- “Patients with urine glucose negative last week”
- “Find \"example phrase\" in WATI attachments”
- “Patients with \"bilirubin\" below 1”
- “Which patients have the same PCV value last month?”

Choose **Patient search** before typing private information. While it is active, even unrecognized follow-ups bypass cloud planning, saved chat and speech. The transcript in this tab shows a generic search label and summary. Only the current results show the evidence. **Exit** or close the assistant to clear the filters, attached PDFs and result rows. Ordinary questions outside patient search can go to the selected cloud provider if cloud mode is enabled. No model is trained on the records.

The dashboard sends search criteria to the management API for the active organization. Searches span its applications independently of dashboard chart filters. Name searches match consecutive words in a labeled patient name. IP numbers identify encounters. UHIDs match a complete labeled identifier. A phone search checks the recorded recipient and treats an Indian ten-digit number and its +91 form as equivalent. A recipient could be a caregiver. Phone numbers cannot be used to attach lab results to a patient.

A lab query can include a patient name, IP number or UHID. The result and identifier must occur in the same file. Conflicting patient markers exclude the file from this combined search. A lab follow-up keeps the current identifier. Use “patients with PCV above 30” to search across patients again. A follow-up with just a date keeps the previous filter. “All dates” clears the date restriction.

### When a report is missing

The WATI chart counts calls. A successful send can have no attachment, or its attachment may never have been archived. Zero files checked means there were no archive entries to search for that period. Zero matches after checking files means the filters did not match the available evidence. Check the processing status under **Browse WATI archive** and verify the configured organization, trusted hosts, archive profile and import window above.

When an authorized name, IP, UHID or recipient search finds no matching attachment, the assistant checks up to 1,000 recent WATI send attempts for the period. It searches available captured request fields and filenames in the browser. The result shows coverage and possible matches separately from documents. Open a call to check its request and delivery status. The request may refer to another person. The assistant never treats call data as lab results. [Request capture](assistant.md#optional-exchange-capture) is optional and does not reconstruct older requests.

For a report on your device, attach a PDF with selectable text using the paperclip. Ask the same name, ID or lab question without dates. The assistant checks only the attached PDFs in the browser and shows a page and matching line, even if no WATI calls were recorded. Add “archive” to the question to check archived WATI files instead. Scanned PDFs need OCR through the archive. Local search does not support send dates, recipient lookup or repeated-value grouping.

Date filters use the browser calendar, Monday through Sunday for last week. With no dates the whole retained archive is searched in pages, independent of the recent-call limit. Times are gateway request log times. Consult the delivery state separately. Recipient numbers may belong to someone other than the patient. One result is shown per matching file, with the first matching line. Repeated numeric values are grouped by distinct IP numbers, which identify encounters and do not establish distinct people. Exports contain sensitive data. Protect them separately.

## Coverage and limitations

* Successful recognized WATI send routes can enqueue validated media links and the first multipart upload. Each approved file is fetched separately after the gateway call. Links must support a direct HTTPS 200 response from a public address with no redirects or extra authentication. Limits are 16 MiB per file and the existing gateway request limit for uploads. Database storage is encrypted with the APIMAN vault. URLs, filenames, phones, bytes and extracted text are protected in this archive. Separate JSON logging, if enabled, can still retain original parameters and links.
* Text PDFs and scanned pages use Poppler and English/Tamil OCR. Up to 50 PDF pages and 180,000 extracted characters are processed, subject to time limits. A PDF page with sufficient embedded text skips OCR, so text inside images on that page may be missed. Images use OCR. Video uses up to 12 sampled frames at five-second intervals, without speech transcription. The reader also handles UTF-8 text and basic DOCX/PPTX text. Other binary formats may be downloadable but unsearchable.
* Structured comparisons expect a label followed by its result on the same line. For example, `Packed Cell Volume 31.5 L % 34.5 - 45` compares 31.5. Flags do not change the number. This does not normalize units, interpret complex tables or verify patient identity. A matching line is evidence for review only. Confirm names, identifiers, result columns, units and dates against the original document. Missing matches do not rule out a send or a result.
* Browse the archive to see processing states. Fetch and extraction are separate tasks with three attempts. Unavailable, blocked, partially read or unsupported files affect coverage. A crash before enqueue or an analytics insertion failure can also leave a send without an archive record. An approved hostname must be configured before sending. Re-enabling a host does not automatically retry a blocked entry.
* The gateway cleans expired documents hourly for enabled organizations based on send time. The default is 90 days, configurable from 1 to 3650. Removing an organization from the list stops collection and scheduled cleanup for it. Plan any required deletion before disabling. Deleting the linked gateway log deletes its archive rows. JSON logs, backups and exports have independent retention.
