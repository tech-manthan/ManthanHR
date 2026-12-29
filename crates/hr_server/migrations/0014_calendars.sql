-- Interviewers' own calendars, read for free and busy times only.

CREATE TABLE user_calendars (
    user_id       UUID PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    org_id        UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    provider      TEXT NOT NULL CHECK (provider IN ('google', 'microsoft')),
    account_email TEXT NOT NULL,
    refresh_token TEXT NOT NULL,           -- encrypted
    last_error    TEXT,
    connected_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE calendar_signins (
    state_hash TEXT PRIMARY KEY,
    org_id     UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    provider   TEXT NOT NULL,
    verifier   TEXT NOT NULL,              -- PKCE verifier, encrypted
    expires_at TIMESTAMPTZ NOT NULL
);

SELECT manthanhr_protect(t::regclass) FROM unnest(ARRAY['user_calendars', 'calendar_signins']) AS t;
