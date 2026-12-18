# ADR 0010. WATI applications, templates and operation limits

## Decision

Keep endpoint identities in a single Rust catalog in `crates/shared/src/wati.rs` derived from the WATI 2.8 operation definitions, retained legacy routes and v1/v2 compatibility routes. Use the documentation identifier as the stable policy key. Review path and identifier changes against existing rules before updating the catalog. Both gateway entry points resolve the same method and path pattern. Static routes take precedence over parameter matches. Parameters, query strings and trailing slashes do not create counter buckets.

Persist a unique per-application rule with the tenant composite foreign key. The gateway loads it with key, application and connection policies, then evaluates all counters in the same atomic DragonflyDB script. A rate change keeps the rule ID and current bucket. Removing and recreating a rule creates a new bucket. This is a per-request control. Bulk sends and alternate APIs need their own restrictions.

Templates are connection resources. The management API authorizes read and write operations separately, verifies CSRF on writes, resolves an active WATI connection within the organization and uses its encrypted credential. List requests use V3 on the origin. Creation uses the workspace-specific V1 path. The adapter pins validated destinations, disables redirects and environment proxies, and bounds concurrency, time and response size. Audit intent before calling the provider and record the outcome separately. If the outcome is uncertain, check WATI before retrying.

App-facing examples use the app slug, app bearer token and connection ID. A credential collision across tenant-local slugs fails closed. Upstream token rotation is blocked on both gateway entry points. Template selection only builds a request example. To restrict what the client can actually invoke, configure gateway access policies. Management permissions on dashboard controls do not restrict an independently authenticated gateway app.

## Consequences

WATI calls are classified using safe operation paths and selected status fields. Gateway logging is best effort with a bounded shutdown drain. A durable, reconciled usage pipeline is still pending. Existing analytics rows are untouched by this migration. The catalog has no runtime dependency on the WATI documentation site.
