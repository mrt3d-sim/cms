-- What visitors send from the form of the landing page (CMS-16). `feedback::clean_up` deletes an entry after twelve months.
-- No index besides those of the two keys: the lists read a table that stays small.
CREATE TABLE cms.feedback (
    id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    -- Random: whoever has it can read the state of the entry.
    reference text NOT NULL UNIQUE CHECK (reference ~ '^[2-9A-HJKMNP-Z]{4}(-[2-9A-HJKMNP-Z]{4}){2}$'),
    kind text NOT NULL CHECK (kind IN ('looks_wrong', 'bug', 'idea', 'criticism', 'praise', 'other')),
    app text NOT NULL CHECK (app IN ('web', 'viewer', 'dashboard', 'api-docs', 'other')),
    message text NOT NULL CHECK (length(message) BETWEEN 1 AND 2000),
    rating smallint CHECK (rating BETWEEN 1 AND 5),
    name text CHECK (length(name) BETWEEN 1 AND 80),
    email text CHECK (length(email) BETWEEN 3 AND 254),
    -- The sender agrees that the owner may publish the message, the rating and the name.
    public_ok boolean NOT NULL,
    lang text NOT NULL CHECK (lang IN ('id', 'en')),
    -- What the 3D view showed; all null for an entry that was not sent from there.
    floor text CHECK (length(floor) BETWEEN 1 AND 20),
    camera text CHECK (length(camera) BETWEEN 1 AND 60),
    sim_time bigint CHECK (sim_time BETWEEN 0 AND 4102444800),
    version text CHECK (length(version) BETWEEN 1 AND 40),
    status text NOT NULL DEFAULT 'new' CHECK (status IN ('new', 'read', 'planned', 'done', 'declined')),
    -- Of the people who read the entry, never public.
    note text NOT NULL DEFAULT '' CHECK (length(note) <= 2000),
    sent_at timestamptz NOT NULL DEFAULT now(),
    published_at timestamptz,
    CONSTRAINT feedback_published_with_consent CHECK (published_at IS NULL OR public_ok)
);
