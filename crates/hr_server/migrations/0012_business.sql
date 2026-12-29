-- Subscription billing, white-label and links to HR systems.

CREATE TABLE subscriptions (
    org_id                    uuid PRIMARY KEY REFERENCES orgs(id) ON DELETE CASCADE,
    provider                  text NOT NULL CHECK (provider IN ('razorpay', 'stripe')),
    plan                      text NOT NULL,
    status                    text NOT NULL DEFAULT 'created' CHECK (status IN ('created', 'active', 'past_due', 'cancelled', 'halted')),
    provider_subscription_id  text UNIQUE,
    provider_customer_id      text,
    current_period_end        timestamptz,
    updated_at                timestamptz NOT NULL DEFAULT now()
);
-- Each provider event once, so a resent webhook changes nothing.
CREATE TABLE billing_events (
    provider     text NOT NULL,
    event_id     text NOT NULL,
    org_id       uuid REFERENCES orgs(id) ON DELETE SET NULL,
    kind         text NOT NULL,
    received_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (provider, event_id)
);

ALTER TABLE orgs ADD COLUMN logo_key text;
ALTER TABLE orgs ADD COLUMN logo_type text;
ALTER TABLE orgs ADD COLUMN careers_domain text UNIQUE;
ALTER TABLE orgs ADD COLUMN hide_powered_by boolean NOT NULL DEFAULT false;

CREATE TABLE hris_connections (
    org_id        uuid PRIMARY KEY REFERENCES orgs(id) ON DELETE CASCADE,
    provider      text NOT NULL CHECK (provider IN ('keka', 'zoho_people', 'darwinbox', 'webhook')),
    endpoint      text NOT NULL,
    api_key       text,     -- encrypted
    last_sync_at  timestamptz,
    created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE hris_pushes (
    application_id  uuid PRIMARY KEY REFERENCES applications(id) ON DELETE CASCADE,
    org_id          uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    status          text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'sent', 'failed')),
    external_id     text,
    error           text,
    updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE org_directory (
    id        uuid PRIMARY KEY,
    org_id    uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    kind      text NOT NULL CHECK (kind IN ('department', 'manager')),
    name      text NOT NULL,
    email     text,
    UNIQUE (org_id, kind, name)
);
ALTER TABLE jobs ADD COLUMN department text;
ALTER TABLE jobs ADD COLUMN hiring_manager text;

SELECT manthanhr_protect(t::regclass) FROM unnest(ARRAY['subscriptions', 'hris_connections', 'hris_pushes', 'org_directory']) AS t;
-- billing_events has a nullable org_id and is written only by webhooks.
SELECT manthanhr_protect('billing_events');
