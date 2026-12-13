//! Optivon AIx slice S2: the directory of outside creators (influencers) and its importer.
//! Everyone in the workspace can look, without contact details. Adding, reviewing and contact details
//! need an owner or the creator_ops duty, and each look at contact details is written to the audit log.
//! The plan shares creators across the platform; here they belong to one workspace, because anyone can
//! sign up and own a workspace, and that must not open other people's phone numbers.

use std::collections::{HashMap, HashSet};

use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::creator_file::{self as file, Row};
use crate::error::ApiError;
use crate::team::{require_duty, CREATOR_OPS};
use crate::vault::Vault;

pub const MAX_FILE_BYTES: usize = 10 * 1024 * 1024;
/// An import holds a database connection, so two at once for the whole server.
/// shortcut: it runs inside one request and one transaction; move it to the task queue when files grow.
static IMPORTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
/// Follower counts where each tier starts (proposed values in the plan, section 8.4).
const TIER: &str = "CASE WHEN n >= 500000 THEN 'macro' WHEN n >= 100000 THEN 'mid'
                         WHEN n >= 10000 THEN 'micro' WHEN n >= 1000 THEN 'nano' END";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportFile {
    pub filename: String,
    pub text: String,
    /// Column number to field. Left out: guessed from the column names.
    #[serde(default)]
    pub mapping: Option<HashMap<usize, String>>,
    /// How these creators agreed to be contacted. None: they wait, and cannot be made active.
    #[serde(default)]
    pub consent_basis: Option<String>,
    #[serde(default)]
    pub demo: bool,
}

struct Parsed {
    header: Vec<String>,
    columns: HashMap<usize, String>,
    rows: Vec<Result<Row, String>>,
    filled: Vec<usize>,
}

fn parse(r: &ImportFile) -> Result<Parsed, ApiError> {
    if r.text.len() > MAX_FILE_BYTES {
        return Err(ApiError::bad_request("the file is larger than 10 MB"));
    }
    let t = file::read(&r.text).map_err(ApiError::bad_request)?;
    // The heading is stored and shown as it is, so it must not be somebody's details.
    if t.header
        .iter()
        .any(|h| file::phone(h).is_some() || file::email(h).is_some())
    {
        return Err(ApiError::bad_request(
            "the first row holds a phone number or an email; add a row of column names above it",
        ));
    }
    let columns = match &r.mapping {
        None => file::guess(&t.header)
            .into_iter()
            .map(|(i, f)| (i, f.to_string()))
            .collect(),
        Some(m) => {
            let mut used = HashSet::new();
            for (i, f) in m {
                if *i >= t.header.len() || !file::FIELDS.contains(&f.as_str()) {
                    return Err(ApiError::bad_request(
                        "unknown column or field in the mapping",
                    ));
                }
                if !used.insert(f) {
                    return Err(ApiError::bad_request(format!(
                        "two columns are both set to {f}"
                    )));
                }
            }
            m.clone()
        }
    };
    let filled = (0..t.header.len())
        .map(|i| {
            t.rows
                .iter()
                .filter(|row| !row[i].trim().is_empty())
                .count()
        })
        .collect();
    let rows = t.rows.iter().map(|c| file::clean(c, &columns)).collect();
    Ok(Parsed {
        header: t.header,
        columns,
        rows,
        filled,
    })
}

/// What the file holds and how it would be read. Saves nothing and returns no values from the file.
pub async fn preview(pool: &PgPool, ctx: &AuthCtx, r: ImportFile) -> Result<Value, ApiError> {
    require_duty(pool, ctx, CREATOR_OPS).await?;
    let p = parse(&r)?;
    let mut seen = HashSet::new();
    let (mut repeated, mut notes) = (0, HashMap::<String, usize>::new());
    for row in &p.rows {
        match row {
            Ok(row) => {
                let mut again = false;
                for (platform, handle, _) in &row.accounts {
                    again |= !seen.insert((*platform, handle.clone()));
                }
                repeated += usize::from(again);
                for n in &row.notes {
                    *notes.entry(n.clone()).or_default() += 1;
                }
            }
            Err(e) => *notes.entry(format!("Left out: {e}")).or_default() += 1,
        }
    }
    let mut notes: Vec<_> = notes.into_iter().collect();
    notes.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(json!({
        "rows": p.rows.len(),
        "usable": p.rows.iter().filter(|r| r.is_ok()).count(),
        "repeated": repeated,
        "columns": p.header.iter().enumerate().map(|(i, name)| json!({
            "index": i, "name": name, "field": p.columns.get(&i), "filled": p.filled[i],
        })).collect::<Vec<_>>(),
        "notes": notes.into_iter().map(|(text, rows)| json!({"text": text, "rows": rows})).collect::<Vec<_>>(),
    }))
}

