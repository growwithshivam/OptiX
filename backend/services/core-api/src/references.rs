//! Swipe file: reference reels an operator saved. Workspace-scoped. The
//! source URL is display-only and never fetched (no SSRF surface).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;
use crate::jobs::audit_entity;

#[derive(Debug, Default, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct CreateReference {
    pub title: String,
    pub transcript: String,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub caption: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// The opening line with its changeable parts in [brackets].
    #[serde(default)]
    pub hook_template: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchReference {
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// Empty clears it.
    #[serde(default)]
    pub hook_template: Option<String>,
}

/// Short labels a person typed: trimmed, unique, at most 10.
pub fn clean_tags(tags: Vec<String>) -> Result<Vec<String>, ApiError> {
    let mut out: Vec<String> = vec![];
    for t in tags {
        let t = t.trim().to_string();
        if !(1..=60).contains(&t.chars().count()) || t.chars().any(char::is_control) {
            return Err(ApiError::bad_request("each name must be 1–60 characters"));
        }
        if !out.contains(&t) {
            out.push(t);
        }
    }
    if out.len() > 10 {
        return Err(ApiError::bad_request("at most 10 names"));
    }
    Ok(out)
}

/// A hook template, trimmed. Empty stays empty (it clears the saved one).
pub fn clean_template(t: &str) -> Result<String, ApiError> {
    let t = t.trim();
    if t.chars().count() > 300 || t.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "hook_template must be one line of at most 300 characters",
        ));
    }
    Ok(t.to_string())
}

/// An https link that is only ever shown, never fetched.
pub fn check_url(u: &str) -> Result<(), ApiError> {
    if !u.starts_with("https://") || u.len() > 2048 || u.chars().any(char::is_whitespace) {
        return Err(ApiError::bad_request(
            "source_url must be an https:// URL of at most 2048 characters",
        ));
    }
    Ok(())
}

