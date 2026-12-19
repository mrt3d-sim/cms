-- People sign in at `auth` now (ADR 0014), so the sessions here have ended.
DROP TABLE cms.sessions;

-- `cms.users` stays on purpose: `auth user import-cms` copies these accounts, and a dropped table cannot come back.
-- Nothing here reads it. Drop it in a later migration, when the owner has signed in through `auth` (decision 231).