fn basis(v: Option<&str>) -> Result<Option<&str>, ApiError> {
    match v.map(str::trim).filter(|b| !b.is_empty()) {
        Some(b) if b.chars().count() > 300 || b.chars().any(char::is_control) => Err(
            ApiError::bad_request("describe the consent in at most 300 characters"),
        ),
        b => Ok(b),
    }
}

pub async fn import(
    pool: &PgPool,
    vault: Option<&Vault>,
    ctx: &AuthCtx,
    r: ImportFile,
) -> Result<Value, ApiError> {
    require_duty(pool, ctx, CREATOR_OPS).await?;
    let consent = basis(r.consent_basis.as_deref())?;
    let p = parse(&r)?;
    if vault.is_none() && p.columns.values().any(|f| f == "phone" || f == "email") {
        return Err(ApiError::conflict(
            "no_encryption_key",
            "phone and email cannot be stored yet: the server has no APP_ENCRYPTION_KEY. Set it, or leave those columns out",
        ));
    }
    let id = Uuid::new_v4();
    let filename: String = r
        .filename
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    // Only names we know are kept as written: without a heading, the first row is somebody's details.
    let known = file::guess(&p.header);
    let mapping: HashMap<&str, String> = p
        .columns
        .iter()
        .map(|(i, f)| {
            let name = match known.contains_key(i) {
                true => p.header[*i].clone(),
                false => format!("column {}", i + 1),
            };
            (f.as_str(), name)
        })
        .collect();
    let busy = || {
        ApiError::conflict(
            "import_running",
            "another list is being imported right now; try again in a minute",
        )
    };
    let _turn = IMPORTS.try_acquire().map_err(|_| busy())?;
    let mut tx = pool.begin().await?;
    // One import at a time in a workspace, so two files cannot add the same creator twice.
    let (mine,): (bool,) = sqlx::query_as(
        "SELECT pg_try_advisory_xact_lock(hashtext('creator-import'), hashtext($1))",
    )
    .bind(ctx.workspace_id.to_string())
    .fetch_one(&mut *tx)
    .await?;
    if !mine {
        return Err(busy());
    }
    sqlx::query(
        "INSERT INTO creator_imports (id, workspace_id, filename, mapping, consent_basis, demo, total,
                                      inserted, merged, rejected, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,0,0,0,$8)",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(filename)
    .bind(json!(mapping))
    .bind(consent)
    .bind(r.demo)
    .bind(p.rows.len() as i32)
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?;
    let (mut inserted, mut merged, mut rejected) = (0, 0, 0);
    for (i, row) in p.rows.into_iter().enumerate() {
        let saved = match row {
            Ok(row) => save(&mut tx, vault, ctx.workspace_id, id, r.demo, consent, &row)
                .await?
                .map(|new| (new, row.notes)),
            Err(e) => Err(e),
        };
        let (left_out, notes) = match saved {
            Ok((true, notes)) => {
                inserted += 1;
                (false, notes)
            }
            Ok((false, notes)) => {
                merged += 1;
                (false, notes)
            }
            Err(e) => {
                rejected += 1;
                (true, vec![e])
            }
        };
        if !notes.is_empty() {
            sqlx::query(
                "INSERT INTO creator_import_rows (import_id, row_no, rejected, notes) VALUES ($1,$2,$3,$4)",
            )
            .bind(id)
            .bind(i as i32 + 1)
            .bind(left_out)
            .bind(notes)
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query("UPDATE creator_imports SET inserted=$2, merged=$3, rejected=$4 WHERE id=$1")
        .bind(id)
        .bind(inserted)
        .bind(merged)
        .bind(rejected)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut *tx,
        ctx,
        "creators.imported",
        id,
        json!({"inserted": inserted, "merged": merged, "rejected": rejected, "demo": r.demo}),
    )
    .await?;
    tx.commit().await?;
    import_report(pool, ctx, id).await
}

const SAME_ACCOUNT: &str = "EXISTS (SELECT 1 FROM creator_accounts a
      JOIN unnest($2::text[], $3::text[]) n(platform, handle) USING (platform, handle)
     WHERE a.creator_id = c.id AND a.workspace_id = $1)";

