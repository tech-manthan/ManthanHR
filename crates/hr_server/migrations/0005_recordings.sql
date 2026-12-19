-- Interview recordings. The source file (from LiveKit Egress or uploaded by
-- HR) is turned into adaptive HLS streams: 360p, 720p and 1080p video where
-- the source allows, plus audio only.
CREATE TABLE recordings (
    id            uuid PRIMARY KEY,
    org_id        uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    interview_id  uuid NOT NULL REFERENCES interviews(id) ON DELETE CASCADE,
    source        text NOT NULL CHECK (source IN ('livekit','upload')),
    egress_id     text UNIQUE,
    source_key    text NOT NULL,
    status        text NOT NULL CHECK (status IN ('recording','waiting','processing','ready','failed')),
    duration_s    double precision,
    renditions    jsonb NOT NULL DEFAULT '[]',
    error         text,
    created_by    uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX recordings_interview ON recordings(interview_id);

-- An upload can be a recording for an interview instead of resumes for a job.
ALTER TABLE uploads ADD COLUMN interview_id uuid REFERENCES interviews(id) ON DELETE CASCADE;
ALTER TABLE uploads ALTER COLUMN job_id DROP NOT NULL;
ALTER TABLE uploads ADD CONSTRAINT uploads_for_something CHECK ((job_id IS NULL) <> (interview_id IS NULL));
