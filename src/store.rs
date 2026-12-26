//! Drafts, revisions and releases. Every write asks for a value that only a person with the right can have.

use std::{collections::HashMap, fmt};

use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, PgConnection, PgExecutor, PgPool, Postgres, Transaction};
use time::OffsetDateTime;

use crate::{
    auth::{Author, COMMAND_LINE, Editor, Publisher, Restorer},
    content::{Body, DOCUMENTS, SCHEMA_VERSION, from_bundle, to_bundle},
    upgrade,
    validate::{Problem, today},
};

pub struct Draft {
    pub document: &'static str,
    /// Grows by one with every save; 0 before the first one.
    pub rev: i32,
    pub body: Body,
}

#[derive(Debug, sqlx::FromRow)]
pub struct Revision {
    pub document: String,
    pub rev: i32,
    pub saved_at: OffsetDateTime,
    pub author: String,
}

#[derive(Debug, sqlx::FromRow)]
pub struct Release {
    pub id: i32,
    pub sha256: String,
    pub published_at: OffsetDateTime,
    pub author: String,
    /// Of the bundle, in bytes.
    pub size: i32,
    /// When it reached `web`; nothing when it did not.
    pub pushed_at: Option<OffsetDateTime>,
    /// Nothing also when `web` had the same bytes already.
    pub commit_sha: Option<String>,
}

/// One page of a list, in an order. Only fixed names of columns reach an `ORDER BY`.
#[derive(Clone, Copy, Debug)]
pub struct Slice<S> {
    pub sort: S,
    pub descending: bool,
    pub limit: i32,
    pub offset: i64,
}

impl<S> Slice<S> {
    pub(crate) fn direction(&self) -> &'static str {
        if self.descending { "DESC" } else { "ASC" }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReleaseSort {
    Number,
    Published,
    Author,
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RevisionSort {
    Document,
    Saved,
    Author,
}

pub struct RevisionFilter {
    /// Only these, in the order they sort by.
    pub documents: Vec<&'static str>,
    /// A part of the name; empty for everybody.
    pub author: String,
    pub from: Option<OffsetDateTime>,
    pub before: Option<OffsetDateTime>,
}

/// A save with its text, and the text it replaced. The bodies are as they were stored then, in the shape of their
/// version; `upgrade::revision` reads both.
#[derive(sqlx::FromRow)]
pub struct StoredRevision {
    #[sqlx(flatten)]
    pub revision: Revision,
    pub schema_version: i32,
    pub body: String,
    pub previous_version: Option<i32>,
    pub previous: Option<String>,
}

/// The exact bytes of a release, with their sha256.
#[derive(PartialEq, sqlx::FromRow)]
pub struct Bundle {
    pub id: i32,
    pub sha256: String,
    pub bundle: Vec<u8>,
}

/// What `start_again` keeps, and how much it empties.
#[derive(PartialEq, sqlx::FromRow)]
pub struct History {
    #[sqlx(flatten)]
    pub latest: Bundle,
    pub releases: i64,
    pub pushes: i64,
    pub drafts: i64,
    pub revisions: i64,
    /// Only a first release and first saves, all by the command line.
    pub is_new: bool,
}

#[derive(Debug)]
pub enum Error {
    /// The draft has another revision by now.
    Conflict {
        current: i32,
    },
    /// Something was saved or published since the person looked.
    Moved,
    Invalid(Vec<Problem>),
    /// Not a bundle of a known version of the contract.
    Bundle(String),
    NoRelease(i32),
    /// An import only fills an empty cms.
    NotEmpty,
    /// Drafts that are not the same as the latest release.
    Unpublished {
        release: i32,
        documents: Vec<String>,
    },
    Database(sqlx::Error),
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl std::error::Error for Error {}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Conflict { current } => write!(f, "the draft is at revision {current}"),
            Self::Moved => f.write_str("the drafts or the releases changed meanwhile"),
            Self::Invalid(problems) => {
                let problems: Vec<_> = problems.iter().map(Problem::to_string).collect();
                f.write_str(&problems.join("; "))
            }
            Self::Bundle(message) => f.write_str(message),
            Self::NoRelease(id) => write!(f, "release {id} does not exist"),
            Self::NotEmpty => f.write_str("there is a release or a draft already"),
            Self::Unpublished { release, documents } => write!(
                f,
                "not the same in the drafts as in release {release}: {}; publish the drafts or restore release {release} first",
                documents.join(", ")
            ),
            Self::Database(error) => error.fmt(f),
        }
    }
}

