CREATE TABLE cms.users (
    id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    -- Lower case only, so two logins never differ by case alone.
    login text NOT NULL UNIQUE CHECK (login ~ '^[a-z0-9._-]{1,64}$'),
    role text NOT NULL CHECK (role IN ('owner', 'editor')),
    -- PHC string (argon2id).
    hash text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- The token itself is only in the cookie; a copy of this table signs nobody in.
CREATE TABLE cms.sessions (
    token_hash bytea PRIMARY KEY,
    user_id integer NOT NULL REFERENCES cms.users ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz NOT NULL DEFAULT now()
);
