# ADR 0003. Request identity and structured events

Accepted on 14 December 2026.

## Decision

Both Axum services use the shared HTTP layer after route registration. Every request reaching it gets a new UUIDv4. An incoming `X-Request-ID` is overwritten. One canonical, lowercase UUIDv4 in `X-Correlation-ID` is accepted to group related calls. Missing, invalid or multiple values fall back to the new request ID. The layer normalizes the headers, puts `RequestIds` in request extensions, instruments the handler and sets both response headers. A correlation ID is untrusted metadata. It grants no permissions and cannot serve as a deduplication key.

Unknown routes use HTTP 404 and `NOT_FOUND`. Unsupported methods use HTTP 405 and `METHOD_NOT_ALLOWED`, preserving the router's `Allow` header. The JSON `error` object includes the code, a static message and both IDs. Readiness retains its health-specific 200 and 503 responses. HEAD has no body. Transport failures before Axum may have no IDs. See the [management contract](../../api/openapi.yaml).

## Logs

Rust service events use one JSON object per line. The subscriber filters out third-party targets even when trace logging is requested. A completed HTTP handler logs service, method, matched route template or `unmatched`, status, latency in milliseconds, both IDs and an error code where available. Unrecognized methods are grouped as `OTHER`. Latency ends when the handler returns a response. Streaming duration and billable usage will need separate measurements.

Only log reviewed fields and sanitized service errors. Never add raw URLs, headers, request bodies, credential-bearing types or driver errors to events. The subscriber cannot sanitize arbitrary strings written by application code. Future provider transport must decide explicitly which metadata may leave the trusted boundary.