/// All documents in the order of `DOCUMENTS`, also those without a save.
pub async fn load_drafts(db: impl PgExecutor<'_>) -> Result<Vec<Draft>, sqlx::Error> {
    let rows: Vec<(String, i32, String)> =
        sqlx::query_as("SELECT document, rev, body::text FROM cms.drafts")
            .fetch_all(db)
            .await?;
    let mut saved: HashMap<_, _> = rows
        .into_iter()
        .map(|(document, rev, body)| (document, (rev, body)))
        .collect();
    DOCUMENTS
        .into_iter()
        .map(|document| {
            let (rev, body) = match saved.remove(document) {
                Some((rev, body)) => (
                    rev,
                    Body::parse(document, &body)
                        .map_err(|e| sqlx::Error::Decode(e.to_string().into()))?,
                ),
                None => (0, Body::empty(document)),
            };
            Ok(Draft {
                document,
                rev,
                body,
            })
        })
        .collect()
}

/// Saves a draft, which may be incomplete, and returns its new revision.
pub async fn save_draft(
    pool: &PgPool,
    expected_rev: i32,
    json: &str,
    editor: &Editor,
) -> Result<i32, Error> {
    let document = editor.document();
    let body = Body::parse(document, json).map_err(|problem| Error::Invalid(vec![problem]))?;
    let mut tx = begin_write(pool).await?;
    let current: Option<i32> = sqlx::query_scalar("SELECT rev FROM cms.drafts WHERE document = $1")
        .bind(document)
        .fetch_optional(&mut *tx)
        .await?;
    let current = current.unwrap_or(0);
    if current != expected_rev {
        return Err(Error::Conflict { current });
    }
    let rev = write_draft(&mut tx, document, &body, editor.login()).await?;
    tx.commit().await?;
    Ok(rev)
}

const REVISIONS: &str = " FROM cms.revisions
     WHERE document = ANY($1) AND strpos(lower(author), lower($2)) > 0
       AND ($3::timestamptz IS NULL OR saved_at >= $3) AND ($4::timestamptz IS NULL OR saved_at < $4)";

pub async fn count_revisions(pool: &PgPool, filter: &RevisionFilter) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(AssertSqlSafe(format!("SELECT count(*){REVISIONS}")))
        .bind(&filter.documents)
        .bind(&filter.author)
        .bind(filter.from)
        .bind(filter.before)
        .fetch_one(pool)
        .await
}

pub async fn list_revisions(
    pool: &PgPool,
    filter: &RevisionFilter,
    slice: Slice<RevisionSort>,
) -> Result<Vec<Revision>, sqlx::Error> {
    let column = match slice.sort {
        RevisionSort::Document => "array_position($1, document)",
        RevisionSort::Saved => "saved_at",
        RevisionSort::Author => "author",
    };
    let direction = slice.direction();
    sqlx::query_as(AssertSqlSafe(format!(
        "SELECT document, rev, saved_at, author{REVISIONS}
         ORDER BY {column} {direction}, saved_at DESC, document, rev DESC LIMIT $5 OFFSET $6"
    )))
    .bind(&filter.documents)
    .bind(&filter.author)
    .bind(filter.from)
    .bind(filter.before)
    .bind(slice.limit)
    .bind(slice.offset)
    .fetch_all(pool)
    .await
}

