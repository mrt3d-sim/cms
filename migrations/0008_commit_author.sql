-- Whom the commit of a release in `web` names as its author: the person who published it, with a GitHub noreply address,
-- so that GitHub shows their picture. Null: the cms itself, as before.
ALTER TABLE cms.releases
    ADD COLUMN author_name text CHECK (length(author_name) BETWEEN 1 AND 80),
    ADD COLUMN author_email text CHECK (author_email ~ '^([0-9]{1,20}\+)?[a-z0-9-]{1,39}@users\.noreply\.github\.com$'),
    ADD CONSTRAINT releases_author_whole CHECK ((author_name IS NULL) = (author_email IS NULL));
