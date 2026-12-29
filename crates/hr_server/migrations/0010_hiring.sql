-- Analytics costs, approvals, offer letters and referrals.

-- What a company spent on hiring (board slots, agency fees, ads), so the
-- reports can show cost per hire. Amounts are in paise (or cents).
CREATE TABLE hiring_costs (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    source      text NOT NULL,
    job_id      uuid REFERENCES jobs(id) ON DELETE SET NULL,
    amount      bigint NOT NULL CHECK (amount >= 0),
    currency    text NOT NULL DEFAULT 'INR',
    note        text NOT NULL DEFAULT '',
    spent_on    date NOT NULL,
    created_by  uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

-- Approvals: a chain of people who say yes in turn, for a job or an offer.
CREATE TABLE approvals (
    id            uuid PRIMARY KEY,
    org_id        uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    kind          text NOT NULL CHECK (kind IN ('job', 'offer')),
    subject_id    uuid NOT NULL,
    status        text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'approved', 'rejected', 'cancelled')),
    requested_by  uuid REFERENCES users(id) ON DELETE SET NULL,
    note          text NOT NULL DEFAULT '',
    created_at    timestamptz NOT NULL DEFAULT now(),
    decided_at    timestamptz
);
CREATE INDEX approvals_subject ON approvals(org_id, kind, subject_id);
CREATE TABLE approval_steps (
    id           uuid PRIMARY KEY,
    org_id       uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    approval_id  uuid NOT NULL REFERENCES approvals(id) ON DELETE CASCADE,
    position     int NOT NULL,
    approver_id  uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    status       text NOT NULL DEFAULT 'waiting' CHECK (status IN ('waiting', 'pending', 'approved', 'rejected', 'skipped')),
    comment      text NOT NULL DEFAULT '',
    decided_at   timestamptz,
    UNIQUE (approval_id, position)
);
CREATE INDEX approval_steps_approver ON approval_steps(org_id, approver_id, status);

-- Offer letters.
CREATE TABLE offer_templates (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    name        text NOT NULL,
    body        text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);
-- An e-signature service account (Leegality, DocuSign, or an adapter).
CREATE TABLE esign_connections (
    id              uuid PRIMARY KEY,
    org_id          uuid NOT NULL UNIQUE REFERENCES orgs(id) ON DELETE CASCADE,
    provider        text NOT NULL CHECK (provider IN ('leegality', 'docusign', 'webhook')),
    endpoint        text NOT NULL,
    api_key         text,            -- encrypted
    webhook_secret  text NOT NULL,   -- encrypted; checks the service's callbacks
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE offers (
    id              uuid PRIMARY KEY,
    org_id          uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    application_id  uuid NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    template_id     uuid REFERENCES offer_templates(id) ON DELETE SET NULL,
    fields          jsonb NOT NULL DEFAULT '{}',
    letter          text NOT NULL,
    status          text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'pending_approval', 'approved', 'sent', 'accepted', 'signed', 'declined', 'withdrawn')),
    esign_ref       text,
    esign_url       text,
    view_hash       text UNIQUE,     -- the candidate's private link, as a hash
    view_expires    timestamptz,
    response_note   text,
    responded_at    timestamptz,
    created_by      uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX offers_application ON offers(org_id, application_id);

-- Referrals.
CREATE TABLE referral_codes (
    user_id  uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    org_id   uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    code     text NOT NULL UNIQUE
);
CREATE TABLE referrals (
    id             uuid PRIMARY KEY,
    org_id         uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    referrer_id    uuid REFERENCES users(id) ON DELETE SET NULL,
    candidate_id   uuid NOT NULL REFERENCES candidates(id) ON DELETE CASCADE,
    job_id         uuid REFERENCES jobs(id) ON DELETE SET NULL,
    how            text NOT NULL CHECK (how IN ('link', 'upload')),
    bonus_amount   bigint NOT NULL DEFAULT 0,
    bonus_status   text NOT NULL DEFAULT 'none' CHECK (bonus_status IN ('none', 'waiting', 'due', 'paid', 'not_due')),
    hired_at       timestamptz,
    bonus_due_on   date,
    paid_at        timestamptz,
    created_at     timestamptz NOT NULL DEFAULT now(),
    UNIQUE (candidate_id, job_id)
);

SELECT manthanhr_protect(t::regclass) FROM unnest(ARRAY['hiring_costs', 'approvals', 'approval_steps', 'offer_templates',
    'esign_connections', 'offers', 'referral_codes', 'referrals']) AS t;