pub async fn revision(
    pool: &PgPool,
    document: &str,
    rev: i32,
) -> Result<Option<StoredRevision>, sqlx::Error> {
    sqlx::query_as(
        "SELECT r.document, r.rev, r.saved_at, r.author, r.schema_version, r.body::text AS body,
                p.schema_version AS previous_version, p.body::text AS previous
         FROM cms.revisions r LEFT JOIN cms.revisions p ON p.document = r.document AND p.rev = r.rev - 1
         WHERE r.document = $1 AND r.rev = $2",
    )
    .bind(document)
    .bind(rev)
    .fetch_optional(pool)
    .await
}

/// The newest save of every document that has one.
pub async fn last_saves(pool: &PgPool) -> Result<HashMap<String, Revision>, sqlx::Error> {
    let rows: Vec<Revision> = sqlx::query_as(
        "SELECT DISTINCT ON (document) document, rev, saved_at, author FROM cms.revisions
         ORDER BY document, rev DESC",
    )
    .fetch_all(pool)
    .await?;
    let named = |save: Revision| (save.document.clone(), save);
    Ok(rows.into_iter().map(named).collect())
}

/// What a person had on the screen when deciding to publish.
#[derive(Debug)]
pub struct Seen {
    /// The latest release, or 0.
    pub latest: i32,
    /// Of the bundle that the drafts gave.
    pub sha256: String,
}

impl Seen {
    pub fn new(latest: i32, bundle: &[u8]) -> Self {
        Self {
            latest,
            sha256: Sha256::digest(bundle)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        }
    }
}

/// Validates all drafts and makes them the next release. With `seen`, only if nothing changed since.
pub async fn publish(
    pool: &PgPool,
    seen: Option<&Seen>,
    publisher: &Publisher,
) -> Result<i32, Error> {
    let mut tx = begin_write(pool).await?;
    let bundle = draft_bundle(&mut *tx).await?;
    if let Some(seen) = seen {
        check_latest(&mut tx, seen.latest).await?;
        if Seen::new(seen.latest, &bundle).sha256 != seen.sha256 {
            return Err(Error::Moved);
        }
    }
    let id = insert_release(&mut tx, &bundle, publisher.login(), publisher.author()).await?;
    tx.commit().await?;
    Ok(id)
}

/// The bodies alone, in the order of `DOCUMENTS`.
pub async fn draft_documents(
    db: impl PgExecutor<'_>,
) -> Result<Vec<(&'static str, Body)>, sqlx::Error> {
    let drafts = load_drafts(db).await?;
    Ok(drafts.into_iter().map(|d| (d.document, d.body)).collect())
}

/// The drafts as the bundle that publishing them now would give.
pub async fn draft_bundle(db: impl PgExecutor<'_>) -> Result<Vec<u8>, Error> {
    to_bundle(&draft_documents(db).await?, today()).map_err(Error::Invalid)
}

/// Publishes the bytes of an old release again and resets every draft to them. A release of an earlier version of the
/// contract is published in the version of today. With `latest`, only while that is the
/// latest release, so that sending the form twice does not restore twice.
pub async fn restore(
    pool: &PgPool,
    id: i32,
    latest: Option<i32>,
    restorer: &Restorer,
) -> Result<i32, Error> {
    let mut tx = begin_write(pool).await?;
    if let Some(latest) = latest {
        check_latest(&mut tx, latest).await?;
    }
    let old = release(&mut *tx, id).await?.ok_or(Error::NoRelease(id))?;
    let drafts = draft_documents(&mut *tx).await?;
    let documents = upgrade::read_bundle(&old.bundle, &drafts).map_err(Error::Bundle)?;
    // The rules can be stricter today than they were then.
    let today = to_bundle(&documents, today()).map_err(Error::Invalid)?;
    let bundle = match upgrade::is_earlier(&old.bundle) {
        true => today,
        false => old.bundle,
    };
    for ((document, body), (_, now)) in documents.iter().zip(&drafts) {
        if !is_page_of_today(body, now) {
            write_draft(&mut tx, document, body, restorer.login()).await?;
        }
    }
    let id = insert_release(&mut tx, &bundle, restorer.login(), restorer.author()).await?;
    tx.commit().await?;
    Ok(id)
}

