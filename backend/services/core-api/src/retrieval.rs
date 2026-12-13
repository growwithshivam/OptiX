//! Slice VI8 (ADR 0016): retrieval and evidence packs. Rust builds every pack:
//! SQL filters first, then full-text search ('simple' config), then a fused
//! ranking of text relevance, measured outlier strength and recency
//! (reciprocal rank fusion, k = 60), at most 3 items per creator and 12 in
//! all. A model only ever sees a pack, and may only cite its IDs.

// SQLx row tuples read clearer inline than as one-off type aliases.
#![allow(clippy::type_complexity)]

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;
use crate::radar;

pub const PACK_MAX: usize = 12;
pub const PER_CREATOR: usize = 3;
pub const CANDIDATES: i64 = 50;
pub const RRF_K: f64 = 60.0;
pub const EXCERPT_CHARS: usize = 600;

#[derive(Debug, Default, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct SearchRequest {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub platforms: Option<Vec<String>>,
    #[serde(default)]
    pub brand_id: Option<Uuid>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub published_after: Option<DateTime<Utc>>,
    #[serde(default)]
    pub published_before: Option<DateTime<Utc>>,
    #[serde(default)]
    pub cluster_id: Option<Uuid>,
    /// relevance (default) | outlier | recent
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(sqlx::FromRow)]
struct Cand {
    id: Uuid,
    creator_id: Option<Uuid>,
    published_at: Option<DateTime<Utc>>,
    description: Option<String>,
    creator: Option<String>,
    rank: f32,
}

fn rrf(rank: usize) -> f64 {
    1.0 / (RRF_K + rank as f64 + 1.0)
}

const STOP: [&str; 16] = [
    "the", "and", "for", "with", "how", "what", "why", "you", "your", "are", "this", "that",
    "from", "into", "who", "about",
];

/// The tsquery text for a search box query (see `search`).
pub fn match_query(q: &str) -> String {
    let l = q.to_lowercase();
    if l.contains('"') || l.contains(" or ") || l.split_whitespace().any(|w| w.starts_with('-')) {
        return q.to_string();
    }
    let words: Vec<String> = l
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3 && !STOP.contains(w))
        .map(str::to_string)
        .collect();
    if words.is_empty() {
        q.to_string()
    } else {
        words.join(" or ")
    }
}

fn entry(
    s: &radar::ScoredItem,
    creator: Option<&str>,
    description: Option<&str>,
    rank: f64,
) -> Value {
    json!({
        "id": format!("ci:{}", s.id), "content_item_id": s.id, "title": s.title, "url": s.url,
        "platform": s.platform, "format": s.format, "creator": creator, "published_at": s.published_at,
        "views": s.score.latest_views, "ratio": s.score.ratio, "matched_age_h": s.score.matched_age_h,
        "outlier": s.score.outlier, "synthetic": s.synthetic,
        "excerpt": description.unwrap_or("").chars().take(EXCERPT_CHARS).collect::<String>(),
        "rank": (rank * 10_000.0).round() / 10_000.0,
    })
}

/// One collected item as evidence; None when it is not in this workspace (or no longer stored).
pub async fn item(
    pool: &PgPool,
    ws: Uuid,
    id: Uuid,
    now: DateTime<Utc>,
) -> Result<Option<Value>, ApiError> {
    let scored = radar::scored_items(pool, ws, &[id], now).await?;
    let Some(s) = scored.get(&id) else {
        return Ok(None);
    };
    let (description, creator): (Option<String>, Option<String>) = sqlx::query_as(
        "SELECT c.description, e.display_name FROM content_items c
           LEFT JOIN external_creators e ON e.id = c.creator_id WHERE c.id=$1",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    Ok(Some(entry(
        s,
        creator.as_deref(),
        description.as_deref(),
        1.0,
    )))
}

