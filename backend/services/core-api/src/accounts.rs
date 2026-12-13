//! Signed-in people (ADR 0018). Neon Auth (Better Auth) owns accounts and sessions; this
//! module checks its session cookie, gives a new account its own workspace, and lets a person
//! connect or switch workspaces. Roles and tenancy stay in this database.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::{header, HeaderMap, Method};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::sha256_hex;
use crate::error::ApiError;
use crate::AppState;

/// Set by Neon Auth, and passed through our own origin by the web proxy.
pub const SESSION_COOKIE: &str = "__Secure-neon-auth.session_token";

/// shortcut: a checked session is trusted for this long, so a revoked one can last up to 15
/// seconds more here; check every request if that ever matters more than the round trip to Neon.
const TRUST_FOR: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub auth_user_id: Uuid,
    pub email: String,
    pub name: String,
}

#[derive(Default)]
pub struct SessionCache(Mutex<HashMap<String, (Instant, Person)>>);

impl SessionCache {
    fn get(&self, key: &str) -> Option<Person> {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.get(key)
            .filter(|(at, _)| at.elapsed() < TRUST_FOR)
            .map(|(_, p)| p.clone())
    }
    fn put(&self, key: String, p: Person) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, (at, _)| at.elapsed() < TRUST_FOR);
        map.insert(key, (Instant::now(), p));
    }
}

/// The session token from the cookie header. The cookie holds `token.signature`, URL-encoded;
/// the token alone is the 32-character secret that Neon Auth stores.
fn session_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == SESSION_COOKIE)
        .and_then(|(_, v)| v.split(['.', '%']).next())
        .filter(|t| t.len() >= 16 && t.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(str::to_string)
}

/// Who the session cookie belongs to. None when there is no live session.
///
/// A browser sends the cookie on requests that other sites start, so a change is refused
/// unless it comes from one of our own pages.
pub async fn person(
    st: &AppState,
    method: &Method,
    headers: &HeaderMap,
) -> Result<Option<Person>, ApiError> {
    let (Some(pool), Some(token)) = (&st.auth_pool, session_token(headers)) else {
        return Ok(None);
    };
    if !matches!(*method, Method::GET | Method::HEAD) {
        let origin = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok());
        if !origin.is_some_and(|o| st.cfg.trusted_origins.iter().any(|t| t == o)) {
            return Err(ApiError::new(
                axum::http::StatusCode::FORBIDDEN,
                "bad_origin",
                "this request did not come from a trusted page",
            ));
        }
    }
    let key = sha256_hex(&token);
    if let Some(p) = st.sessions.get(&key) {
        return Ok(Some(p));
    }
    let mut tries = 3;
    let row: Option<(Uuid, String, String)> = loop {
        let found = sqlx::query_as(
            r#"SELECT u.id, u.email, u.name
                 FROM neon_auth.session s JOIN neon_auth."user" u ON u.id = s."userId"
                WHERE s.token = $1 AND s."expiresAt" > now()
                  AND NOT (COALESCE(u.banned, false) AND COALESCE(u."banExpires" > now(), true))"#,
        )
        .bind(&token)
        .fetch_optional(pool)
        .await;
        match found {
            Ok(row) => break row,
            // Name lookups and new connections over the internet fail now and then.
            Err(sqlx::Error::Io(_)) if tries > 1 => {
                tries -= 1;
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            Err(e) => {
                tracing::error!(error = %e, "sign-in service not reachable");
                return Err(ApiError::new(
                    axum::http::StatusCode::SERVICE_UNAVAILABLE,
                    "auth_unavailable",
                    "sign-in could not be checked; try again in a moment",
                )
                .retry_after(5));
            }
        }
    };
    let Some((auth_user_id, email, name)) = row else {
        return Ok(None);
    };
    let p = Person {
        auth_user_id,
        email,
        name,
    };
    st.sessions.put(key, p.clone());
    Ok(Some(p))
}

/// The user, workspace, role and request allowance for a signed-in person, creating their
/// user and an empty workspace the first time they arrive.
pub async fn membership(
    pool: &PgPool,
    p: &Person,
) -> Result<Option<(Uuid, Uuid, String, i32)>, sqlx::Error> {
    if let Some(m) = active(pool, p.auth_user_id).await? {
        return Ok(Some(m));
    }
    provision(pool, p).await?;
    active(pool, p.auth_user_id).await
}

async fn active(
    pool: &PgPool,
    auth_user_id: Uuid,
) -> Result<Option<(Uuid, Uuid, String, i32)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT m.workspace_id, m.user_id, m.role, w.api_requests_per_minute
           FROM auth_identities i
           JOIN memberships m ON m.user_id = i.user_id
           JOIN workspaces w ON w.id = m.workspace_id
          WHERE i.auth_user_id = $1
          ORDER BY (m.workspace_id = i.active_workspace_id) DESC NULLS LAST, m.created_at
          LIMIT 1",
    )
    .bind(auth_user_id)
    .fetch_optional(pool)
    .await
}

