//! ADR 0028: what a creator sees and does with their own login. They are not a member of the workspace that
//! works with them, so everything here starts from `creators.user_id` and nothing else opens for them.

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::{sha256_hex, AuthCtx, Role};
use crate::campaigns::{self, Step};
use crate::error::ApiError;
use crate::{directory, modules, team};

/// The steps a creator takes themselves. Checks, disputes and approvals stay with the workspace.
#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum OwnStep {
    Answer {
        accepted: bool,
    },
    Draft {
        caption: String,
        media_url: Option<String>,
    },
    Published {
        url: String,
    },
}

pub async fn is_creator(pool: &PgPool, user: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM creators WHERE user_id=$1)")
        .bind(user)
        .fetch_one(pool)
        .await
}

/// Their own pay only: never the brand's price, the platform's fee or another creator.
pub async fn list(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<Value>, ApiError> {
    // shortcut: all offers in one list; add pages when one creator has some hundreds.
    Ok(sqlx::query_scalar(
        "SELECT jsonb_build_object('id', x.id, 'campaign', c.name, 'brand', b.name, 'product', c.intent->>'product',
                'platform', c.intent->>'platform', 'status', x.status, 'demo', c.demo,
                'open', c.status NOT IN ('paused', 'closed', 'cancelled') AND cr.status = 'active',
                'offer_expires_at', x.offer_expires_at, 'post_url', x.post_url, 'published_at', x.published_at,
                'pay_minor', k.pay, 'window_days', k.days,
                'brief', CASE WHEN x.status NOT IN ('declined', 'expired', 'dropped') THEN f.body END,
                'draft', (SELECT d.body FROM campaign_drafts d WHERE d.campaign_creator_id = x.id ORDER BY d.version DESC LIMIT 1),
                'note', CASE WHEN x.status IN ('changes_requested', 'failed_verification') THEN
                          (SELECT e.reason FROM campaign_events e WHERE e.campaign_creator_id = x.id ORDER BY e.id DESC LIMIT 1) END)
           FROM creators cr
           JOIN campaign_creators x ON x.creator_id = cr.id
           JOIN campaigns c ON c.id = x.campaign_id
           JOIN brands b ON b.id = c.brand_id
           JOIN LATERAL (SELECT (d.body->>'unit_price_minor')::bigint * (d.body->>'creator_share_percent')::bigint / 100 AS pay,
                                (d.body->>'window_days')::int AS days
                           FROM campaign_documents d WHERE d.campaign_id = c.id AND d.kind = 'contract' AND d.approved_at IS NOT NULL
                          ORDER BY d.version DESC LIMIT 1) k ON true
           LEFT JOIN LATERAL (SELECT d.body FROM campaign_documents d
                               WHERE d.campaign_id = c.id AND d.kind = 'brief' AND d.approved_at IS NOT NULL
                               ORDER BY d.version DESC LIMIT 1) f ON true
          WHERE cr.user_id = $1 AND x.status NOT IN ('shortlisted', 'removed')
            AND NOT module_is_off(c.workspace_id, 'campaigns') AND NOT module_is_off(c.workspace_id, 'directory')
          ORDER BY x.updated_at DESC, x.id",
    )
    .bind(ctx.user_id)
    .fetch_all(pool)
    .await?)
}

pub async fn step(pool: &PgPool, ctx: &AuthCtx, id: Uuid, s: OwnStep) -> Result<(), ApiError> {
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT x.workspace_id, cr.status FROM campaign_creators x JOIN creators cr ON cr.id = x.creator_id
          WHERE x.id=$1 AND cr.user_id=$2 AND x.status NOT IN ('shortlisted', 'removed')",
    )
    .bind(id)
    .bind(ctx.user_id)
    .fetch_optional(pool)
    .await?;
    let (workspace_id, status) = row.ok_or_else(ApiError::not_found)?;
    modules::require(pool, workspace_id, &["campaigns"]).await?;
    if status != "active" {
        return Err(ApiError::conflict(
            "profile_paused",
            "your profile is paused; ask the team you work with",
        ));
    }
    let s = match s {
        OwnStep::Answer { accepted } => Step::Answer {
            accepted,
            note: "Answered by the creator".into(),
        },
        OwnStep::Draft { caption, media_url } => Step::Draft { caption, media_url },
        OwnStep::Published { url } => Step::Published { url },
    };
    // The weakest role: `act` needs the workspace and the person, and nothing may be granted on the way.
    let there = AuthCtx {
        workspace_id,
        user_id: ctx.user_id,
        role: Role::Viewer,
    };
    campaigns::act(pool, &there, id, s).await
}

/// A link that connects one creator to whoever opens it. Shown once; an earlier unused one stops working.
pub async fn invite(pool: &PgPool, ctx: &AuthCtx, creator: Uuid) -> Result<Value, ApiError> {
    team::require_duty(pool, ctx, team::CREATOR_OPS).await?;
    let mut tx = pool.begin().await?;
    let row: Option<(String, bool, bool)> = sqlx::query_as(
        "SELECT status, demo, user_id IS NOT NULL FROM creators WHERE workspace_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(ctx.workspace_id)
    .bind(creator)
    .fetch_optional(&mut *tx)
    .await?;
    let (status, demo, connected) = row.ok_or_else(ApiError::not_found)?;
    if connected {
        return Err(ApiError::conflict(
            "already_connected",
            "this creator has a login already; take it away first",
        ));
    }
    // Campaigns take DEMO creators only (ADR 0023); real ones wait for the owner's consent text.
    if !demo || status != "active" {
        return Err(ApiError::conflict(
            "creator_not_ready",
            "only a DEMO creator who is ready for campaigns can get a login for now",
        ));
    }
    sqlx::query("DELETE FROM invitations WHERE creator_id=$1 AND accepted_at IS NULL")
        .bind(creator)
        .execute(&mut *tx)
        .await?;
    let token = team::new_token();
    let expires_at: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO invitations (id, workspace_id, token_sha256, creator_id, note, created_by, expires_at)
         VALUES ($1,$2,$3,$4,'Creator login',$5, now() + make_interval(days => $6)) RETURNING expires_at",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(sha256_hex(&token))
    .bind(creator)
    .bind(ctx.user_id)
    .bind(team::INVITE_DAYS)
    .fetch_one(&mut *tx)
    .await?;
    directory::audit(&mut *tx, ctx, "creator.login_invited", creator, json!({})).await?;
    tx.commit().await?;
    Ok(json!({"token": token, "expires_at": expires_at}))
}

/// Takes the login away, and any link that was not used yet. The work and the money lines stay.
pub async fn disconnect(pool: &PgPool, ctx: &AuthCtx, creator: Uuid) -> Result<(), ApiError> {
    team::require_duty(pool, ctx, team::CREATOR_OPS).await?;
    let mut tx = pool.begin().await?;
    let done = sqlx::query(
        "UPDATE creators SET user_id=NULL, updated_at=now() WHERE workspace_id=$1 AND id=$2",
    )
    .bind(ctx.workspace_id)
    .bind(creator)
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    sqlx::query("DELETE FROM invitations WHERE creator_id=$1 AND accepted_at IS NULL")
        .bind(creator)
        .execute(&mut *tx)
        .await?;
    directory::audit(&mut *tx, ctx, "creator.login_removed", creator, json!({})).await?;
    tx.commit().await?;
    Ok(())
}
