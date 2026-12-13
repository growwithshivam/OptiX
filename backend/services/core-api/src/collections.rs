//! Collections: named sets of collected videos, by category. Browsing costs nothing: every number comes from
//! readings already stored.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::types::Json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;
use crate::jobs::audit_entity;

pub const CATEGORIES: [&str; 4] = [
    "formats",
    "editing_styles",
    "visual_hooks",
    "signature_series",
];
const MAX_VIDEOS: i64 = 500;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectionIn {
    pub name: String,
    pub category: String,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Collection {
    pub id: Uuid,
    pub name: String,
    pub category: String,
    pub created_at: DateTime<Utc>,
    pub content_item_ids: Vec<Uuid>,
}

/// A collected video with its newest view count and its score against the creator's usual.
#[derive(Debug, Serialize, Clone)]
pub struct Video {
    pub content_item_id: Uuid,
    pub title: Option<String>,
    pub url: String,
    pub platform: String,
    pub published_at: Option<DateTime<Utc>>,
    pub creator_id: Option<Uuid>,
    pub creator: Option<String>,
    /// The creator is watched or on a named list.
    pub watched: bool,
    pub views: Option<i64>,
    pub ratio: Option<f64>,
    pub outlier: bool,
    /// What a person saved; only the visual format falls back to the AI reading.
    pub variables: BTreeMap<String, String>,
    pub synthetic: bool,
}

#[derive(sqlx::FromRow)]
struct VideoRow {
    id: Uuid,
    title: Option<String>,
    canonical_url: String,
    platform: String,
    published_at: Option<DateTime<Utc>>,
    creator_id: Option<Uuid>,
    creator: Option<String>,
    watched: bool,
    views: Option<i64>,
    variables: Option<Json<BTreeMap<String, String>>>,
    ai_format: Option<String>,
    synthetic: bool,
}

/// The given videos of one workspace, biggest outlier first.
pub async fn videos(
    pool: &PgPool,
    ws: Uuid,
    ids: &[Uuid],
    now: DateTime<Utc>,
) -> Result<Vec<Video>, ApiError> {
    let rows: Vec<VideoRow> = sqlx::query_as(
        "SELECT c.id, c.title, c.canonical_url, c.platform, c.published_at, c.creator_id, c.synthetic,
                COALESCE(e.display_name, e.handle) AS creator,
                COALESCE(e.tracked OR cardinality(e.lists) > 0, false) AS watched,
                (SELECT m.views FROM content_metric_snapshots m WHERE m.content_item_id = c.id AND m.views IS NOT NULL
                  ORDER BY m.captured_at DESC LIMIT 1) AS views,
                (SELECT b.variables FROM content_breakdowns b WHERE b.content_item_id = c.id) AS variables,
                (SELECT a.result->>'format' FROM content_analyses a WHERE a.content_item_id = c.id
                  ORDER BY a.prompt_version DESC LIMIT 1) AS ai_format
           FROM content_items c LEFT JOIN external_creators e ON e.id = c.creator_id
          WHERE c.workspace_id = $1 AND c.id = ANY($2)",
    )
    .bind(ws)
    .bind(ids)
    .fetch_all(pool)
    .await?;
    let scores = crate::radar::scored_items(pool, ws, ids, now).await?;
    let mut out: Vec<Video> = rows
        .into_iter()
        .map(|r| {
            let score = scores.get(&r.id).map(|s| &s.score);
            let mut variables = r.variables.map(|v| v.0).unwrap_or_default();
            if let Some(f) = r.ai_format {
                variables
                    .entry("visual_format".into())
                    .or_insert_with(|| f.replace('_', " "));
            }
            Video {
                content_item_id: r.id,
                title: r.title,
                url: r.canonical_url,
                platform: r.platform,
                published_at: r.published_at,
                creator_id: r.creator_id,
                creator: r.creator,
                watched: r.watched,
                views: r.views,
                ratio: score.and_then(|s| s.ratio),
                outlier: score.is_some_and(|s| s.outlier),
                variables,
                synthetic: r.synthetic,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.ratio
            .unwrap_or(-1.0)
            .total_cmp(&a.ratio.unwrap_or(-1.0))
            .then(a.content_item_id.cmp(&b.content_item_id))
    });
    Ok(out)
}

const COLS: &str = "k.id, k.name, k.category, k.created_at,
    ARRAY(SELECT i.content_item_id FROM collection_items i WHERE i.collection_id = k.id) AS content_item_ids";

pub async fn list(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<Collection>, ApiError> {
    Ok(sqlx::query_as(&format!(
        "SELECT {COLS} FROM collections k WHERE k.workspace_id=$1 ORDER BY k.category, lower(k.name)"
    ))
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

pub async fn create(pool: &PgPool, ctx: &AuthCtx, c: CollectionIn) -> Result<Collection, ApiError> {
    ctx.require_write()?;
    let name = c.name.trim();
    if !(1..=80).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err(ApiError::bad_request("name must be 1–80 characters"));
    }
    if !CATEGORIES.contains(&c.category.as_str()) {
        return Err(ApiError::bad_request(format!(
            "category must be one of {CATEGORIES:?}"
        )));
    }
    let mut tx = pool.begin().await?;
    let made: Option<Collection> = sqlx::query_as(
        "INSERT INTO collections (id, workspace_id, name, category, created_by) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (workspace_id, name) DO NOTHING
         RETURNING id, name, category, created_at, '{}'::uuid[] AS content_item_ids",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(name)
    .bind(&c.category)
    .bind(ctx.user_id)
    .fetch_optional(&mut *tx)
    .await?;
    let made = made.ok_or_else(|| {
        ApiError::conflict("name_taken", "a collection with this name already exists")
    })?;
    audit_entity(
        &mut tx,
        ctx,
        "collection.create",
        "collection",
        made.id,
        json!({"name": made.name}),
    )
    .await?;
    tx.commit().await?;
    Ok(made)
}

pub async fn get(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    now: DateTime<Utc>,
) -> Result<Value, ApiError> {
    let c: Collection = sqlx::query_as(&format!(
        "SELECT {COLS} FROM collections k WHERE k.id=$1 AND k.workspace_id=$2"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(ApiError::not_found)?;
    let videos = videos(pool, ctx.workspace_id, &c.content_item_ids, now).await?;
    Ok(json!({"collection": c, "videos": videos}))
}

pub async fn delete(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<(), ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let gone: Option<(String,)> =
        sqlx::query_as("DELETE FROM collections WHERE id=$1 AND workspace_id=$2 RETURNING name")
            .bind(id)
            .bind(ctx.workspace_id)
            .fetch_optional(&mut *tx)
            .await?;
    let (name,) = gone.ok_or_else(ApiError::not_found)?;
    audit_entity(
        &mut tx,
        ctx,
        "collection.delete",
        "collection",
        id,
        json!({"name": name}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Put a video in a collection. Doing it twice changes nothing.
pub async fn add(pool: &PgPool, ctx: &AuthCtx, id: Uuid, item: Uuid) -> Result<(), ApiError> {
    ctx.require_write()?;
    let found: Option<(i64,)> = sqlx::query_as(
        "SELECT (SELECT count(*) FROM collection_items i WHERE i.collection_id = k.id AND i.content_item_id <> $3)
           FROM collections k JOIN content_items c ON c.workspace_id = k.workspace_id
          WHERE k.id=$1 AND k.workspace_id=$2 AND c.id=$3",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(item)
    .fetch_optional(pool)
    .await?;
    let (others,) = found.ok_or_else(ApiError::not_found)?;
    if others >= MAX_VIDEOS {
        return Err(ApiError::bad_request(format!(
            "a collection holds at most {MAX_VIDEOS} videos"
        )));
    }
    sqlx::query(
        "INSERT INTO collection_items (collection_id, content_item_id) VALUES ($1,$2) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(item)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove(pool: &PgPool, ctx: &AuthCtx, id: Uuid, item: Uuid) -> Result<(), ApiError> {
    ctx.require_write()?;
    let n = sqlx::query(
        "DELETE FROM collection_items i USING collections k
          WHERE k.id = i.collection_id AND k.id=$1 AND k.workspace_id=$2 AND i.content_item_id=$3",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(item)
    .execute(pool)
    .await?
    .rows_affected();
    (n == 1).then_some(()).ok_or_else(ApiError::not_found)
}
