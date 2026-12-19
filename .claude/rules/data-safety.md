# Data and safety rules

- Content and facts only from public `https://www.jakartamrt.co.id` and the public business site `https://bisnis.jakartamrt.co.id`; every fact names its source and the date it was read (CMS-04, NFR-12).
- Never use the internal systems, any internal-network host or internal DB.
- No credentials in files, prompts, commits or logs; never log the DSN or the preview key. Run `bash ../platform/scripts/check-secrets.sh .` before each commit.
- The database is shared with the api: read and write only schema `cms`.
- Releases are never changed or deleted, in code or by hand; a correction is a new release.
- The Bundaran HI "Tentang Stasiun" description and its Metromini integration are Lebak Bulus content entered by mistake on the source site; never use them for Bundaran HI.
- No content text claims to be official, not even to deny it; only the disclaimer does, and it is not content (NFR-23).
- Disclaimer: the admin shows the disclaimer bar (NFR-10, text unchanged); README and other docs carry "Concept/demo — not an official MRT Jakarta product. All operational data is simulated." (decision 204).
- Public repo; no deploy, no hosting.