/// `Ok(true)`: a new creator. `Ok(false)`: joined with one already here. `Err`: why it was left out.
async fn save(
    tx: &mut PgConnection,
    vault: Option<&Vault>,
    ws: Uuid,
    import: Uuid,
    demo: bool,
    consent: Option<&str>,
    r: &Row,
) -> Result<Result<bool, String>, sqlx::Error> {
    let platforms: Vec<&str> = r.accounts.iter().map(|a| a.0).collect();
    let handles: Vec<&str> = r.accounts.iter().map(|a| a.1.as_str()).collect();
    let hash = |v: &Option<String>| Some(vault?.find(ws, v.as_ref()?));
    let (phone_hash, email_hash) = (hash(&r.phone), hash(&r.email));
    // The same account is the same creator. The same phone or email is too, unless the two have
    // different accounts on one platform: then a manager or agency answers for both.
    let found: Option<(Uuid, bool)> = sqlx::query_as(&format!(
        "SELECT c.id, c.demo FROM creators c
          WHERE c.workspace_id = $1 AND ({SAME_ACCOUNT}
             OR (c.id IN (SELECT creator_id FROM creator_contacts
                           WHERE workspace_id = $1 AND (phone_hash = $4 OR email_hash = $5))
                 AND NOT EXISTS (SELECT 1 FROM creator_accounts a
                                  WHERE a.creator_id = c.id AND a.platform = ANY($2))))
          ORDER BY {SAME_ACCOUNT} DESC, c.created_at, c.id LIMIT 1"
    ))
    .bind(ws)
    .bind(&platforms)
    .bind(&handles)
    .bind(&phone_hash)
    .bind(&email_hash)
    .fetch_optional(&mut *tx)
    .await?;
    match found {
        Some((_, false)) if demo => {
            return Ok(Err(
                "a real creator already has this account, so the demo row was not used".into(),
            ))
        }
        Some((_, true)) if !demo => {
            return Ok(Err(
                "a demo creator has this account; remove the demo creators first".into(),
            ))
        }
        _ => {}
    }
    let id = found.map_or_else(Uuid::new_v4, |f| f.0);
    // What is already known stays; the file only fills gaps. Follower counts come from the file.
    sqlx::query(
        "INSERT INTO creators AS c (id, workspace_id, display_name, city, state, pin_code, languages, niches,
                                    rate_text, rate_min_minor, rate_max_minor, consent_basis, consent_at, demo, import_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12::text, CASE WHEN $12::text IS NOT NULL THEN now() END, $13,$14)
         ON CONFLICT (id) DO UPDATE SET
           city = COALESCE(c.city, EXCLUDED.city),
           state = COALESCE(c.state, EXCLUDED.state),
           pin_code = COALESCE(c.pin_code, EXCLUDED.pin_code),
           languages = ARRAY(SELECT DISTINCT unnest(c.languages || EXCLUDED.languages) ORDER BY 1),
           niches = ARRAY(SELECT DISTINCT unnest(c.niches || EXCLUDED.niches) ORDER BY 1),
           rate_min_minor = CASE WHEN c.rate_text IS NULL THEN EXCLUDED.rate_min_minor ELSE c.rate_min_minor END,
           rate_max_minor = CASE WHEN c.rate_text IS NULL THEN EXCLUDED.rate_max_minor ELSE c.rate_max_minor END,
           rate_text = COALESCE(c.rate_text, EXCLUDED.rate_text),
           consent_basis = COALESCE(c.consent_basis, EXCLUDED.consent_basis),
           consent_at = COALESCE(c.consent_at, EXCLUDED.consent_at),
           updated_at = now()",
    )
    .bind(id)
    .bind(ws)
    .bind(&r.name)
    .bind(&r.city)
    .bind(&r.state)
    .bind(&r.pin_code)
    .bind(&r.languages)
    .bind(&r.niches)
    .bind(&r.rate_text)
    .bind(r.rate.map(|x| x.0))
    .bind(r.rate.map(|x| x.1))
    .bind(consent)
    .bind(demo)
    .bind(import)
    .execute(&mut *tx)
    .await?;
    for (platform, handle, followers) in &r.accounts {
        sqlx::query(
            "INSERT INTO creator_accounts (workspace_id, creator_id, platform, handle, followers) VALUES ($1,$2,$3,$4,$5)
             ON CONFLICT (workspace_id, platform, handle) DO UPDATE
               SET followers = COALESCE(EXCLUDED.followers, creator_accounts.followers)",
        )
        .bind(ws)
        .bind(id)
        .bind(platform)
        .bind(handle)
        .bind(followers)
        .execute(&mut *tx)
        .await?;
    }
    if let (Some(v), true) = (vault, r.phone.is_some() || r.email.is_some()) {
        sqlx::query(
            "INSERT INTO creator_contacts AS k (creator_id, workspace_id, phone_enc, phone_hash, email_enc, email_hash)
             VALUES ($1,$2,$3,$4,$5,$6)
             ON CONFLICT (creator_id) DO UPDATE SET
               phone_enc = COALESCE(k.phone_enc, EXCLUDED.phone_enc),
               phone_hash = COALESCE(k.phone_hash, EXCLUDED.phone_hash),
               email_enc = COALESCE(k.email_enc, EXCLUDED.email_enc),
               email_hash = COALESCE(k.email_hash, EXCLUDED.email_hash)",
        )
        .bind(id)
        .bind(ws)
        .bind(r.phone.as_ref().map(|p| v.seal(id, p)))
        .bind(phone_hash)
        .bind(r.email.as_ref().map(|e| v.seal(id, e)))
        .bind(email_hash)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(&format!(
        "UPDATE creators SET followers = n, tier = {TIER}
           FROM (SELECT max(followers) AS n FROM creator_accounts WHERE creator_id = $1) x WHERE id = $1"
    ))
    .bind(id)
    .execute(&mut *tx)
    .await?;
    Ok(Ok(found.is_none()))
}

