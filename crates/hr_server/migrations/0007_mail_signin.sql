-- Gmail and Outlook through their own sign-in (OAuth), and WhatsApp as an
-- intake source.
ALTER TABLE intake_sources DROP CONSTRAINT IF EXISTS intake_sources_kind_check;
ALTER TABLE intake_sources ADD CONSTRAINT intake_sources_kind_check CHECK (kind IN ('imap', 'gmail', 'outlook', 'whatsapp'));

-- A sign-in that was started and not yet confirmed. The state value sent to
-- Google or Microsoft is stored only as a hash and works once.
CREATE TABLE mail_signins (
    id             uuid PRIMARY KEY,
    org_id         uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    user_id        uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    provider       text NOT NULL CHECK (provider IN ('gmail', 'outlook')),
    state_hash     text NOT NULL UNIQUE,
    verifier       text NOT NULL,           -- PKCE verifier, encrypted
    name           text NOT NULL,
    job_id         uuid REFERENCES jobs(id) ON DELETE SET NULL,
    folder         text NOT NULL DEFAULT '',
    account_email  text,
    refresh_token  text,                    -- encrypted
    status         text NOT NULL DEFAULT 'started' CHECK (status IN ('started', 'signed_in', 'done')),
    expires_at     timestamptz NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now()
);

-- Messages already read from a mailbox, so nothing is read twice and the app
-- never needs the right to change the mailbox.
CREATE TABLE mailbox_seen (
    source_id   uuid NOT NULL REFERENCES intake_sources(id) ON DELETE CASCADE,
    org_id      uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    message_id  text NOT NULL,
    seen_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (source_id, message_id)
);

SELECT manthanhr_protect('mail_signins');
SELECT manthanhr_protect('mailbox_seen');