async fn provision(pool: &PgPool, p: &Person) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    // The first page load sends several requests at once; only one may create the workspace.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(p.auth_user_id.to_string())
        .execute(&mut *tx)
        .await?;
    let known: Option<(Uuid,)> =
        sqlx::query_as("SELECT user_id FROM auth_identities WHERE auth_user_id=$1")
            .bind(p.auth_user_id)
            .fetch_optional(&mut *tx)
            .await?;
    if known.is_some() {
        return Ok(()); // no membership left: access was removed, so nothing is handed back
    }
    let (user, ws) = (Uuid::new_v4(), Uuid::new_v4());
    let name = match p.name.trim() {
        "" => "My",
        n => n,
    };
    // An address already on file belongs to a user nobody proved to be this person.
    sqlx::query(
        "INSERT INTO users (id, email, display_name)
         SELECT $1, CASE WHEN EXISTS (SELECT 1 FROM users WHERE email=$2) THEN $3 ELSE $2 END, $4",
    )
    .bind(user)
    .bind(&p.email)
    .bind(format!("{user}@users.local"))
    .bind(name)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO workspaces (id, name) VALUES ($1,$2)")
        .bind(ws)
        .bind(format!("{name} workspace"))
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO memberships (workspace_id, user_id, role) VALUES ($1,$2,'owner')")
        .bind(ws)
        .bind(user)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO auth_identities (auth_user_id, user_id, active_workspace_id) VALUES ($1,$2,$3)",
    )
    .bind(p.auth_user_id)
    .bind(user)
    .bind(ws)
    .execute(&mut *tx)
    .await?;
    crate::agents::seed_defaults(&mut tx, ws).await?;
    audit(&mut tx, ws, user, "account.created").await?;
    tx.commit().await
}

async fn audit(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ws: Uuid,
    user: Uuid,
    action: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,'workspace',$2,$5)",
    )
    .bind(Uuid::new_v4())
    .bind(ws)
    .bind(format!("user:{user}"))
    .bind(action)
    .bind(json!({}))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(serde::Serialize, sqlx::FromRow)]
pub struct Workspace {
    pub id: Uuid,
    pub name: String,
    pub role: String,
}

pub async fn workspaces(pool: &PgPool, user_id: Uuid) -> Result<Vec<Workspace>, ApiError> {
    Ok(sqlx::query_as(
        "SELECT w.id, w.name, m.role FROM memberships m JOIN workspaces w ON w.id=m.workspace_id
          WHERE m.user_id=$1 ORDER BY m.created_at",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?)
}

/// Join the workspace an API token belongs to, with that token's role. Holding the token is the
/// proof; an email address never is.
pub async fn claim(pool: &PgPool, user_id: Uuid, token: &str) -> Result<Uuid, ApiError> {
    let mut tx = pool.begin().await?;
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT t.workspace_id, m.role FROM api_tokens t
           JOIN memberships m ON m.workspace_id=t.workspace_id AND m.user_id=t.user_id
          WHERE t.token_sha256=$1 AND t.revoked_at IS NULL",
    )
    .bind(sha256_hex(token.trim()))
    .fetch_optional(&mut *tx)
    .await?;
    let (ws, role) =
        row.ok_or_else(|| ApiError::bad_request("that API token is not valid here"))?;
    sqlx::query(
        "INSERT INTO memberships (workspace_id, user_id, role) VALUES ($1,$2,$3)
         ON CONFLICT DO NOTHING",
    )
    .bind(ws)
    .bind(user_id)
    .bind(role)
    .execute(&mut *tx)
    .await?;
    set_active(&mut *tx, user_id, ws).await?;
    audit(&mut tx, ws, user_id, "workspace.claimed").await?;
    tx.commit().await?;
    Ok(ws)
}

pub async fn activate(pool: &PgPool, user_id: Uuid, ws: Uuid) -> Result<(), ApiError> {
    if set_active(pool, user_id, ws).await? {
        Ok(())
    } else {
        Err(ApiError::not_found())
    }
}

/// "I am a…" from the sign-up page.
pub async fn account_type(pool: &PgPool, user_id: Uuid) -> Result<Option<String>, ApiError> {
    let row: Option<(Option<String>,)> =
        sqlx::query_as("SELECT account_type FROM auth_identities WHERE user_id=$1")
            .bind(user_id)
            .fetch_optional(pool)
            .await?;
    Ok(row.and_then(|r| r.0))
}

pub async fn set_account_type(pool: &PgPool, user_id: Uuid, kind: &str) -> Result<(), ApiError> {
    // The same list as the CHECK on the column.
    if !["creator", "business", "agency", "freelancer", "local"].contains(&kind) {
        return Err(ApiError::bad_request("unknown account type"));
    }
    sqlx::query("UPDATE auth_identities SET account_type=$2 WHERE user_id=$1")
        .bind(user_id)
        .bind(kind)
        .execute(pool)
        .await?;
    Ok(())
}

pub(crate) async fn set_active<'e>(
    db: impl sqlx::PgExecutor<'e>,
    user_id: Uuid,
    ws: Uuid,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "UPDATE auth_identities SET active_workspace_id=$2 WHERE user_id=$1
            AND EXISTS (SELECT 1 FROM memberships WHERE user_id=$1 AND workspace_id=$2)",
    )
    .bind(user_id)
    .bind(ws)
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_read_out_of_the_signed_cookie() {
        let read = |c: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::COOKIE, c.parse().unwrap());
            session_token(&h)
        };
        let t = "AbCdEfGh12345678AbCdEfGh12345678";
        assert_eq!(
            read(&format!("a=b; {SESSION_COOKIE}={t}.sig%2Bx%3D")).as_deref(),
            Some(t)
        );
        assert_eq!(read(&format!("{SESSION_COOKIE}=")), None);
        assert_eq!(read(&format!("{SESSION_COOKIE}=short.sig")), None);
        assert_eq!(read(&format!("x{SESSION_COOKIE}={t}.sig")), None);
    }
}
