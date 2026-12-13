//! Optivon AIx slice S1: who works in a workspace. Owners invite people with a one-time link and
//! set each person's role and duties. A duty opens one sensitive area to someone who is not an owner.

use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::{sha256_hex, AuthCtx, Role};
use crate::error::ApiError;

pub const CREATOR_OPS: &str = "creator_ops";
/// Each duty is a role of the Optivon AIx spec and opens that role's dashboard (dashboards.rs).
const DUTIES: [&str; 7] = [
    "creator",
    "brand",
    CREATOR_OPS,
    "brand_growth",
    "marketer",
    "fde",
    "devops",
];
pub(crate) const INVITE_DAYS: i32 = 7;

/// Owners may do everything; others need to be able to write and to hold this duty.
pub async fn require_duty(pool: &PgPool, ctx: &AuthCtx, duty: &str) -> Result<(), ApiError> {
    if ctx.role == Role::Owner {
        return Ok(());
    }
    ctx.require_write()?;
    if duties(pool, ctx).await?.iter().any(|d| d == duty) {
        return Ok(());
    }
    Err(ApiError::new(
        StatusCode::FORBIDDEN,
        "duty_required",
        "a workspace owner has to give you this duty on the Team page",
    ))
}

pub async fn duties(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<String>, ApiError> {
    let row: Option<(Vec<String>,)> =
        sqlx::query_as("SELECT duties FROM memberships WHERE workspace_id=$1 AND user_id=$2")
            .bind(ctx.workspace_id)
            .bind(ctx.user_id)
            .fetch_optional(pool)
            .await?;
    Ok(row.map(|r| r.0).unwrap_or_default())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    pub role: String,
    #[serde(default)]
    pub duties: Vec<String>,
}

impl Access {
    fn check(&self) -> Result<(), ApiError> {
        if !["owner", "editor", "viewer"].contains(&self.role.as_str()) {
            return Err(ApiError::bad_request(
                "role must be owner, editor or viewer",
            ));
        }
        if self.duties.iter().any(|d| !DUTIES.contains(&d.as_str())) {
            return Err(ApiError::bad_request("unknown duty"));
        }
        if self.role == "viewer" && self.duties.iter().any(|d| d == CREATOR_OPS) {
            return Err(ApiError::bad_request(
                "a viewer changes nothing, so a viewer cannot do Creator Ops",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invite {
    /// Who this is for, so the owner can tell invitations apart.
    pub note: String,
    pub role: String,
    #[serde(default)]
    pub duties: Vec<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct Member {
    user_id: Uuid,
    name: String,
    email: Option<String>,
    role: String,
    duties: Vec<String>,
    created_at: DateTime<Utc>,
}

#[derive(Serialize, sqlx::FromRow)]
struct Pending {
    id: Uuid,
    note: String,
    role: String,
    duties: Vec<String>,
    expires_at: DateTime<Utc>,
}

pub async fn list(pool: &PgPool, ctx: &AuthCtx) -> Result<Value, ApiError> {
    // Addresses under users.local are made up by this app, so they are not shown.
    let members: Vec<Member> = sqlx::query_as(
        "SELECT m.user_id, u.display_name AS name, NULLIF(u.email, u.id::text || '@users.local') AS email,
                m.role, m.duties, m.created_at
           FROM memberships m JOIN users u ON u.id = m.user_id
          WHERE m.workspace_id=$1 ORDER BY m.created_at, m.user_id",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let invitations: Vec<Pending> = if ctx.role == Role::Owner {
        sqlx::query_as(&format!(
            "SELECT id, note, role, duties, expires_at FROM invitations i
              WHERE workspace_id=$1 AND accepted_at IS NULL AND expires_at > now() AND creator_id IS NULL
                AND {MAKER_MAY} ORDER BY created_at DESC"
        ))
        .bind(ctx.workspace_id)
        .fetch_all(pool)
        .await?
    } else {
        vec![]
    };
    Ok(json!({"members": members, "invitations": invitations}))
}

async fn audit(
    db: impl sqlx::PgExecutor<'_>,
    ws: Uuid,
    user: Uuid,
    action: &str,
    id: Uuid,
    metadata: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,'member',$5,$6)",
    )
    .bind(Uuid::new_v4())
    .bind(ws)
    .bind(format!("user:{user}"))
    .bind(action)
    .bind(id)
    .bind(metadata)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// The token is returned once and only its hash is kept.
pub async fn invite(pool: &PgPool, ctx: &AuthCtx, r: Invite) -> Result<Value, ApiError> {
    ctx.require_owner()?;
    let access = Access {
        role: r.role,
        duties: r.duties,
    };
    access.check()?;
    let note = r.note.trim();
    if !(1..=80).contains(&note.chars().count()) || note.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "say who this is for, in 1 to 80 characters",
        ));
    }
    let (id, token) = (Uuid::new_v4(), new_token());
    let mut tx = pool.begin().await?;
    let (expires_at,): (DateTime<Utc>,) = sqlx::query_as(
        "INSERT INTO invitations (id, workspace_id, token_sha256, role, duties, note, created_by, expires_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7, now() + make_interval(days => $8)) RETURNING expires_at",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(sha256_hex(&token))
    .bind(&access.role)
    .bind(&access.duties)
    .bind(note)
    .bind(ctx.user_id)
    .bind(INVITE_DAYS)
    .fetch_one(&mut *tx)
    .await?;
    audit(
        &mut *tx,
        ctx.workspace_id,
        ctx.user_id,
        "member.invited",
        id,
        json!({"role": access.role, "duties": access.duties}),
    )
    .await?;
    tx.commit().await?;
    Ok(json!({"id": id, "token": token, "expires_at": expires_at}))
}

pub async fn withdraw(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<(), ApiError> {
    ctx.require_owner()?;
    let done = sqlx::query(
        "DELETE FROM invitations WHERE id=$1 AND workspace_id=$2 AND accepted_at IS NULL",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .execute(pool)
    .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    audit(
        pool,
        ctx.workspace_id,
        ctx.user_id,
        "member.invitation_withdrawn",
        id,
        json!({}),
    )
    .await?;
    Ok(())
}

fn bad_link() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "invitation_invalid",
        "this invitation was used, withdrawn or has expired; ask for a new one",
    )
}

/// A link is worth no more than the person who made it is today: once they leave or lose the right to
/// invite, their unused links stop working.
const MAKER_MAY: &str = "EXISTS (SELECT 1 FROM memberships m
      WHERE m.workspace_id = i.workspace_id AND m.user_id = i.created_by
        AND (m.role = 'owner' OR (i.creator_id IS NOT NULL AND m.role = 'editor' AND 'creator_ops' = ANY(m.duties))))";

/// What an invitation offers, shown before the person accepts it.
pub async fn look(pool: &PgPool, token: &str) -> Result<Value, ApiError> {
    type Offered = (String, Option<String>, Vec<String>, Option<String>);
    let row: Option<Offered> = sqlx::query_as(&format!(
        "SELECT w.name, i.role, i.duties, c.display_name
           FROM invitations i JOIN workspaces w ON w.id = i.workspace_id LEFT JOIN creators c ON c.id = i.creator_id
          WHERE i.token_sha256=$1 AND i.accepted_at IS NULL AND i.expires_at > now() AND {MAKER_MAY}"
    ))
    .bind(sha256_hex(token.trim()))
    .fetch_optional(pool)
    .await?;
    let (workspace, role, duties, creator) = row.ok_or_else(bad_link)?;
    Ok(json!({"workspace": workspace, "role": role, "duties": duties, "creator": creator}))
}

/// Holding the link is the proof. It works once. Someone already inside keeps the access they have.
pub async fn join(pool: &PgPool, user_id: Uuid, token: &str) -> Result<Uuid, ApiError> {
    let mut tx = pool.begin().await?;
    // Removing a member locks this row too, so a link cannot slip through while its maker is being removed.
    sqlx::query(
        "SELECT 1 FROM workspaces w JOIN invitations i ON i.workspace_id = w.id
          WHERE i.token_sha256=$1 FOR SHARE OF w",
    )
    .bind(sha256_hex(token.trim()))
    .execute(&mut *tx)
    .await?;
    type Accepted = (Uuid, Uuid, Option<String>, Vec<String>, Option<Uuid>);
    let row: Option<Accepted> = sqlx::query_as(&format!(
        "UPDATE invitations i SET accepted_at=now(), accepted_by=$2
          WHERE token_sha256=$1 AND accepted_at IS NULL AND expires_at > now() AND {MAKER_MAY}
          RETURNING id, workspace_id, role, duties, creator_id"
    ))
    .bind(sha256_hex(token.trim()))
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (id, ws, role, duties, creator) = row.ok_or_else(bad_link)?;
    if let Some(creator) = creator {
        // Not a membership: a member can read the whole workspace (ADR 0028).
        let linked = sqlx::query(
            "UPDATE creators SET user_id=$3, updated_at=now()
              WHERE workspace_id=$1 AND id=$2 AND user_id IS NULL AND status = 'active'
                AND NOT EXISTS (SELECT 1 FROM creators o WHERE o.workspace_id=$1 AND o.user_id=$3)",
        )
        .bind(ws)
        .bind(creator)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        if linked.rows_affected() == 0 {
            return Err(ApiError::conflict(
                "already_connected",
                "this profile, or your account, is already connected here; the invitation is still unused",
            ));
        }
        audit(
            &mut *tx,
            ws,
            user_id,
            "creator.login_connected",
            creator,
            json!({}),
        )
        .await?;
        tx.commit().await?;
        return Ok(ws);
    }
    let added = sqlx::query(
        "INSERT INTO memberships (workspace_id, user_id, role, duties) VALUES ($1,$2,$3,$4)
         ON CONFLICT DO NOTHING",
    )
    .bind(ws)
    .bind(user_id)
    .bind(&role)
    .bind(&duties)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if added == 0 {
        return Err(ApiError::conflict(
            "already_member",
            "you are already in this workspace; the invitation is still unused",
        ));
    }
    crate::accounts::set_active(&mut *tx, user_id, ws).await?;
    audit(
        &mut *tx,
        ws,
        user_id,
        "member.joined",
        id,
        json!({"role": role, "duties": duties}),
    )
    .await?;
    tx.commit().await?;
    Ok(ws)
}

/// Change (`Some`) or remove (`None`) a member. A workspace always keeps one owner.
pub async fn set_member(
    pool: &PgPool,
    ctx: &AuthCtx,
    user_id: Uuid,
    access: Option<Access>,
) -> Result<(), ApiError> {
    ctx.require_owner()?;
    if let Some(a) = &access {
        a.check()?;
    }
    let mut tx = pool.begin().await?;
    // Two owners removing each other at the same moment must not leave the workspace without one.
    sqlx::query("SELECT 1 FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(ctx.workspace_id)
        .execute(&mut *tx)
        .await?;
    let members: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT user_id, role FROM memberships WHERE workspace_id=$1")
            .bind(ctx.workspace_id)
            .fetch_all(&mut *tx)
            .await?;
    if !members
        .iter()
        .any(|(u, r)| *u == ctx.user_id && r == "owner")
    {
        return Err(ApiError::forbidden()); // lost the role while waiting
    }
    if !members.iter().any(|(u, _)| *u == user_id) {
        return Err(ApiError::not_found());
    }
    let stays_owner = access.as_ref().is_some_and(|a| a.role == "owner");
    if !stays_owner && !members.iter().any(|(u, r)| *u != user_id && r == "owner") {
        return Err(ApiError::conflict(
            "last_owner",
            "a workspace needs an owner; make someone else an owner first",
        ));
    }
    match &access {
        Some(a) => {
            sqlx::query(
                "UPDATE memberships SET role=$3, duties=$4 WHERE workspace_id=$1 AND user_id=$2",
            )
            .bind(ctx.workspace_id)
            .bind(user_id)
            .bind(&a.role)
            .bind(&a.duties)
            .execute(&mut *tx)
            .await?;
            audit(
                &mut *tx,
                ctx.workspace_id,
                ctx.user_id,
                "member.changed",
                user_id,
                json!({"role": a.role, "duties": a.duties}),
            )
            .await?;
        }
        None => {
            sqlx::query("DELETE FROM memberships WHERE workspace_id=$1 AND user_id=$2")
                .bind(ctx.workspace_id)
                .bind(user_id)
                .execute(&mut *tx)
                .await?;
            audit(
                &mut *tx,
                ctx.workspace_id,
                ctx.user_id,
                "member.removed",
                user_id,
                json!({}),
            )
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}
