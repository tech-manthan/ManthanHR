-- Phase 2: intake by API key (Google Forms, Microsoft Forms, Typeform,
-- Jotform, n8n, anything that can send JSON), message templates,
-- interviews with consent, scorecards, AI model providers and agents.

CREATE TABLE intake_keys (
    id            uuid PRIMARY KEY,
    org_id        uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    name          text NOT NULL,
    key_hash      text NOT NULL UNIQUE,
    key_prefix    text NOT NULL,
    job_id        uuid REFERENCES jobs(id) ON DELETE SET NULL,
    source_label  text NOT NULL DEFAULT 'form',
    created_by    uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    last_used_at  timestamptz,
    revoked_at    timestamptz
);
CREATE INDEX intake_keys_org ON intake_keys(org_id);

CREATE TABLE message_templates (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    name        text NOT NULL,
    channel     text NOT NULL DEFAULT 'email' CHECK (channel IN ('email','whatsapp','sms')),
    subject     text NOT NULL DEFAULT '',
    body        text NOT NULL,
    created_by  uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX message_templates_org ON message_templates(org_id);

CREATE TABLE scorecard_templates (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    name        text NOT NULL,
    criteria    jsonb NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE model_providers (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    name        text NOT NULL,
    kind        text NOT NULL CHECK (kind IN ('openai_compatible','anthropic','ollama','gemini','deepgram','elevenlabs','livekit_plugin')),
    purpose     text NOT NULL DEFAULT 'llm' CHECK (purpose IN ('llm','stt','tts')),
    base_url    text NOT NULL DEFAULT '',
    api_key     text,
    models      text[] NOT NULL DEFAULT '{}',
    enabled     boolean NOT NULL DEFAULT true,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX model_providers_org ON model_providers(org_id);

CREATE TABLE agent_profiles (
    id             uuid PRIMARY KEY,
    org_id         uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    name           text NOT NULL,
    role           text NOT NULL DEFAULT 'note_taker' CHECK (role IN ('note_taker','screener','coach')),
    instructions   text NOT NULL DEFAULT '',
    announce_text  text NOT NULL,
    llm_provider   uuid REFERENCES model_providers(id) ON DELETE SET NULL,
    llm_model      text NOT NULL DEFAULT '',
    stt_provider   uuid REFERENCES model_providers(id) ON DELETE SET NULL,
    stt_model      text NOT NULL DEFAULT '',
    tts_provider   uuid REFERENCES model_providers(id) ON DELETE SET NULL,
    tts_voice      text NOT NULL DEFAULT '',
    speaks         boolean NOT NULL DEFAULT false,
    enabled        boolean NOT NULL DEFAULT true,
    created_by     uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE interviews (
    id                 uuid PRIMARY KEY,
    org_id             uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    application_id     uuid NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    title              text NOT NULL,
    starts_at          timestamptz NOT NULL,
    duration_min       int NOT NULL DEFAULT 45 CHECK (duration_min BETWEEN 5 AND 480),
    mode               text NOT NULL DEFAULT 'video' CHECK (mode IN ('video','phone','in_person')),
    location           text NOT NULL DEFAULT '',
    room_name          text NOT NULL UNIQUE,
    record             boolean NOT NULL DEFAULT false,
    transcribe         boolean NOT NULL DEFAULT false,
    agent_profile_id   uuid REFERENCES agent_profiles(id) ON DELETE SET NULL,
    scorecard_template uuid REFERENCES scorecard_templates(id) ON DELETE SET NULL,
    status             text NOT NULL DEFAULT 'scheduled' CHECK (status IN ('scheduled','cancelled','done')),
    created_by         uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX interviews_org_time ON interviews(org_id, starts_at);

CREATE TABLE interview_participants (
    id             uuid PRIMARY KEY,
    org_id         uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    interview_id   uuid NOT NULL REFERENCES interviews(id) ON DELETE CASCADE,
    role           text NOT NULL CHECK (role IN ('host','interviewer','candidate','observer')),
    user_id        uuid REFERENCES users(id) ON DELETE SET NULL,
    name           text NOT NULL,
    email          text,
    invite_hash    text NOT NULL UNIQUE,
    consent        boolean,
    consent_at     timestamptz,
    consent_text   text,
    joined_at      timestamptz
);
CREATE INDEX interview_participants_interview ON interview_participants(interview_id);

CREATE TABLE scorecards (
    id              uuid PRIMARY KEY,
    org_id          uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    interview_id    uuid NOT NULL REFERENCES interviews(id) ON DELETE CASCADE,
    user_id         uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    ratings         jsonb NOT NULL DEFAULT '{}',
    overall         numeric,
    recommendation  text CHECK (recommendation IN ('strong_yes','yes','no','strong_no')),
    notes           text NOT NULL DEFAULT '',
    submitted_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (interview_id, user_id)
);

ALTER TABLE intake_log ADD COLUMN IF NOT EXISTS intake_key_id uuid;