fn trimmed(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl CreateReference {
    pub fn validate(&mut self) -> Result<(), ApiError> {
        self.title = self.title.trim().to_string();
        self.transcript = self.transcript.trim().to_string();
        self.source_url = trimmed(self.source_url.take());
        self.caption = trimmed(self.caption.take());
        // Postgres text rejects NUL (would be a 500); other control chars have no place in pasted copy.
        let bad = |s: &str| s.chars().any(|c| c.is_control() && c != '\n' && c != '\t');
        if bad(&self.title) || bad(&self.transcript) || self.caption.as_deref().is_some_and(bad) {
            return Err(ApiError::bad_request(
                "title, transcript and caption may not contain control characters",
            ));
        }
        if !(1..=200).contains(&self.title.chars().count()) {
            return Err(ApiError::bad_request("title must be 1–200 characters"));
        }
        if !(1..=5000).contains(&self.transcript.chars().count()) {
            return Err(ApiError::bad_request(
                "transcript must be 1–5000 characters",
            ));
        }
        if let Some(u) = &self.source_url {
            check_url(u)?;
        }
        self.tags = clean_tags(std::mem::take(&mut self.tags))?;
        if let Some(t) = &self.hook_template {
            self.hook_template = Some(clean_template(t)?);
        }
        if self
            .caption
            .as_ref()
            .is_some_and(|c| c.chars().count() > 2200)
        {
            return Err(ApiError::bad_request(
                "caption must be at most 2200 characters",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, sqlx::FromRow, Clone)]
pub struct Reference {
    pub id: Uuid,
    pub title: String,
    pub source_url: Option<String>,
    pub transcript: String,
    pub caption: Option<String>,
    pub tags: Vec<String>,
    pub hook_template: Option<String>,
    pub created_at: DateTime<Utc>,
}

impl Reference {
    /// Snapshot carried in `content_jobs.input.reference`.
    pub fn snapshot(&self) -> Value {
        json!({
            "id": self.id,
            "title": self.title,
            "source_url": self.source_url,
            "transcript": self.transcript,
            "caption": self.caption,
        })
    }
}

#[derive(Debug, Serialize)]
pub struct ReferenceDetail {
    #[serde(flatten)]
    pub reference: Reference,
    /// `pattern` from the newest succeeded research task of a remix job.
    pub breakdown: Option<Value>,
    pub jobs: Vec<Uuid>,
}

const COLS: &str = "id, title, source_url, transcript, caption, tags, hook_template, created_at";

pub async fn create(
    pool: &PgPool,
    ctx: &AuthCtx,
    mut req: CreateReference,
) -> Result<Reference, ApiError> {
    ctx.require_write()?;
    req.validate()?;
    let mut tx = pool.begin().await?;
    let r: Reference = sqlx::query_as(&format!(
        "INSERT INTO swipe_refs (id, workspace_id, title, source_url, transcript, caption, created_by, tags, hook_template)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,NULLIF($9,'')) RETURNING {COLS}"
    ))
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(&req.title)
    .bind(&req.source_url)
    .bind(&req.transcript)
    .bind(&req.caption)
    .bind(ctx.user_id)
    .bind(&req.tags)
    .bind(&req.hook_template)
    .fetch_one(&mut *tx)
    .await?;
    audit_entity(
        &mut tx,
        ctx,
        "reference.create",
        "swipe_ref",
        r.id,
        json!({"title": r.title}),
    )
    .await?;
    tx.commit().await?;
    Ok(r)
}

pub async fn patch(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    p: PatchReference,
) -> Result<Reference, ApiError> {
    ctx.require_write()?;
    let tags = p.tags.map(clean_tags).transpose()?;
    let template = p.hook_template.as_deref().map(clean_template).transpose()?;
    sqlx::query_as(&format!(
        "UPDATE swipe_refs SET tags=COALESCE($3,tags), hook_template=NULLIF(COALESCE($4,hook_template),'')
          WHERE id=$1 AND workspace_id=$2 RETURNING {COLS}"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(tags)
    .bind(template)
    .fetch_optional(pool)
    .await?
    .ok_or_else(ApiError::not_found)
}

pub async fn list(
    pool: &PgPool,
    ctx: &AuthCtx,
    limit: i64,
    offset: i64,
) -> Result<Vec<Reference>, ApiError> {
    Ok(sqlx::query_as(&format!(
        "SELECT {COLS} FROM swipe_refs WHERE workspace_id=$1
         ORDER BY created_at DESC, id LIMIT $2 OFFSET $3"
    ))
    .bind(ctx.workspace_id)
    .bind(limit.clamp(1, 100))
    .bind(offset.max(0))
    .fetch_all(pool)
    .await?)
}

/// Load one reference inside the caller's workspace (any executor).
pub async fn find<'e, E: sqlx::PgExecutor<'e>>(
    ex: E,
    workspace_id: Uuid,
    id: Uuid,
) -> Result<Option<Reference>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {COLS} FROM swipe_refs WHERE id=$1 AND workspace_id=$2"
    ))
    .bind(id)
    .bind(workspace_id)
    .fetch_optional(ex)
    .await
}

pub async fn get(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<ReferenceDetail, ApiError> {
    let reference = find(pool, ctx.workspace_id, id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let jobs: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM content_jobs WHERE workspace_id=$1 AND reference_id=$2
         ORDER BY created_at DESC, id",
    )
    .bind(ctx.workspace_id)
    .bind(id)
    .fetch_all(pool)
    .await?;
    let breakdown: Option<(Value,)> = sqlx::query_as(
        "SELECT t.output->'pattern' FROM tasks t JOIN content_jobs j ON j.id = t.job_id
         WHERE j.workspace_id=$1 AND j.reference_id=$2 AND t.stage='research'
           AND t.status='succeeded' AND t.output ? 'pattern'
         ORDER BY t.completed_at DESC LIMIT 1",
    )
    .bind(ctx.workspace_id)
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(ReferenceDetail {
        reference,
        breakdown: breakdown.map(|(v,)| v),
        jobs: jobs.into_iter().map(|(j,)| j).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok() -> CreateReference {
        CreateReference {
            title: "Reel".into(),
            transcript: "Line one.\n\tLine two.".into(),
            ..Default::default()
        }
    }

    #[test]
    fn validate_rejects_nul_and_control_chars_but_keeps_newlines_and_tabs() {
        assert!(ok().validate().is_ok());
        let cases: [fn(&mut CreateReference); 3] = [
            |r| r.transcript = "before\0after".into(),
            |r| r.title = "bell\u{7}".into(),
            |r| r.caption = Some("nul\0".into()),
        ];
        for f in cases {
            let mut r = ok();
            f(&mut r);
            let err = r.validate().unwrap_err();
            assert_eq!(err.code, "validation_error");
        }
    }
}
