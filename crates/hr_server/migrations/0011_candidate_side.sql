-- What candidates and referees do themselves: the self-service page, data
-- requests, booking an interview time, tests, references and background
-- checks.

CREATE TABLE candidate_links (
    id            uuid PRIMARY KEY,
    org_id        uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    candidate_id  uuid NOT NULL REFERENCES candidates(id) ON DELETE CASCADE,
    token_hash    text NOT NULL UNIQUE,
    expires_at    timestamptz NOT NULL,
    last_used_at  timestamptz,
    created_at    timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE data_requests (
    id            uuid PRIMARY KEY,
    org_id        uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    candidate_id  uuid REFERENCES candidates(id) ON DELETE SET NULL,
    candidate_name text NOT NULL,
    kind          text NOT NULL CHECK (kind IN ('delete', 'export', 'correct', 'reschedule', 'other')),
    note          text NOT NULL DEFAULT '',
    status        text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'done', 'refused')),
    reply         text NOT NULL DEFAULT '',
    created_at    timestamptz NOT NULL DEFAULT now(),
    closed_at     timestamptz,
    closed_by     uuid REFERENCES users(id) ON DELETE SET NULL
);

CREATE TABLE booking_invites (
    id              uuid PRIMARY KEY,
    org_id          uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    application_id  uuid NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    title           text NOT NULL,
    duration_min    int NOT NULL CHECK (duration_min BETWEEN 5 AND 480),
    mode            text NOT NULL,
    location        text NOT NULL DEFAULT '',
    interviewer_ids uuid[] NOT NULL DEFAULT '{}',
    token_hash      text NOT NULL UNIQUE,
    expires_at      timestamptz NOT NULL,
    status          text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'booked', 'cancelled')),
    interview_id    uuid REFERENCES interviews(id) ON DELETE SET NULL,
    created_by      uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE booking_slots (
    id         uuid PRIMARY KEY,
    org_id     uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    invite_id  uuid NOT NULL REFERENCES booking_invites(id) ON DELETE CASCADE,
    starts_at  timestamptz NOT NULL
);

CREATE TABLE assessments (
    id              uuid PRIMARY KEY,
    org_id          uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    name            text NOT NULL,
    instructions    text NOT NULL DEFAULT '',
    time_limit_min  int CHECK (time_limit_min BETWEEN 1 AND 600),
    pass_percent    int NOT NULL DEFAULT 60 CHECK (pass_percent BETWEEN 0 AND 100),
    questions       jsonb NOT NULL DEFAULT '[]',
    external_url    text,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE assessment_invites (
    id              uuid PRIMARY KEY,
    org_id          uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    assessment_id   uuid NOT NULL REFERENCES assessments(id) ON DELETE CASCADE,
    application_id  uuid NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    token_hash      text NOT NULL UNIQUE,
    expires_at      timestamptz NOT NULL,
    status          text NOT NULL DEFAULT 'sent' CHECK (status IN ('sent', 'started', 'submitted')),
    started_at      timestamptz,
    submitted_at    timestamptz,
    late            boolean NOT NULL DEFAULT false,
    answers         jsonb NOT NULL DEFAULT '{}',
    points          jsonb NOT NULL DEFAULT '{}',
    score           double precision,
    max_score       double precision,
    created_by      uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE reference_requests (
    id              uuid PRIMARY KEY,
    org_id          uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    application_id  uuid NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    referee_name    text NOT NULL,
    referee_email   text NOT NULL DEFAULT '',
    relationship    text NOT NULL DEFAULT '',
    token_hash      text NOT NULL UNIQUE,
    expires_at      timestamptz NOT NULL,
    status          text NOT NULL DEFAULT 'sent' CHECK (status IN ('sent', 'answered', 'declined')),
    questions       jsonb NOT NULL DEFAULT '[]',
    answers         jsonb NOT NULL DEFAULT '{}',
    answered_at     timestamptz,
    created_by      uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE bgv_connections (
    id              uuid PRIMARY KEY,
    org_id          uuid NOT NULL UNIQUE REFERENCES orgs(id) ON DELETE CASCADE,
    provider        text NOT NULL CHECK (provider IN ('authbridge', 'springverify', 'idfy', 'webhook')),
    endpoint        text NOT NULL,
    api_key         text,           -- encrypted
    webhook_secret  text NOT NULL,  -- encrypted
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE background_checks (
    id              uuid PRIMARY KEY,
    org_id          uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    application_id  uuid NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    checks          text[] NOT NULL,
    status          text NOT NULL DEFAULT 'requested' CHECK (status IN ('requested', 'in_progress', 'clear', 'needs_review', 'failed')),
    vendor_ref      text,
    summary         text NOT NULL DEFAULT '',
    report_url      text,
    consent_note    text NOT NULL,
    created_by      uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);

SELECT manthanhr_protect(t::regclass) FROM unnest(ARRAY['candidate_links', 'data_requests', 'booking_invites', 'booking_slots',
    'assessments', 'assessment_invites', 'reference_requests', 'bgv_connections', 'background_checks']) AS t;
