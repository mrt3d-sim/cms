-- The version of the bundle that a body is a part of: what is here now has version 1. Every later write names its own.
-- `store::upgrade_drafts` rewrites the drafts after this, in Rust: they are json that PostgreSQL itself cannot always
-- read, and the new parts come from the seed. Revisions stay as they are.
ALTER TABLE cms.drafts ADD schema_version integer NOT NULL DEFAULT 1;
ALTER TABLE cms.revisions ADD schema_version integer NOT NULL DEFAULT 1;
ALTER TABLE cms.drafts ALTER schema_version DROP DEFAULT;
ALTER TABLE cms.revisions ALTER schema_version DROP DEFAULT;
