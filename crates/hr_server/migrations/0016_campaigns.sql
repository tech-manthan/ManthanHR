-- Talent pool emails: when a job opens, HR picks past applicants who fit,
-- the app drafts one email each, and HR sends them from their own mailbox.
ALTER TABLE candidates ADD COLUMN no_other_jobs BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE candidates ADD COLUMN no_other_jobs_at TIMESTAMPTZ;

CREATE TABLE campaigns (
    id         UUID PRIMARY KEY,
    org_id     UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    job_id     UUID NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    subject    TEXT NOT NULL,
    body       TEXT NOT NULL,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE campaign_people (
    campaign_id  UUID NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    org_id       UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    candidate_id UUID NOT NULL REFERENCES candidates(id) ON DELETE CASCADE,
    status       TEXT NOT NULL DEFAULT 'drafted' CHECK (status IN ('drafted', 'sent', 'skipped')),
    sent_at      TIMESTAMPTZ,
    sent_by      UUID REFERENCES users(id) ON DELETE SET NULL,
    PRIMARY KEY (campaign_id, candidate_id)
);
CREATE INDEX campaign_people_candidate ON campaign_people(candidate_id);

SELECT manthanhr_protect(t::regclass) FROM unnest(ARRAY['campaigns', 'campaign_people']) AS t;
