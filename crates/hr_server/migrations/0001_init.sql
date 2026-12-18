-- Phase 1 schema. Every company-owned table carries org_id, and every query
-- in the server filters on it, so one company never sees another's data.

CREATE TABLE orgs (
    id              UUID PRIMARY KEY,
    name            TEXT NOT NULL,
    slug            TEXT NOT NULL UNIQUE,          -- careers page address: /careers/<slug>
    plan            TEXT NOT NULL DEFAULT 'trial',
    privacy_email   TEXT NOT NULL DEFAULT '',
    retention_days  INTEGER NOT NULL DEFAULT 365,
    consent_text    TEXT NOT NULL DEFAULT '',
    brand_color     TEXT NOT NULL DEFAULT '#2f5bea',
    about           TEXT NOT NULL DEFAULT '',
    setup_complete  BOOLEAN NOT NULL DEFAULT FALSE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE users (
    id              UUID PRIMARY KEY,
    org_id          UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    email           TEXT NOT NULL UNIQUE,          -- stored lower-case
    name            TEXT NOT NULL,
    password_hash   TEXT NOT NULL,
    role            TEXT NOT NULL CHECK (role IN ('owner','admin','recruiter','interviewer','viewer')),
    active          BOOLEAN NOT NULL DEFAULT TRUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX users_org ON users(org_id);

CREATE TABLE sessions (
    token_hash      TEXT PRIMARY KEY,              -- sha256 of the bearer token
    user_id         UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at      TIMESTAMPTZ NOT NULL
);
CREATE INDEX sessions_user ON sessions(user_id);

-- Feature flags and config values set above the file defaults.
-- scope: 'platform' (scope_id ''), 'plan' (plan name), 'org' (org id), 'user' (user id)
CREATE TABLE flag_values (
    scope           TEXT NOT NULL CHECK (scope IN ('platform','plan','org','user')),
    scope_id        TEXT NOT NULL,
    key             TEXT NOT NULL,
    value           JSONB NOT NULL,
    updated_by      UUID,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (scope, scope_id, key)
);

CREATE TABLE jobs (
    id              UUID PRIMARY KEY,
    org_id          UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    title           TEXT NOT NULL,
    description     TEXT NOT NULL,
    required_skills TEXT[] NOT NULL DEFAULT '{}',
    nice_skills     TEXT[] NOT NULL DEFAULT '{}',
    min_years       DOUBLE PRECISION,
    location        TEXT,
    remote          BOOLEAN NOT NULL DEFAULT FALSE,
    employment_type TEXT NOT NULL DEFAULT 'Full-time',
    status          TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('draft','open','closed')),
    on_careers_page BOOLEAN NOT NULL DEFAULT TRUE,
    created_by      UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX jobs_org ON jobs(org_id);

CREATE TABLE candidates (
    id               UUID PRIMARY KEY,
    org_id           UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    name             TEXT NOT NULL,
    email            TEXT,
    email_norm       TEXT,
    phone            TEXT,
    phone_norm       TEXT,
    location         TEXT,
    years_experience DOUBLE PRECISION,
    skills           TEXT[] NOT NULL DEFAULT '{}',
    resume_text      TEXT NOT NULL DEFAULT '',
    profile_url      TEXT,
    links            TEXT[] NOT NULL DEFAULT '{}',
    open_to_work     BOOLEAN NOT NULL DEFAULT FALSE,
    consent          BOOLEAN NOT NULL DEFAULT FALSE,
    consent_at       TIMESTAMPTZ,
    consent_text     TEXT,
    source           TEXT NOT NULL,
    notes            TEXT NOT NULL DEFAULT '',
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX candidates_org ON candidates(org_id);
CREATE INDEX candidates_email ON candidates(org_id, email_norm) WHERE email_norm IS NOT NULL;
CREATE INDEX candidates_phone ON candidates(org_id, phone_norm) WHERE phone_norm IS NOT NULL;

CREATE TABLE candidate_sources (
    id              UUID PRIMARY KEY,
    org_id          UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    candidate_id    UUID NOT NULL REFERENCES candidates(id) ON DELETE CASCADE,
    source          TEXT NOT NULL,                 -- careers_page, upload, csv, imap, webhook
    source_ref      TEXT NOT NULL DEFAULT '',      -- file name, row number, message id
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX candidate_sources_cand ON candidate_sources(candidate_id);

CREATE TABLE candidate_files (
    id              UUID PRIMARY KEY,
    org_id          UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    candidate_id    UUID NOT NULL REFERENCES candidates(id) ON DELETE CASCADE,
    filename        TEXT NOT NULL,
    content_type    TEXT NOT NULL,
    storage_key     TEXT NOT NULL,
    size_bytes      BIGINT NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX candidate_files_cand ON candidate_files(candidate_id);

CREATE TABLE applications (
    id              UUID PRIMARY KEY,
    org_id          UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    job_id          UUID NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    candidate_id    UUID NOT NULL REFERENCES candidates(id) ON DELETE CASCADE,
    stage           TEXT NOT NULL DEFAULT 'New',
    score           DOUBLE PRECISION NOT NULL DEFAULT 0,
    score_detail    JSONB NOT NULL DEFAULT '{}',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (job_id, candidate_id)
);
CREATE INDEX applications_job ON applications(job_id, score DESC);

CREATE TABLE stage_events (
    id              UUID PRIMARY KEY,
    org_id          UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    application_id  UUID NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    from_stage      TEXT,
    to_stage        TEXT NOT NULL,
    by_user         UUID REFERENCES users(id) ON DELETE SET NULL,
    at              TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX stage_events_app ON stage_events(application_id, at);

-- Inboxes and other connectors that bring applications in.
CREATE TABLE intake_sources (
    id              UUID PRIMARY KEY,
    org_id          UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    kind            TEXT NOT NULL CHECK (kind IN ('imap')),
    name            TEXT NOT NULL,
    config          JSONB NOT NULL,                -- secrets inside are encrypted
    job_id          UUID REFERENCES jobs(id) ON DELETE SET NULL,
    enabled         BOOLEAN NOT NULL DEFAULT TRUE,
    last_run_at     TIMESTAMPTZ,
    last_status     TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE intake_log (
    id              UUID PRIMARY KEY,
    org_id          UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    source          TEXT NOT NULL,
    source_id       UUID,
    job_id          UUID,
    item            TEXT NOT NULL,                 -- file name or message subject
    outcome         TEXT NOT NULL CHECK (outcome IN ('added','merged','skipped','failed')),
    message         TEXT NOT NULL DEFAULT '',
    candidate_id    UUID,
    at              TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX intake_log_org ON intake_log(org_id, at DESC);

CREATE TABLE audit_log (
    id              UUID PRIMARY KEY,
    org_id          UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    user_id         UUID,
    action          TEXT NOT NULL,
    entity          TEXT NOT NULL,
    entity_id       TEXT,
    detail          JSONB NOT NULL DEFAULT '{}',
    at              TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX audit_log_org ON audit_log(org_id, at DESC);

-- Work done outside a request: inbox checks and webhook deliveries.
CREATE TABLE background_jobs (
    id              UUID PRIMARY KEY,
    org_id          UUID REFERENCES orgs(id) ON DELETE CASCADE,
    kind            TEXT NOT NULL,
    payload         JSONB NOT NULL DEFAULT '{}',
    status          TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued','running','done','failed')),
    attempts        INTEGER NOT NULL DEFAULT 0,
    run_after       TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_error      TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX background_jobs_ready ON background_jobs(status, run_after);
