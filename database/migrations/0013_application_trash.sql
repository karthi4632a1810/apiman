-- Soft-delete support for applications (trash and restore).

ALTER TABLE applications ADD COLUMN deleted_at TIMESTAMPTZ;

CREATE INDEX applications_organization_deleted_idx
    ON applications (organization_id, deleted_at);