/// Fills an empty cms with a bundle and publishes it as release 1. `NotEmpty` comes before any look at the bundle.
pub async fn import(pool: &PgPool, json: &[u8], publisher: &Publisher) -> Result<i32, Error> {
    let mut tx = begin_write(pool).await?;
    let used: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM cms.drafts) OR EXISTS (SELECT FROM cms.releases)",
    )
    .fetch_one(&mut *tx)
    .await?;
    if used {
        return Err(Error::NotEmpty);
    }
    let documents = upgrade::read_bundle(json, &[]).map_err(Error::Bundle)?;
    let bundle = to_bundle(&documents, today()).map_err(Error::Invalid)?;
    for (document, body) in &documents {
        if !is_page_of_today(body, &Body::empty(document)) {
            write_draft(&mut tx, document, body, publisher.login()).await?;
        }
    }
    let id = insert_release(&mut tx, &bundle, publisher.login(), publisher.author()).await?;
    tx.commit().await?;
    Ok(id)
}

/// What `start_again` would do now. `Unpublished` when a draft would be lost.
pub async fn history(pool: &PgPool) -> Result<History, Error> {
    let mut tx = begin_write(pool).await?;
    let (history, _) = look(&mut tx).await?;
    // A person reads this now, and an editor does not wait for that.
    tx.rollback().await?;
    Ok(history)
}

/// Makes the latest release number 1, with the same bytes, and every draft revision 1. The releases, revisions and pushes
/// before are gone. Only if nothing changed since `seen`.
pub async fn start_again(
    pool: &PgPool,
    seen: &History,
    publisher: &Publisher,
) -> Result<(), Error> {
    let mut tx = begin_write(pool).await?;
    // `record_push` does not take the lock of the drafts.
    let pushes = sqlx::query("LOCK TABLE cms.pushes IN EXCLUSIVE MODE");
    pushes.execute(&mut *tx).await?;
    let (now, documents) = look(&mut tx).await?;
    if now != *seen {
        return Err(Error::Moved);
    }
    // Not `TRUNCATE`: readers would wait for it, and a backup of this moment would have empty tables.
    for sql in [
        "ALTER TABLE cms.releases DISABLE TRIGGER releases_never_change",
        "DELETE FROM cms.pushes",
        "DELETE FROM cms.releases",
        "DELETE FROM cms.revisions",
        "DELETE FROM cms.drafts",
        "ALTER TABLE cms.releases ENABLE TRIGGER releases_never_change",
    ] {
        sqlx::query(sql).execute(&mut *tx).await?;
    }
    for (document, body) in &documents {
        write_draft(&mut tx, document, body, publisher.login()).await?;
    }
    let bundle = &now.latest.bundle;
    insert_release(&mut tx, bundle, publisher.login(), publisher.author()).await?;
    tx.commit().await?;
    Ok(())
}