/// Ranked, diversified evidence for a request. Each entry carries a stable
/// evidence ID `ci:<uuid>` and only measured numbers.
pub async fn search(
    pool: &PgPool,
    ws: Uuid,
    r: &SearchRequest,
    now: DateTime<Utc>,
) -> Result<Vec<Value>, ApiError> {
    let q = r.query.as_deref().map(str::trim).filter(|q| !q.is_empty());
    if q.is_some_and(|q| q.chars().count() > 200) {
        return Err(ApiError::bad_request(
            "query must be at most 200 characters",
        ));
    }
    // Plain words match any meaningful term (ranked by how many match); quotes,
    // "or" and "-" keep the user's own websearch syntax.
    let q_match = q.map(match_query);
    let q = q_match.as_deref();
    if r.platforms.as_ref().is_some_and(|p| {
        p.iter()
            .any(|x| !crate::ingestion::PLATFORMS.contains(&x.as_str()))
    }) {
        return Err(ApiError::bad_request(
            "platforms must be youtube, instagram, tiktok or web",
        ));
    }
    let limit = r.limit.unwrap_or(PACK_MAX).clamp(1, 50);
    let cands: Vec<Cand> = sqlx::query_as(
        "SELECT c.id, c.creator_id, c.published_at, c.description, e.display_name AS creator,
                CASE WHEN $2::text IS NULL THEN 0::real
                     ELSE ts_rank(c.search, websearch_to_tsquery('simple', $2)) END AS rank
           FROM content_items c JOIN sources s ON s.id = c.source_id
           LEFT JOIN external_creators e ON e.id = c.creator_id
          WHERE c.workspace_id=$1
            AND ($2::text IS NULL OR c.search @@ websearch_to_tsquery('simple', $2))
            AND ($3::text[] IS NULL OR c.platform = ANY($3))
            AND ($4::uuid IS NULL OR s.brand_id = $4)
            AND ($5::text IS NULL OR c.language = $5)
            AND ($6::text IS NULL OR c.region = $6)
            AND ($7::timestamptz IS NULL OR c.published_at >= $7)
            AND ($8::timestamptz IS NULL OR c.published_at < $8)
            AND ($9::uuid IS NULL OR EXISTS (SELECT 1 FROM content_topics t
                                              WHERE t.content_item_id = c.id AND t.cluster_id = $9))
          ORDER BY rank DESC, c.published_at DESC NULLS LAST LIMIT $10",
    )
    .bind(ws)
    .bind(q)
    .bind(&r.platforms)
    .bind(r.brand_id)
    .bind(&r.language)
    .bind(&r.region)
    .bind(r.published_after)
    .bind(r.published_before)
    .bind(r.cluster_id)
    .bind(if q.is_some() { CANDIDATES } else { 200 })
    .fetch_all(pool)
    .await?;
    let ids: Vec<Uuid> = cands.iter().map(|c| c.id).collect();
    let scored = radar::scored_items(pool, ws, &ids, now).await?;

    // Three rankings, fused.
    let mut by_text: Vec<&Cand> = cands.iter().collect();
    by_text.sort_by(|a, b| b.rank.partial_cmp(&a.rank).unwrap());
    let strength = |c: &Cand| {
        scored
            .get(&c.id)
            .and_then(|s| s.score.strength)
            .unwrap_or(-1.0)
    };
    let mut by_outlier: Vec<&Cand> = cands.iter().collect();
    by_outlier.sort_by(|a, b| strength(b).partial_cmp(&strength(a)).unwrap());
    let mut by_recent: Vec<&Cand> = cands.iter().collect();
    by_recent.sort_by_key(|c| std::cmp::Reverse(c.published_at));
    let mut fused: HashMap<Uuid, f64> = HashMap::new();
    let weights = match r.sort.as_deref() {
        Some("outlier") => (0.5, 2.0, 0.5),
        Some("recent") => (0.5, 0.5, 2.0),
        _ => (if q.is_some() { 2.0 } else { 0.0 }, 1.0, 1.0),
    };
    for (list, w) in [
        (&by_text, weights.0),
        (&by_outlier, weights.1),
        (&by_recent, weights.2),
    ] {
        for (i, c) in list.iter().enumerate() {
            *fused.entry(c.id).or_default() += w * rrf(i);
        }
    }
    let mut order: Vec<&Cand> = cands.iter().collect();
    order.sort_by(|a, b| fused[&b.id].partial_cmp(&fused[&a.id]).unwrap());

    let mut per_creator: HashMap<Option<Uuid>, usize> = HashMap::new();
    let mut out = Vec::new();
    for c in order {
        let n = per_creator.entry(c.creator_id).or_default();
        if c.creator_id.is_some() && *n >= PER_CREATOR {
            continue;
        }
        *n += 1;
        let Some(s) = scored.get(&c.id) else { continue };
        out.push(entry(
            s,
            c.creator.as_deref(),
            c.description.as_deref(),
            fused[&c.id],
        ));
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

/// The evidence pack for an opportunity: its cluster's best items plus the
/// latest trend score (`ts:<uuid>`). Returns (pack, evidence IDs).
pub async fn pack_for_topic(
    pool: &PgPool,
    ws: Uuid,
    topic_id: Uuid,
    now: DateTime<Utc>,
) -> Result<(Vec<Value>, Vec<String>), ApiError> {
    let topic: Option<(Uuid, Option<Uuid>, String)> = sqlx::query_as(
        "SELECT brand_id, cluster_id, title FROM topics WHERE id=$1 AND workspace_id=$2",
    )
    .bind(topic_id)
    .bind(ws)
    .fetch_optional(pool)
    .await?;
    let (brand, cluster, title) = topic.ok_or_else(ApiError::not_found)?;
    let mut pack = match cluster {
        Some(c) => {
            search(
                pool,
                ws,
                &SearchRequest {
                    cluster_id: Some(c),
                    brand_id: Some(brand),
                    sort: Some("outlier".into()),
                    ..Default::default()
                },
                now,
            )
            .await?
        }
        // An unmeasured (discovery-only) topic: search by its title.
        None => {
            search(
                pool,
                ws,
                &SearchRequest {
                    query: Some(title),
                    brand_id: Some(brand),
                    ..Default::default()
                },
                now,
            )
            .await?
        }
    };
    if let Some(c) = cluster {
        let ts: Option<(Uuid, Option<f64>, f64, String, String, Value, DateTime<Utc>)> = sqlx::query_as(
            "SELECT id, score, confidence, confidence_label, lifecycle, components, computed_at FROM trend_scores
              WHERE cluster_id=$1 AND brand_id=$2 ORDER BY computed_at DESC LIMIT 1",
        )
        .bind(c)
        .bind(brand)
        .fetch_optional(pool)
        .await?;
        if let Some((id, score, conf, label, lc, comps, at)) = ts {
            pack.push(json!({"id": format!("ts:{id}"), "kind": "trend_score", "score": score, "confidence": conf,
                             "confidence_label": label, "lifecycle": lc, "components": comps, "computed_at": at}));
        }
    }
    // Prior item analyses (plan §9.1, `an:<run>`), so a brief can cite them.
    let item_ids: Vec<Uuid> = pack
        .iter()
        .filter_map(|p| p["content_item_id"].as_str().and_then(|x| x.parse().ok()))
        .collect();
    let analyses: Vec<(Uuid, Uuid, Value, bool)> = sqlx::query_as(
        "SELECT DISTINCT ON (content_item_id) run_id, content_item_id, result, synthetic FROM content_analyses
          WHERE content_item_id = ANY($1) AND workspace_id = $2 ORDER BY content_item_id, prompt_version DESC",
    )
    .bind(&item_ids)
    .bind(ws)
    .fetch_all(pool)
    .await?;
    for (run, item, r, syn) in analyses.into_iter().take(4) {
        pack.push(json!({"id": format!("an:{run}"), "kind": "analysis", "content_item": format!("ci:{item}"),
                         "hook": r["hook"], "promise": r["promise"], "format": r["format"],
                         "structure": r["structure"], "synthetic": syn}));
    }
    let ids = pack
        .iter()
        .filter_map(|p| p["id"].as_str().map(str::to_string))
        .collect();
    Ok((pack, ids))
}

pub async fn discover(
    pool: &PgPool,
    ctx: &AuthCtx,
    r: SearchRequest,
    now: DateTime<Utc>,
) -> Result<Vec<Value>, ApiError> {
    if let Some(b) = r.brand_id {
        let ok: Option<(Uuid,)> =
            sqlx::query_as("SELECT id FROM brands WHERE id=$1 AND workspace_id=$2")
                .bind(b)
                .bind(ctx.workspace_id)
                .fetch_optional(pool)
                .await?;
        ok.ok_or_else(|| ApiError::bad_request("brand_id not found in this workspace"))?;
    }
    let mut r = r;
    r.limit = Some(r.limit.unwrap_or(25).clamp(1, 50));
    search(pool, ctx.workspace_id, &r, now).await
}

#[cfg(test)]
mod tests {
    use super::match_query;

    #[test]
    fn plain_words_become_any_term_and_syntax_is_kept() {
        assert_eq!(
            match_query("How to cut CAC for D2C brands"),
            "cut or cac or d2c or brands"
        );
        assert_eq!(match_query("\"meal prep\" -vegan"), "\"meal prep\" -vegan");
        assert_eq!(match_query("a b"), "a b");
    }
}
