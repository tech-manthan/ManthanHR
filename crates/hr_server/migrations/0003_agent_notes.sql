-- What an AI agent hands back after an interview. A transcript is kept only
-- when every participant agreed to recording or transcription.
CREATE TABLE interview_notes (
    id             uuid PRIMARY KEY,
    org_id         uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    interview_id   uuid NOT NULL REFERENCES interviews(id) ON DELETE CASCADE,
    agent_profile  uuid REFERENCES agent_profiles(id) ON DELETE SET NULL,
    kind           text NOT NULL CHECK (kind IN ('summary','transcript')),
    body           text NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX interview_notes_interview ON interview_notes(interview_id);