/// The history, and the documents of its latest release. Needs the lock of `begin_write`.
async fn look(db: &mut PgConnection) -> Result<(History, upgrade::Documents), Error> {
    let history: Option<History> = sqlx::query_as(
        "SELECT id, sha256, bundle, (SELECT count(*) FROM cms.releases) AS releases,
                (SELECT count(*) FROM cms.pushes) AS pushes, (SELECT count(*) FROM cms.drafts) AS drafts,
                (SELECT count(*) FROM cms.revisions) AS revisions,
                NOT EXISTS (SELECT FROM cms.releases WHERE id > 1 OR author <> $1)
                    AND NOT EXISTS (SELECT FROM cms.revisions WHERE rev > 1 OR author <> $1) AS is_new
         FROM cms.releases ORDER BY id DESC LIMIT 1",
    )
    .bind(COMMAND_LINE)
    .fetch_optional(&mut *db)
    .await?;
    let history = history.ok_or(Error::NoRelease(1))?;
    let documents = from_bundle(&history.latest.bundle).map_err(Error::Bundle)?;
    let drafts = draft_documents(&mut *db).await?;
    let both = documents.iter().zip(&drafts);
    let differ = both.filter(|((_, released), (_, draft))| released != draft);
    let mut differ: Vec<String> = differ.map(|((name, _), _)| name.to_string()).collect();
    // A document that this version does not know is in no bundle.
    let unknown = sqlx::query_scalar("SELECT document FROM cms.drafts WHERE document <> ALL($1)");
    differ.extend(unknown.bind(&DOCUMENTS[..]).fetch_all(db).await?);
    if !differ.is_empty() {
        return Err(Error::Unpublished {
            release: history.latest.id,
            documents: differ,
        });
    }
    Ok((history, documents))
}

/// Brings drafts of an earlier version of the contract to this one, at every start. Two processes can do it at once.
pub async fn upgrade_drafts(pool: &PgPool) -> Result<(), sqlx::Error> {
    let mut tx = begin_write(pool).await?;
    let old: Vec<(String, String)> =
        sqlx::query_as("SELECT document, body::text FROM cms.drafts WHERE schema_version < $1")
            .bind(version())
            .fetch_all(&mut *tx)
            .await?;
    if old.is_empty() {
        return Ok(());
    }
    let drafts = upgrade::drafts(&old).map_err(|e| sqlx::Error::Decode(e.into()))?;
    for (document, changed) in &drafts {
        if let Some(body) = changed {
            write_draft(&mut tx, document, body, COMMAND_LINE).await?;
        }
    }
    sqlx::query("UPDATE cms.drafts SET schema_version = $1")
        .bind(version())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let changed = drafts
        .iter()
        .filter(|(_, changed)| changed.is_some())
        .count();
    tracing::info!(drafts = changed, version = SCHEMA_VERSION, "upgraded");
    Ok(())
}

/// Of what is written now.
fn version() -> i32 {
    SCHEMA_VERSION as i32
}

const RELEASES: &str =
    "SELECT id, sha256, published_at, author, octet_length(bundle) AS size, pushed_at, commit_sha
     FROM cms.releases LEFT JOIN cms.pushes ON release_id = id";

pub async fn list_releases(
    pool: &PgPool,
    slice: Slice<ReleaseSort>,
) -> Result<Vec<Release>, sqlx::Error> {
    let column = match slice.sort {
        ReleaseSort::Number => "id",
        ReleaseSort::Published => "published_at",
        ReleaseSort::Author => "author",
        ReleaseSort::Size => "size",
    };
    let direction = slice.direction();
    sqlx::query_as(AssertSqlSafe(format!(
        "{RELEASES} ORDER BY {column} {direction}, id DESC LIMIT $1 OFFSET $2"
    )))
    .bind(slice.limit)
    .bind(slice.offset)
    .fetch_all(pool)
    .await
}

/// A release without its bundle.
pub async fn release_info(pool: &PgPool, id: i32) -> Result<Option<Release>, sqlx::Error> {
    sqlx::query_as(AssertSqlSafe(format!("{RELEASES} WHERE id = $1")))
        .bind(id)
        .fetch_optional(pool)
        .await
}

/// The number of the latest release, or 0. Numbers have no gaps, so it is also how many there are.
pub async fn latest_id(db: impl PgExecutor<'_>) -> Result<i32, sqlx::Error> {
    sqlx::query_scalar("SELECT coalesce(max(id), 0) FROM cms.releases")
        .fetch_one(db)
        .await
}

