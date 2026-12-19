-- Releases that are in the `web` repo. A release without a row was not pushed, or a later one went instead.
CREATE TABLE cms.pushes (
    release_id integer PRIMARY KEY REFERENCES cms.releases,
    -- The commit in `web` that brought these bytes; null when the file had them already and nothing was committed.
    commit_sha text,
    pushed_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
