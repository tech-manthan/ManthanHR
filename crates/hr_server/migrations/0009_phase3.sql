-- Phase 3: job boards, WhatsApp and the agency portal.

-- ---------- Job boards ----------
-- A company's connection to a job board's official posting API, or to a
-- webhook (n8n, Zapier) that posts for it. Keys are encrypted.
CREATE TABLE job_boards (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    board       text NOT NULL CHECK (board IN ('naukri', 'indeed', 'linkedin', 'foundit', 'webhook')),
    name        text NOT NULL,
    endpoint    text NOT NULL,
    api_key     text,
    enabled     boolean NOT NULL DEFAULT true,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE job_postings (
    id           uuid PRIMARY KEY,
    org_id       uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    job_id       uuid NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    board_id     uuid NOT NULL REFERENCES job_boards(id) ON DELETE CASCADE,
    status       text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'posted', 'failed', 'closing', 'closed')),
    external_id  text,
    url          text,
    error        text,
    updated_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (job_id, board_id)
);

-- ---------- WhatsApp ----------
CREATE TABLE whatsapp_accounts (
    id               uuid PRIMARY KEY,
    org_id           uuid NOT NULL UNIQUE REFERENCES orgs(id) ON DELETE CASCADE,
    phone_number_id  text NOT NULL,
    display_number   text NOT NULL DEFAULT '',
    access_token     text NOT NULL,   -- encrypted
    app_secret       text NOT NULL,   -- encrypted; checks the webhook's signature
    verify_token     text NOT NULL,   -- made by the server, shown to the admin once
    job_id           uuid REFERENCES jobs(id) ON DELETE SET NULL,  -- where resumes sent by WhatsApp go
    enabled          boolean NOT NULL DEFAULT true,
    created_at       timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE candidates ADD COLUMN whatsapp_opt_in boolean NOT NULL DEFAULT false;
ALTER TABLE candidates ADD COLUMN whatsapp_opt_in_at timestamptz;
ALTER TABLE candidates ADD COLUMN whatsapp_opt_in_how text;
CREATE TABLE whatsapp_messages (
    id            uuid PRIMARY KEY,
    org_id        uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    candidate_id  uuid REFERENCES candidates(id) ON DELETE CASCADE,
    wa_id         text NOT NULL,          -- the person's WhatsApp number
    direction     text NOT NULL CHECK (direction IN ('in', 'out')),
    kind          text NOT NULL,          -- text, template, document, ...
    body          text NOT NULL DEFAULT '',
    wa_message_id text,
    status        text NOT NULL DEFAULT 'sent',
    error         text,
    sent_by       uuid REFERENCES users(id) ON DELETE SET NULL,
    at            timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX whatsapp_messages_candidate ON whatsapp_messages(org_id, candidate_id, at);
CREATE INDEX whatsapp_messages_wa ON whatsapp_messages(org_id, wa_id, at);
CREATE UNIQUE INDEX whatsapp_messages_once ON whatsapp_messages(org_id, wa_message_id);

-- ---------- Agency portal ----------
CREATE TABLE agencies (
    id              uuid PRIMARY KEY,
    org_id          uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    name            text NOT NULL,
    contact_email   text NOT NULL DEFAULT '',
    fee_terms       text NOT NULL DEFAULT '',
    ownership_days  int NOT NULL DEFAULT 90 CHECK (ownership_days BETWEEN 0 AND 730),
    active          boolean NOT NULL DEFAULT true,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE agency_users (
    id             uuid PRIMARY KEY,
    org_id         uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    agency_id      uuid NOT NULL REFERENCES agencies(id) ON DELETE CASCADE,
    email          text NOT NULL,
    name           text NOT NULL,
    password_hash  text,
    invite_hash    text UNIQUE,
    invite_expires timestamptz,
    active         boolean NOT NULL DEFAULT true,
    created_at     timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, email)
);
CREATE TABLE agency_sessions (
    token_hash      text PRIMARY KEY,
    agency_user_id  uuid NOT NULL REFERENCES agency_users(id) ON DELETE CASCADE,
    org_id          uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    expires_at      timestamptz NOT NULL
);
CREATE TABLE agency_jobs (
    agency_id  uuid NOT NULL REFERENCES agencies(id) ON DELETE CASCADE,
    job_id     uuid NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    org_id     uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    PRIMARY KEY (agency_id, job_id)
);
-- Which agency put a candidate forward first, and until when that counts.
CREATE TABLE agency_claims (
    candidate_id  uuid NOT NULL REFERENCES candidates(id) ON DELETE CASCADE,
    agency_id     uuid NOT NULL REFERENCES agencies(id) ON DELETE CASCADE,
    org_id        uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    job_id        uuid REFERENCES jobs(id) ON DELETE SET NULL,
    submitted_by  uuid REFERENCES agency_users(id) ON DELETE SET NULL,
    claimed_at    timestamptz NOT NULL DEFAULT now(),
    expires_at    timestamptz NOT NULL,
    PRIMARY KEY (candidate_id, agency_id)
);
ALTER TABLE applications ADD COLUMN agency_id uuid REFERENCES agencies(id) ON DELETE SET NULL;

SELECT manthanhr_protect(t::regclass) FROM unnest(ARRAY['job_boards', 'job_postings', 'whatsapp_accounts', 'whatsapp_messages',
    'agencies', 'agency_users', 'agency_sessions', 'agency_jobs', 'agency_claims']) AS t;
