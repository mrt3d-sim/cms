-- json, not jsonb: jsonb refuses some valid JSON texts, and nothing queries inside a body.
CREATE TABLE cms.drafts (
    document text PRIMARY KEY,
    rev integer NOT NULL,
    body json NOT NULL
);

CREATE TABLE cms.revisions (
    document text NOT NULL REFERENCES cms.drafts,
    rev integer NOT NULL,
    body json NOT NULL,
    saved_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    author text NOT NULL,
    PRIMARY KEY (document, rev)
);

-- The bundle is kept as the bytes that are served, so the sha256 is always the one of the response.
CREATE TABLE cms.releases (
    id integer PRIMARY KEY CHECK (id > 0),
    bundle bytea NOT NULL,
    sha256 text NOT NULL GENERATED ALWAYS AS (encode(sha256(bundle), 'hex')) STORED,
    published_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    author text NOT NULL
);

CREATE FUNCTION cms.reject_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'a release never changes: % on cms.% is not allowed', TG_OP, TG_TABLE_NAME;
END
$$;

CREATE TRIGGER releases_never_change
    BEFORE UPDATE OR DELETE OR TRUNCATE ON cms.releases
    FOR EACH STATEMENT EXECUTE FUNCTION cms.reject_change();
