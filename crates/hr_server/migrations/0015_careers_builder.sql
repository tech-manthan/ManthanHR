-- The careers page built from blocks, and extra questions on the apply form.
ALTER TABLE orgs ADD COLUMN careers_page JSONB NOT NULL DEFAULT '{"blocks": [], "questions": []}';
ALTER TABLE jobs ADD COLUMN apply_questions JSONB;          -- NULL: use the company's questions
ALTER TABLE applications ADD COLUMN answers JSONB NOT NULL DEFAULT '[]';
