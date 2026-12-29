-- Two-step sign-in with an authenticator app (TOTP, RFC 6238), with
-- one-time recovery codes.

CREATE TABLE user_totp (
    user_id      UUID PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    org_id       UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    secret_enc   TEXT NOT NULL,
    confirmed_at TIMESTAMPTZ,
    -- The last 30-second step used, so one code can't be used twice.
    last_step    BIGINT NOT NULL DEFAULT 0,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE user_recovery_codes (
    id        UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id   UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    org_id    UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    code_hash TEXT NOT NULL,
    used_at   TIMESTAMPTZ
);
CREATE INDEX user_recovery_codes_user ON user_recovery_codes(user_id);

-- After the password is right, the second step has five minutes and five tries.
CREATE TABLE login_challenges (
    token_hash TEXT PRIMARY KEY,
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    org_id     UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    tries      INT NOT NULL DEFAULT 0,
    expires_at TIMESTAMPTZ NOT NULL
);

SELECT manthanhr_protect(t::regclass) FROM unnest(ARRAY['user_totp', 'user_recovery_codes', 'login_challenges']) AS t;
