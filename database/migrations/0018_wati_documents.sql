-- File, download source, recipient metadata and extracted pages are sealed independently.
CREATE TABLE wati_documents (
    id uuid PRIMARY KEY,
    log_id uuid NOT NULL REFERENCES gateway_request_logs(id) ON DELETE CASCADE,
    ordinal integer NOT NULL,
    metadata bytea NOT NULL,
    source bytea,
    original bytea,
    pages bytea,
    status text NOT NULL,
    imported boolean NOT NULL DEFAULT false,
    attempts integer NOT NULL DEFAULT 0,
    next_attempt timestamptz NOT NULL DEFAULT now(),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (log_id, ordinal)
);
CREATE INDEX wati_document_queue ON wati_documents(next_attempt) WHERE status IN ('fetch','extract');
CREATE INDEX wati_document_time ON wati_documents(created_at);