pub async fn latest_release(db: impl PgExecutor<'_>) -> Result<Option<Bundle>, sqlx::Error> {
    sqlx::query_as("SELECT id, sha256, bundle FROM cms.releases ORDER BY id DESC LIMIT 1")
        .fetch_optional(db)
        .await
}

pub async fn release(db: impl PgExecutor<'_>, id: i32) -> Result<Option<Bundle>, sqlx::Error> {
    sqlx::query_as("SELECT id, sha256, bundle FROM cms.releases WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// Whom the commit of a release names as its author; `None`: the cms itself.
pub async fn commit_author(pool: &PgPool, release: i32) -> Result<Option<Author>, sqlx::Error> {
    let found: Option<(String, String)> = sqlx::query_as(
        "SELECT author_name, author_email FROM cms.releases WHERE id = $1 AND author_name IS NOT NULL",
    )
    .bind(release)
    .fetch_optional(pool)
    .await?;
    Ok(found.map(|(name, email)| Author { name, email }))
}

/// The latest release and whether `record_push` was called for it.
pub async fn latest_push(pool: &PgPool) -> Result<Option<(i32, bool)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, EXISTS (SELECT FROM cms.pushes WHERE release_id = id) FROM cms.releases
         ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await
}

/// The release is in `web`; without a commit when the same bytes were there already.
pub async fn record_push(
    pool: &PgPool,
    release: i32,
    commit: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO cms.pushes (release_id, commit_sha) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(release)
    .bind(commit)
    .execute(pool)
    .await?;
    Ok(())
}

/// Writers wait for each other, readers do not. So nothing changes between a check and the write that needs it,
/// and release numbers have no gaps.
async fn begin_write(pool: &PgPool) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("LOCK TABLE cms.drafts IN EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// A page of its own that would not change. It gets no draft then, so one that nobody has changed here keeps the texts
/// of `web`, also when those change.
fn is_page_of_today(body: &Body, now: &Body) -> bool {
    matches!(body, Body::Page(_)) && body == now
}

/// Needs the lock of `begin_write`.
async fn check_latest(db: &mut PgConnection, seen: i32) -> Result<(), Error> {
    if latest_id(db).await? == seen {
        Ok(())
    } else {
        Err(Error::Moved)
    }
}

/// Needs the lock of `begin_write`. One statement, so there is no save without its revision.
async fn write_draft(
    db: &mut PgConnection,
    document: &str,
    body: &Body,
    author: &str,
) -> Result<i32, sqlx::Error> {
    let body = match body {
        // Without its texts, it keeps following those of `web`, whoever saved it.
        Body::Page(_) if *body == Body::empty(document) => "{}".into(),
        body => serde_json::to_string(body).map_err(|e| sqlx::Error::Encode(e.into()))?,
    };
    sqlx::query_scalar(
        "WITH saved AS (
             INSERT INTO cms.drafts AS d (document, rev, body, schema_version) VALUES ($1, 1, $2::json, $4)
             ON CONFLICT (document) DO UPDATE
             SET rev = d.rev + 1, body = excluded.body, schema_version = excluded.schema_version
             RETURNING document, rev, body, schema_version
         )
         INSERT INTO cms.revisions (document, rev, body, author, schema_version)
         SELECT document, rev, body, $3, schema_version FROM saved
         RETURNING rev",
    )
    .bind(document)
    .bind(body)
    .bind(author)
    .bind(version())
    .fetch_one(db)
    .await
}

/// Needs the lock of `begin_write`.
async fn insert_release(
    db: &mut PgConnection,
    bundle: &[u8],
    author: &str,
    commit_author: Option<&Author>,
) -> Result<i32, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO cms.releases (id, bundle, author, author_name, author_email)
         SELECT coalesce(max(id), 0) + 1, $1, $2, $3, $4 FROM cms.releases
         RETURNING id",
    )
    .bind(bundle)
    .bind(author)
    .bind(commit_author.map(|a| &a.name))
    .bind(commit_author.map(|a| &a.email))
    .fetch_one(db)
    .await
}
