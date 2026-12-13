//! Workspace-scoped auth for the public API (API token or sign-in cookie) and a separate shared-secret
//! auth for internal worker endpoints.

use axum::extract::{FromRef, FromRequestParts, OriginalUri};
use axum::http::request::Parts;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::ApiError;
use crate::{accounts, modules, AppState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Owner,
    Editor,
    Viewer,
}

impl Role {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "owner" => Some(Role::Owner),
            "editor" => Some(Role::Editor),
            "viewer" => Some(Role::Viewer),
            _ => None,
        }
    }
    pub fn can_write(self) -> bool {
        matches!(self, Role::Owner | Role::Editor)
    }
}

#[derive(Clone, Debug)]
pub struct AuthCtx {
    pub workspace_id: Uuid,
    pub user_id: Uuid,
    pub role: Role,
}

impl AuthCtx {
    pub fn require_write(&self) -> Result<(), ApiError> {
        if self.role.can_write() {
            Ok(())
        } else {
            Err(ApiError::forbidden())
        }
    }

    /// Changes to what agents may do are owner-only (ADR 0002).
    pub fn require_owner(&self) -> Result<(), ApiError> {
        if self.role == Role::Owner {
            Ok(())
        } else {
            Err(ApiError::forbidden())
        }
    }
}

pub fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// Constant-time comparison of two secrets.
pub fn secrets_equal(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn bearer(parts: &Parts) -> Option<&str> {
    parts
        .headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

impl<S> FromRequestParts<S> for AuthCtx
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let st = AppState::from_ref(state);
        // An API token wins over a cookie, so a script's identity never depends on the browser.
        let row = match bearer(parts) {
            Some(token) => {
                sqlx::query_as(
                    "SELECT t.workspace_id, t.user_id, m.role, w.api_requests_per_minute
               FROM api_tokens t
               JOIN memberships m ON m.workspace_id = t.workspace_id AND m.user_id = t.user_id
               JOIN workspaces w ON w.id = t.workspace_id
              WHERE t.token_sha256 = $1 AND t.revoked_at IS NULL",
                )
                .bind(sha256_hex(token))
                .fetch_optional(&st.pool)
                .await?
            }
            None => match accounts::person(&st, &parts.method, &parts.headers).await? {
                Some(p) => accounts::membership(&st.pool, &p).await?,
                None => None,
            },
        };
        let (workspace_id, user_id, role, per_minute): (Uuid, Uuid, String, i32) =
            row.ok_or_else(ApiError::unauthorized)?;
        let role = Role::parse(&role).ok_or_else(ApiError::unauthorized)?;
        st.limiter
            .check(workspace_id, per_minute.max(1) as u32)
            .map_err(|wait| {
                ApiError::new(
                    axum::http::StatusCode::TOO_MANY_REQUESTS,
                    "rate_limited",
                    format!("this workspace's limit is {per_minute} requests a minute"),
                )
                .retry_after(wait)
            })?;
        // The router strips "/api/v1" from parts.uri; the original keeps the whole path.
        let path = match parts.extensions.get::<OriginalUri>() {
            Some(u) => u.path(),
            None => parts.uri.path(),
        };
        modules::require_on(&st.pool, workspace_id, path).await?;
        Ok(AuthCtx {
            workspace_id,
            user_id,
            role,
        })
    }
}

/// Marker extractor: request carries the internal worker token.
pub struct WorkerAuth;

impl<S> FromRequestParts<S> for WorkerAuth
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let st = AppState::from_ref(state);
        match bearer(parts) {
            Some(t) if secrets_equal(t, &st.cfg.internal_worker_token) => Ok(WorkerAuth),
            _ => Err(ApiError::unauthorized()),
        }
    }
}

/// Marker extractor: request carries the ops token (global emergency stop).
/// Refused when no OPS_TOKEN is configured.
pub struct OpsAuth;

impl<S> FromRequestParts<S> for OpsAuth
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let st = AppState::from_ref(state);
        match (bearer(parts), st.cfg.ops_token.as_deref()) {
            (Some(t), Some(ops)) if secrets_equal(t, ops) => Ok(OpsAuth),
            _ => Err(ApiError::unauthorized()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_compare() {
        assert!(secrets_equal("abc", "abc"));
        assert!(!secrets_equal("abc", "abd"));
        assert!(!secrets_equal("abc", "abcd"));
        assert!(!secrets_equal("", "a"));
    }

    #[test]
    fn roles() {
        assert!(Role::Owner.can_write());
        assert!(Role::Editor.can_write());
        assert!(!Role::Viewer.can_write());
        assert_eq!(Role::parse("admin"), None);
    }

    #[test]
    fn token_hash_is_stable_hex() {
        let h = sha256_hex("token");
        assert_eq!(h.len(), 64);
        assert_eq!(h, sha256_hex("token"));
    }
}

/// Per-workspace API request allowance (ADR 0010): a one-minute window that
/// starts at the workspace's first request.
/// shortcut: counts live in this process, so N API instances allow N times the rate;
/// move them to Postgres or Redis before running more than one instance.
#[derive(Default)]
pub struct RateLimiter {
    windows: std::sync::Mutex<std::collections::HashMap<Uuid, (std::time::Instant, u32)>>,
}

impl RateLimiter {
    /// Counts one request; `Err(seconds)` until the window resets when over.
    pub fn check(&self, key: Uuid, per_minute: u32) -> Result<(), u64> {
        let now = std::time::Instant::now();
        let mut windows = self.windows.lock().unwrap_or_else(|e| e.into_inner());
        let w = windows.entry(key).or_insert((now, 0));
        let age = now.duration_since(w.0).as_secs();
        if age >= 60 {
            *w = (now, 0);
        }
        if w.1 >= per_minute {
            return Err((60 - age.min(59)).max(1));
        }
        w.1 += 1;
        Ok(())
    }
}
