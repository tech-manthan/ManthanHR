-- Row-level security: the database itself keeps each company's rows apart,
-- as a second lock behind the `WHERE org_id = ...` in every query.
--
-- The server connects with its own login and then works as the role
-- manthanhr_app, which has no special rights. For every signed-in request it
-- sets app.org_id to the company, and Postgres hides every other company's
-- rows from that request, even if a query forgot its filter. Background jobs
-- and public pages (careers, invite links) run with app.org_id empty, which
-- lets them through: they look rows up by their own keys.

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'manthanhr_app') THEN
        CREATE ROLE manthanhr_app NOLOGIN;
    END IF;
EXCEPTION WHEN insufficient_privilege THEN
    RAISE NOTICE 'could not make the manthanhr_app role; row security still applies to a login that is not a superuser';
END $$;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'manthanhr_app') THEN
        BEGIN
            EXECUTE format('GRANT manthanhr_app TO %I', current_user);
        EXCEPTION WHEN OTHERS THEN
            RAISE NOTICE 'could not join manthanhr_app: %', SQLERRM;
        END;
        EXECUTE 'GRANT USAGE ON SCHEMA public TO manthanhr_app';
        EXECUTE 'GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO manthanhr_app';
        EXECUTE 'GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO manthanhr_app';
        EXECUTE 'REVOKE INSERT, UPDATE, DELETE ON _sqlx_migrations FROM manthanhr_app';
        EXECUTE 'ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO manthanhr_app';
        EXECUTE 'ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT USAGE, SELECT ON SEQUENCES TO manthanhr_app';
    END IF;
END $$;

-- The company of the current request, or NULL for background work.
CREATE OR REPLACE FUNCTION manthanhr_org() RETURNS uuid
LANGUAGE sql STABLE AS $$ SELECT nullif(current_setting('app.org_id', true), '')::uuid $$;

-- Turn on the company rule for one table. `col` is the column holding the
-- company's id. A NULL there (a platform-wide row) is visible to everyone.
CREATE OR REPLACE FUNCTION manthanhr_protect(tbl regclass, col text DEFAULT 'org_id') RETURNS void
LANGUAGE plpgsql AS $$
BEGIN
    EXECUTE format('ALTER TABLE %s ENABLE ROW LEVEL SECURITY', tbl);
    EXECUTE format('ALTER TABLE %s FORCE ROW LEVEL SECURITY', tbl);
    EXECUTE format('DROP POLICY IF EXISTS company_only ON %s', tbl);
    EXECUTE format(
        'CREATE POLICY company_only ON %s USING (manthanhr_org() IS NULL OR %I IS NULL OR %I = manthanhr_org())
         WITH CHECK (manthanhr_org() IS NULL OR %I IS NULL OR %I = manthanhr_org())', tbl, col, col, col, col);
END $$;

-- Every table with an org_id column, and the companies table itself.
DO $$
DECLARE t record;
BEGIN
    FOR t IN SELECT c.table_name FROM information_schema.columns c
             JOIN information_schema.tables x ON x.table_name = c.table_name AND x.table_schema = c.table_schema
             WHERE c.table_schema = 'public' AND c.column_name = 'org_id' AND x.table_type = 'BASE TABLE'
    LOOP
        PERFORM manthanhr_protect(format('public.%I', t.table_name)::regclass);
    END LOOP;
    PERFORM manthanhr_protect('public.orgs'::regclass, 'id');
END $$;
