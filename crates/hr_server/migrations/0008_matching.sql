-- Smarter matching: embeddings (meaning vectors) for jobs and candidates,
-- from a model the company picks (local Ollama or a paid service). Kept as
-- plain arrays so no Postgres extension is needed.
ALTER TABLE model_providers DROP CONSTRAINT IF EXISTS model_providers_purpose_check;
ALTER TABLE model_providers ADD CONSTRAINT model_providers_purpose_check CHECK (purpose IN ('llm', 'stt', 'tts', 'embed'));

CREATE TABLE embeddings (
    org_id      uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    owner_kind  text NOT NULL CHECK (owner_kind IN ('job', 'candidate')),
    owner_id    uuid NOT NULL,
    model       text NOT NULL,
    text_hash   text NOT NULL,
    vec         real[] NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (owner_kind, owner_id, model)
);
CREATE INDEX embeddings_org ON embeddings(org_id, owner_kind, model);

-- A candidate's embedding goes with them when they are erased.
CREATE OR REPLACE FUNCTION manthanhr_drop_embedding() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM embeddings WHERE owner_id = OLD.id AND owner_kind = TG_ARGV[0];
    RETURN OLD;
END $$;
CREATE TRIGGER candidates_drop_embedding AFTER DELETE ON candidates FOR EACH ROW EXECUTE FUNCTION manthanhr_drop_embedding('candidate');
CREATE TRIGGER jobs_drop_embedding AFTER DELETE ON jobs FOR EACH ROW EXECUTE FUNCTION manthanhr_drop_embedding('job');

SELECT manthanhr_protect('embeddings');
