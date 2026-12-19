-- Private chat history. The gateway and the analytics tables do not participate.
CREATE TABLE assistant_turns (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    ciphertext bytea NOT NULL
);
CREATE INDEX assistant_turns_history ON assistant_turns
    (organization_id, user_id, created_at DESC, id DESC);
