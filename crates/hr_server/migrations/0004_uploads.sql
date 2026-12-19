-- Large uploads that arrive in pieces, straight to storage when it is
-- S3-style, and are read later by the background worker.
CREATE TABLE uploads (
    id                 uuid PRIMARY KEY,
    org_id             uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    user_id            uuid REFERENCES users(id) ON DELETE SET NULL,
    job_id             uuid NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    filename           text NOT NULL,
    size_bytes         bigint NOT NULL CHECK (size_bytes > 0),
    part_size          bigint NOT NULL,
    parts              int NOT NULL CHECK (parts BETWEEN 1 AND 10000),
    storage_key        text NOT NULL,
    storage_upload_id  text NOT NULL,
    backend            text NOT NULL,
    status             text NOT NULL CHECK (status IN ('receiving','queued','reading','done','failed','cancelled')),
    report             jsonb,
    error              text,
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now(),
    expires_at         timestamptz NOT NULL
);
CREATE INDEX uploads_org ON uploads(org_id, created_at DESC);
CREATE INDEX uploads_open ON uploads(status, expires_at);