const IMPORT: &str =
    "SELECT i.id, i.filename, i.mapping, i.consent_basis, i.demo, i.total, i.inserted,
        i.merged, i.rejected, u.display_name AS created_by, i.created_at
   FROM creator_imports i JOIN users u ON u.id = i.created_by";

#[derive(Serialize, sqlx::FromRow)]
pub struct Import {
    id: Uuid,
    filename: String,
    mapping: Value,
    consent_basis: Option<String>,
    demo: bool,
    total: i32,
    inserted: i32,
    merged: i32,
    rejected: i32,
    created_by: String,
    created_at: DateTime<Utc>,
}

pub async fn imports(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<Import>, ApiError> {
    require_duty(pool, ctx, CREATOR_OPS).await?;
    Ok(sqlx::query_as(&format!(
        "{IMPORT} WHERE i.workspace_id=$1 ORDER BY i.created_at DESC LIMIT 50"
    ))
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

/// The counts and the first 500 rows that had a problem. Row 1 is the first creator in the file.
pub async fn import_report(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Value, ApiError> {
    require_duty(pool, ctx, CREATOR_OPS).await?;
    let i: Import = sqlx::query_as(&format!("{IMPORT} WHERE i.workspace_id=$1 AND i.id=$2"))
        .bind(ctx.workspace_id)
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let rows: Vec<(i32, bool, Vec<String>)> = sqlx::query_as(
        "SELECT row_no, rejected, notes FROM creator_import_rows WHERE import_id=$1
          ORDER BY rejected DESC, row_no LIMIT 500",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let mut v = json!(i);
    v["problems"] = rows
        .into_iter()
        .map(|(row, rejected, notes)| json!({"row": row, "rejected": rejected, "notes": notes}))
        .collect();
    Ok(v)
}

#[derive(Debug, Default, Deserialize)]
pub struct Filter {
    /// Part of a name or an account name.
    pub q: Option<String>,
    pub platform: Option<String>,
    pub city: Option<String>,
    pub language: Option<String>,
    pub niche: Option<String>,
    pub tier: Option<String>,
    pub status: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Creator {
    id: Uuid,
    display_name: String,
    city: Option<String>,
    state: Option<String>,
    languages: Vec<String>,
    niches: Vec<String>,
    followers: Option<i64>,
    tier: Option<String>,
    rate_min_minor: Option<i64>,
    rate_max_minor: Option<i64>,
    status: String,
    consent_basis: Option<String>,
    consent_at: Option<DateTime<Utc>>,
    demo: bool,
    accounts: Value,
    /// Whether contact details are on file; the details themselves need `contact`.
    has_phone: bool,
    has_email: bool,
    /// They sign in themselves (ADR 0028).
    has_login: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const CREATOR: &str = "SELECT c.*, k.phone_enc IS NOT NULL AS has_phone, k.email_enc IS NOT NULL AS has_email,
        c.user_id IS NOT NULL AS has_login,
        (SELECT COALESCE(jsonb_agg(jsonb_build_object('platform', a.platform, 'handle', a.handle, 'followers', a.followers)
                                   ORDER BY a.followers DESC NULLS LAST, a.platform), '[]')
           FROM creator_accounts a WHERE a.creator_id = c.id) AS accounts
   FROM creators c LEFT JOIN creator_contacts k ON k.creator_id = c.id";

const WHERE: &str = "c.workspace_id = $1
   AND ($2::text IS NULL OR c.display_name ILIKE $2
        OR EXISTS (SELECT 1 FROM creator_accounts a WHERE a.creator_id = c.id AND a.handle ILIKE $2))
   AND ($3::text IS NULL OR EXISTS (SELECT 1 FROM creator_accounts a WHERE a.creator_id = c.id AND a.platform = $3))
   AND ($4::text IS NULL OR c.city = $4)
   AND ($5::text IS NULL OR $5 = ANY(c.languages))
   AND ($6::text IS NULL OR $6 = ANY(c.niches))
   AND ($7::text IS NULL OR c.tier = $7)
   AND ($8::text IS NULL OR c.status = $8)";

pub async fn list(pool: &PgPool, ctx: &AuthCtx, f: Filter) -> Result<Value, ApiError> {
    let some = |v: Option<String>| -> Option<String> {
        v.map(|s| s.trim().into())
            .filter(|s: &String| !s.is_empty())
    };
    let like = some(f.q).map(|q| {
        let q = q.trim_start_matches('@').replace('\\', "\\\\");
        format!("%{}%", q.replace('%', "\\%").replace('_', "\\_"))
    });
    let by = [f.platform, f.city, f.language, f.niche, f.tier, f.status].map(some);
    let limit = f.limit.unwrap_or(50).clamp(1, 100);
    let offset = f.offset.unwrap_or(0).max(0);
    let page = format!(
        "{CREATOR} WHERE {WHERE} ORDER BY c.followers DESC NULLS LAST, c.id LIMIT $9 OFFSET $10"
    );
    let count = format!("SELECT count(*) FROM creators c WHERE {WHERE}");
    let mut items = sqlx::query_as::<_, Creator>(&page)
        .bind(ctx.workspace_id)
        .bind(&like);
    let mut total = sqlx::query_as::<_, (i64,)>(&count)
        .bind(ctx.workspace_id)
        .bind(&like);
    for v in &by {
        items = items.bind(v);
        total = total.bind(v);
    }
    let items = items.bind(limit).bind(offset).fetch_all(pool).await?;
    let (total,) = total.fetch_one(pool).await?;
    // What the filters can offer, over the whole directory.
    type Offer = (i64, i64, i64, Vec<String>, Vec<String>, Vec<String>);
    let (all, waiting, demo, cities, languages, niches): Offer = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE status = 'pending_review'), count(*) FILTER (WHERE demo),
                ARRAY(SELECT DISTINCT city FROM creators WHERE workspace_id=$1 AND city IS NOT NULL ORDER BY 1 LIMIT 500),
                ARRAY(SELECT DISTINCT unnest(languages) FROM creators WHERE workspace_id=$1 ORDER BY 1),
                ARRAY(SELECT DISTINCT unnest(niches) FROM creators WHERE workspace_id=$1 ORDER BY 1)
           FROM creators WHERE workspace_id=$1",
    )
    .bind(ctx.workspace_id)
    .fetch_one(pool)
    .await?;
    Ok(json!({
        "items": items, "total": total, "limit": limit, "offset": offset,
        "all": all, "waiting": waiting, "demo": demo,
        "cities": cities, "languages": languages, "niches": niches,
    }))
}

pub async fn get(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Creator, ApiError> {
    sqlx::query_as(&format!("{CREATOR} WHERE c.workspace_id=$1 AND c.id=$2"))
        .bind(ctx.workspace_id)
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(ApiError::not_found)
}

pub(crate) async fn audit(
    db: impl sqlx::PgExecutor<'_>,
    ctx: &AuthCtx,
    action: &str,
    id: Uuid,
    metadata: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,'influencer',$5,$6)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(format!("user:{}", ctx.user_id))
    .bind(action)
    .bind(id)
    .bind(metadata)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn contact(
    pool: &PgPool,
    vault: Option<&Vault>,
    ctx: &AuthCtx,
    id: Uuid,
) -> Result<Value, ApiError> {
    require_duty(pool, ctx, CREATOR_OPS).await?;
    type Sealed = (Option<Vec<u8>>, Option<Vec<u8>>);
    let row: Option<Sealed> = sqlx::query_as(
        "SELECT phone_enc, email_enc FROM creator_contacts WHERE workspace_id=$1 AND creator_id=$2",
    )
    .bind(ctx.workspace_id)
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let (phone, email) = row.ok_or_else(ApiError::not_found)?;
    // Written down first: nobody sees the details without a record of it.
    audit(pool, ctx, "creator.contact_viewed", id, json!({})).await?;
    let open = |v: Option<Vec<u8>>| match v {
        None => Ok(None),
        Some(v) => vault.and_then(|k| k.open(id, &v)).map(Some).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "wrong_encryption_key",
                "these details were stored with another APP_ENCRYPTION_KEY and cannot be read",
            )
        }),
    };
    Ok(json!({"phone": open(phone)?, "email": open(email)?}))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    #[serde(default)]
    pub status: Option<String>,
    /// How this person agreed to be contacted. Empty text withdraws the consent.
    #[serde(default)]
    pub consent_basis: Option<String>,
}

pub async fn review(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    r: Review,
) -> Result<Creator, ApiError> {
    require_duty(pool, ctx, CREATOR_OPS).await?;
    let given = basis(r.consent_basis.as_deref())?;
    if let Some(s) = &r.status {
        if !["pending_review", "active", "paused", "blocked"].contains(&s.as_str()) {
            return Err(ApiError::bad_request("unknown status"));
        }
    }
    let mut tx = pool.begin().await?;
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT status, consent_basis FROM creators WHERE workspace_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(ctx.workspace_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (was, had) = row.ok_or_else(ApiError::not_found)?;
    let consent = match &r.consent_basis {
        Some(_) => given.map(str::to_string),
        None => had,
    };
    let mut status = r.status.clone().unwrap_or_else(|| was.clone());
    if status == "active" && consent.is_none() {
        if r.status.is_some() {
            return Err(ApiError::conflict(
                "consent_needed",
                "record how this creator agreed to be contacted before making them active",
            ));
        }
        status = "paused".into(); // the consent was withdrawn
    }
    sqlx::query(
        "UPDATE creators SET status=$3, consent_basis=$4::text, updated_at=now(),
                consent_at = CASE WHEN $4::text IS NULL THEN NULL
                                  WHEN consent_basis IS DISTINCT FROM $4::text THEN now() ELSE consent_at END
          WHERE workspace_id=$1 AND id=$2",
    )
    .bind(ctx.workspace_id)
    .bind(id)
    .bind(&status)
    .bind(&consent)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut *tx,
        ctx,
        "creator.reviewed",
        id,
        json!({"from": was, "to": status, "consent": consent.is_some()}),
    )
    .await?;
    tx.commit().await?;
    get(pool, ctx, id).await
}

/// For a person who asks to be forgotten. Only the fact that it happened is kept.
pub async fn remove(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<(), ApiError> {
    require_duty(pool, ctx, CREATOR_OPS).await?;
    let mut tx = pool.begin().await?;
    let done = sqlx::query("DELETE FROM creators WHERE workspace_id=$1 AND id=$2")
        .bind(ctx.workspace_id)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    audit(&mut *tx, ctx, "creator.deleted", id, json!({})).await?;
    tx.commit().await?;
    Ok(())
}

/// Every demo creator of this workspace.
pub async fn remove_demo(pool: &PgPool, ctx: &AuthCtx) -> Result<u64, ApiError> {
    require_duty(pool, ctx, CREATOR_OPS).await?;
    let mut tx = pool.begin().await?;
    let n = sqlx::query("DELETE FROM creators WHERE workspace_id=$1 AND demo")
        .bind(ctx.workspace_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    audit(
        &mut *tx,
        ctx,
        "creators.demo_removed",
        ctx.workspace_id,
        json!({"count": n}),
    )
    .await?;
    tx.commit().await?;
    Ok(n)
}
