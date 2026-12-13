//! ADR 0025: payment links, in test mode only. Rust owns the state; the AI worker talks to the providers.
//! Nothing else waits for a payment: without keys every other part works the same.

use axum::http::{HeaderMap, StatusCode};
use base64::prelude::{Engine, BASE64_STANDARD};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::config::Config;
use crate::error::ApiError;
use crate::governance;

const LEASE_SECONDS: f64 = 120.0;
/// About five minutes of trying before a link that can not be made is given up.
const MAX_ATTEMPTS: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keys {
    Missing,
    /// Live keys are refused until the owner approves real payments.
    Live,
    Test,
}

impl Keys {
    fn word(self) -> &'static str {
        match self {
            Keys::Missing => "missing",
            Keys::Live => "live_refused",
            Keys::Test => "test",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Providers {
    pub razorpay: Keys,
    pub cashfree: Keys,
    /// They check the providers' messages. Without one those messages are refused and only polling works.
    pub razorpay_webhook_secret: Option<String>,
    pub cashfree_secret: Option<String>,
}

impl Providers {
    pub fn from(env: impl Fn(&str) -> Option<String>) -> Self {
        let get = |k: &str| {
            env(k)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let cashfree_secret = get("CASHFREE_SECRET_KEY");
        Self {
            razorpay: match (get("RAZORPAY_KEY_ID"), get("RAZORPAY_KEY_SECRET")) {
                (Some(id), Some(_)) if id.starts_with("rzp_test_") => Keys::Test,
                (Some(_), Some(_)) => Keys::Live,
                _ => Keys::Missing,
            },
            cashfree: match (get("CASHFREE_APP_ID"), &cashfree_secret) {
                (Some(_), Some(s)) if s.contains("_prod_") => Keys::Live,
                (Some(_), Some(_)) => Keys::Test,
                _ => Keys::Missing,
            },
            razorpay_webhook_secret: get("RAZORPAY_WEBHOOK_SECRET"),
            cashfree_secret,
        }
    }

    fn connected(&self) -> bool {
        self.razorpay == Keys::Test || self.cashfree == Keys::Test
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewPayment {
    purpose: String,
    /// Left out for a campaign: the amount is what its approved plan holds.
    amount_minor: Option<i64>,
    campaign_id: Option<Uuid>,
    payer_phone: Option<String>,
}

/// Ten digits with an optional country code, as both providers take it.
fn phone(v: &str) -> Result<String, ApiError> {
    let v: String = v.chars().filter(|c| !matches!(c, ' ' | '-')).collect();
    let digits = v.strip_prefix('+').unwrap_or(&v);
    if (10..=13).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) {
        Ok(v)
    } else {
        Err(ApiError::bad_request(
            "enter the phone number with 10 digits",
        ))
    }
}

async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    ws: Uuid,
    actor: String,
    action: &str,
    id: Uuid,
    metadata: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,'payment',$5,$6)",
    )
    .bind(Uuid::new_v4())
    .bind(ws)
    .bind(actor)
    .bind(action)
    .bind(id)
    .bind(metadata)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn create(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    p: NewPayment,
) -> Result<Value, ApiError> {
    ctx.require_owner()?;
    if !cfg.payments.connected() {
        return Err(ApiError::conflict(
            "payments_not_connected",
            "no payment provider is connected yet; everything else works without one",
        ));
    }
    let purpose = p.purpose.trim();
    if !(3..=200).contains(&purpose.chars().count()) || purpose.chars().any(char::is_control) {
        return Err(ApiError::bad_request("purpose must be 3 to 200 characters"));
    }
    let phone = match p.payer_phone.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(v) => Some(phone(v)?),
    };
    if phone.is_none() && cfg.payments.razorpay != Keys::Test {
        return Err(ApiError::bad_request(
            "Cashfree needs the payer's phone number",
        ));
    }
    let id = Uuid::new_v4();
    let sealed = match phone {
        None => None,
        Some(v) => Some(
            cfg.vault
                .as_ref()
                .ok_or_else(|| {
                    ApiError::conflict(
                        "no_encryption_key",
                        "a phone number can not be stored until APP_ENCRYPTION_KEY is set",
                    )
                })?
                .seal(id, &v),
        ),
    };
    let mut tx = pool.begin().await?;
    governance::require_not_stopped(&mut *tx, ctx.workspace_id).await?;
    let amount = match (p.campaign_id, p.amount_minor) {
        (None, Some(a)) => a,
        (Some(c), None) => hold(&mut tx, ctx.workspace_id, c).await?,
        _ => {
            return Err(ApiError::bad_request(
                "give an amount or a campaign, not both",
            ))
        }
    };
    if !(100..=50_000_000).contains(&amount) {
        return Err(ApiError::bad_request(
            "the amount must be between ₹1 and ₹5,00,000",
        ));
    }
    let made = sqlx::query(
        "INSERT INTO payments (id, workspace_id, campaign_id, purpose, amount_minor, payer_phone, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(p.campaign_id)
    .bind(purpose)
    .bind(amount)
    .bind(sealed)
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?;
    if made.rows_affected() == 0 {
        return Err(ApiError::conflict(
            "already_exists",
            "this campaign already has a payment",
        ));
    }
    audit(
        &mut tx,
        ctx.workspace_id,
        format!("user:{}", ctx.user_id),
        "payment.created",
        id,
        json!({"amount_minor": amount, "campaign_id": p.campaign_id}),
    )
    .await?;
    tx.commit().await?;
    Ok(json!({"id": id}))
}

/// What the approved plan of a campaign holds. A finished campaign takes no new payment.
async fn hold(
    tx: &mut Transaction<'_, Postgres>,
    ws: Uuid,
    campaign: Uuid,
) -> Result<i64, ApiError> {
    let row: Option<(String, i64)> = sqlx::query_as(
        "SELECT c.status, COALESCE((SELECT sum(l.amount_minor) FROM campaign_ledger l
                                     WHERE l.campaign_id = c.id AND l.kind = 'hold'), 0)::bigint
           FROM campaigns c WHERE c.id=$1 AND c.workspace_id=$2 FOR UPDATE OF c",
    )
    .bind(campaign)
    .bind(ws)
    .fetch_optional(&mut **tx)
    .await?;
    match row {
        None => Err(ApiError::not_found()),
        Some((status, held)) if held > 0 && status != "closed" && status != "cancelled" => Ok(held),
        Some(_) => Err(ApiError::conflict(
            "nothing_held",
            "a campaign can be paid for between the approved plan and its end",
        )),
    }
}

#[derive(serde::Serialize, sqlx::FromRow)]
struct View {
    id: Uuid,
    campaign_id: Option<Uuid>,
    campaign: Option<String>,
    purpose: String,
    amount_minor: i64,
    status: String,
    provider: Option<String>,
    url: Option<String>,
    note: Option<String>,
    created_at: chrono::DateTime<chrono::Utc>,
    paid_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub async fn list(pool: &PgPool, cfg: &Config, ctx: &AuthCtx) -> Result<Value, ApiError> {
    // shortcut: the newest 200 without pages; add pages when a workspace has more.
    let items: Vec<View> = sqlx::query_as(
        "SELECT p.id, p.campaign_id, c.name AS campaign, p.purpose, p.amount_minor, p.status, p.provider,
                CASE WHEN p.status = 'waiting' THEN p.url END AS url, p.note, p.created_at, p.paid_at
           FROM payments p LEFT JOIN campaigns c ON c.id = p.campaign_id
          WHERE p.workspace_id=$1 ORDER BY p.created_at DESC, p.id LIMIT 200",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let campaigns: Vec<(Uuid, String, i64)> = sqlx::query_as(
        "SELECT c.id, c.name, sum(l.amount_minor)::bigint FROM campaigns c
           JOIN campaign_ledger l ON l.campaign_id = c.id AND l.kind = 'hold'
          WHERE c.workspace_id=$1 AND c.status NOT IN ('closed', 'cancelled')
            AND NOT EXISTS (SELECT 1 FROM payments p WHERE p.campaign_id = c.id
                             AND p.status IN ('preparing', 'waiting', 'cancelling', 'paid', 'review'))
          GROUP BY c.id, c.name, c.created_at ORDER BY c.created_at DESC",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let p = &cfg.payments;
    Ok(json!({
        "items": items,
        "campaigns": campaigns.into_iter()
            .map(|(id, name, hold_minor)| json!({"id": id, "name": name, "hold_minor": hold_minor}))
            .collect::<Vec<_>>(),
        "providers": [
            {"id": "razorpay", "name": "Razorpay", "keys": p.razorpay.word(),
             "messages": p.razorpay_webhook_secret.is_some()},
            {"id": "cashfree", "name": "Cashfree", "keys": p.cashfree.word(),
             "messages": p.cashfree_secret.is_some()},
        ],
        "connected": p.connected(),
        "can_change": ctx.require_owner().is_ok(),
    }))
}

async fn missing_or(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    why: &str,
) -> Result<ApiError, ApiError> {
    let there: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM payments WHERE id=$1 AND workspace_id=$2)",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_one(pool)
    .await?;
    Ok(if there {
        ApiError::conflict("illegal_transition", why)
    } else {
        ApiError::not_found()
    })
}

/// Ask the provider again now, instead of at the next planned check.
pub async fn check(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<(), ApiError> {
    ctx.require_write()?;
    let n = sqlx::query(
        "UPDATE payments SET next_check_at=now() WHERE id=$1 AND workspace_id=$2
            AND status IN ('preparing', 'waiting', 'cancelling')",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .execute(pool)
    .await?;
    if n.rows_affected() == 0 {
        return Err(missing_or(pool, ctx, id, "this payment is finished").await?);
    }
    Ok(())
}

/// A link that exists is cancelled at the provider first: somebody may be paying right now.
/// For a payment in review this is a person's decision that it does not count.
pub async fn cancel(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<(), ApiError> {
    ctx.require_owner()?;
    let mut tx = pool.begin().await?;
    let now: Option<String> = sqlx::query_scalar(
        "UPDATE payments SET status = CASE WHEN status = 'waiting' THEN 'cancelling' ELSE 'cancelled' END,
                payer_phone = NULL, attempts = 0, next_check_at = now()
          WHERE id=$1 AND workspace_id=$2
            AND (status IN ('waiting', 'review') OR (status = 'preparing' AND (lease_until IS NULL OR lease_until < now())))
          RETURNING status",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut *tx)
    .await?;
    if now.is_none() {
        let why =
            "this payment can not be cancelled now; if its link is being made, try in a moment";
        return Err(missing_or(pool, ctx, id, why).await?);
    }
    audit(
        &mut tx,
        ctx.workspace_id,
        format!("user:{}", ctx.user_id),
        "payment.cancel_asked",
        id,
        json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

// ---------- the worker's side ----------

#[derive(sqlx::FromRow)]
struct Due {
    id: Uuid,
    status: String,
    purpose: String,
    amount_minor: i64,
    provider: Option<String>,
    link_id: Option<String>,
    payer_phone: Option<Vec<u8>>,
    lease_token: Uuid,
}

/// Payments with something to do at a provider. A stop, or Payments off, holds new links back, never a check:
/// what was paid has to be known.
pub async fn claim(pool: &PgPool, cfg: &Config) -> Result<Value, ApiError> {
    let due: Vec<Due> = sqlx::query_as(
        "WITH due AS (
            SELECT p.id FROM payments p
             WHERE p.status IN ('preparing', 'waiting', 'cancelling') AND p.next_check_at <= now()
               AND (p.lease_until IS NULL OR p.lease_until < now())
               AND (p.status <> 'preparing' OR (NOT module_is_off(p.workspace_id, 'payments')
                    AND NOT (SELECT emergency_stop FROM system_controls WHERE id = 1)
                    AND NOT EXISTS (SELECT 1 FROM workspace_controls w
                                     WHERE w.workspace_id = p.workspace_id AND w.emergency_stop)))
             ORDER BY p.next_check_at LIMIT 10 FOR UPDATE SKIP LOCKED)
         UPDATE payments p SET lease_token = gen_random_uuid(), lease_until = now() + make_interval(secs => $1)
           FROM due WHERE p.id = due.id
         RETURNING p.id, p.status, p.purpose, p.amount_minor, p.provider, p.link_id, p.payer_phone, p.lease_token",
    )
    .bind(LEASE_SECONDS)
    .fetch_all(pool)
    .await?;
    let items: Vec<Value> = due
        .into_iter()
        .map(|d| {
            json!({
                "id": d.id, "lease_token": d.lease_token, "purpose": d.purpose, "amount_minor": d.amount_minor,
                "provider": d.provider, "link_id": d.link_id,
                "todo": match d.status.as_str() { "preparing" => "create", "cancelling" => "cancel", _ => "check" },
                "payer_phone": d.payer_phone.as_deref()
                    .and_then(|s| cfg.vault.as_ref().and_then(|v| v.open(d.id, s))),
            })
        })
        .collect();
    Ok(json!({"items": items}))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    Open,
    Paid,
    Expired,
    Cancelled,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    Link {
        provider: String,
        link_id: String,
        url: String,
        /// Why the first provider was passed over.
        note: Option<String>,
    },
    State {
        state: LinkState,
        paid_minor: i64,
        payment_id: Option<String>,
    },
    /// The provider said no. Asking again gives the same answer.
    Refused { message: String },
    /// No answer, or a fault at their side. Try later.
    Unavailable { message: String },
}

#[derive(Debug, Deserialize)]
pub struct Report {
    lease_token: Uuid,
    #[serde(flatten)]
    outcome: Outcome,
}

#[derive(sqlx::FromRow)]
struct Row {
    workspace_id: Uuid,
    status: String,
    amount_minor: i64,
    provider: Option<String>,
    attempts: i32,
    lease_token: Option<Uuid>,
}

async fn lock(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<Option<Row>, sqlx::Error> {
    sqlx::query_as(
        "SELECT workspace_id, status, amount_minor, provider, attempts, lease_token
           FROM payments WHERE id=$1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
}

fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(300).collect()
}

pub async fn report(pool: &PgPool, id: Uuid, r: Report) -> Result<(), ApiError> {
    let mut tx = pool.begin().await?;
    let row = lock(&mut tx, id).await?.ok_or_else(ApiError::not_found)?;
    if row.lease_token != Some(r.lease_token) {
        return Err(ApiError::conflict(
            "stale_lease",
            "somebody else has this payment now",
        ));
    }
    sqlx::query("UPDATE payments SET lease_token=NULL, lease_until=NULL WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    match r.outcome {
        Outcome::Link {
            provider,
            link_id,
            url,
            note,
        } => {
            // People press this link, so only an https page (or a test server on this machine) is kept.
            if !(url.starts_with("https://") || url.starts_with("http://127.0.0.1:"))
                || !matches!(provider.as_str(), "razorpay" | "cashfree")
                || link_id.is_empty()
            {
                return Err(ApiError::bad_request("not a payment link"));
            }
            // A webhook can be faster than this report; a payment that moved on stays as it is.
            sqlx::query(
                "UPDATE payments SET status='waiting', provider=$2, link_id=$3, url=$4, note=$5, payer_phone=NULL,
                        attempts=0, next_check_at=now() + interval '15 seconds'
                  WHERE id=$1 AND status='preparing'",
            )
            .bind(id)
            .bind(provider)
            .bind(link_id)
            .bind(url)
            .bind(note.as_deref().map(short))
            .execute(&mut *tx)
            .await?;
        }
        Outcome::State {
            state,
            paid_minor,
            payment_id,
        } => {
            let provider = row.provider.clone().unwrap_or_default();
            apply(&mut tx, id, &row, &provider, state, paid_minor, payment_id).await?;
        }
        Outcome::Refused { message } => {
            // A refused check or cancel is asked again: the link may still be open.
            sqlx::query(
                "UPDATE payments SET status = CASE WHEN status = 'preparing' THEN 'failed' ELSE status END,
                        payer_phone = NULL, note=$2, attempts=attempts+1,
                        next_check_at=now() + interval '10 minutes'
                  WHERE id=$1 AND status IN ('preparing', 'waiting', 'cancelling')",
            )
            .bind(id)
            .bind(short(&message))
            .execute(&mut *tx)
            .await?;
        }
        Outcome::Unavailable { message } => {
            let give_up = row.status == "preparing" && row.attempts + 1 >= MAX_ATTEMPTS;
            let wait = 10.0 * f64::from(1u32 << row.attempts.clamp(0, 8));
            sqlx::query(
                "UPDATE payments SET status = CASE WHEN $3 THEN 'failed' ELSE status END,
                        payer_phone = CASE WHEN $3 THEN NULL ELSE payer_phone END,
                        note=$2, attempts=attempts+1, next_check_at=now() + make_interval(secs => $4)
                  WHERE id=$1 AND status IN ('preparing', 'waiting', 'cancelling')",
            )
            .bind(id)
            .bind(short(&message))
            .bind(give_up)
            .bind(wait)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// The one place where a payment becomes paid. Safe to repeat, and in any order.
async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    row: &Row,
    provider: &str,
    state: LinkState,
    paid_minor: i64,
    payment_id: Option<String>,
) -> Result<(), ApiError> {
    if matches!(row.status.as_str(), "paid" | "review") {
        return Ok(());
    }
    // The first provider may have made a link nobody was given; only money on it matters.
    if state != LinkState::Paid && row.provider.as_deref() != Some(provider) {
        return Ok(());
    }
    let open = matches!(row.status.as_str(), "preparing" | "waiting" | "cancelling");
    let (status, note) = match state {
        LinkState::Paid if !open => (
            "review",
            Some(format!("Paid after this payment was {}", row.status)),
        ),
        LinkState::Paid if row.provider.as_deref().is_some_and(|p| p != provider) => (
            "review",
            Some(format!("Paid through another provider: {provider}")),
        ),
        LinkState::Paid if paid_minor != row.amount_minor => (
            "review",
            Some(format!(
                "The provider counts {paid_minor} paise, this payment is {}",
                row.amount_minor
            )),
        ),
        LinkState::Paid => ("paid", None),
        LinkState::Expired if open => ("expired", None),
        LinkState::Cancelled if open => ("cancelled", None),
        LinkState::Open if open => {
            // Ask less often as a link gets older: 20 seconds at first, an hour at most.
            sqlx::query(
                "UPDATE payments SET note = CASE WHEN attempts > 0 THEN NULL ELSE note END, attempts=0,
                        next_check_at = now() + LEAST(GREATEST((now() - created_at) / 10, interval '20 seconds'),
                                                      interval '1 hour') WHERE id=$1",
            )
            .bind(id)
            .execute(&mut **tx)
            .await?;
            return Ok(());
        }
        _ => return Ok(()),
    };
    sqlx::query(
        "UPDATE payments SET status=$2, note=COALESCE($3, note), provider=COALESCE(provider, $4),
                provider_payment_id=$5, payer_phone=NULL, paid_at = CASE WHEN $2 = 'paid' THEN now() END
          WHERE id=$1",
    )
    .bind(id)
    .bind(status)
    .bind(&note)
    .bind(provider)
    .bind(payment_id.as_deref().map(short))
    .execute(&mut **tx)
    .await?;
    audit(
        tx,
        row.workspace_id,
        format!("provider:{provider}"),
        &format!("payment.{status}"),
        id,
        json!({"paid_minor": paid_minor, "note": note}),
    )
    .await?;
    Ok(())
}

// ---------- messages from the providers ----------

struct Message {
    event_id: String,
    kind: String,
    reference: Option<Uuid>,
    state: Option<LinkState>,
    paid_minor: i64,
    payment_id: Option<String>,
}

fn signed(secret: &str, parts: &[&[u8]], signature: &[u8]) -> bool {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(secret.as_bytes()).expect("any key length");
    parts.iter().for_each(|p| m.update(p));
    m.verify_slice(signature).is_ok()
}

/// "55", "55.5" and "55.00" rupees as paise. None for anything else, so a strange amount is never guessed.
fn paise(v: &Value) -> Option<i64> {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let (whole, part) = s.split_once('.').unwrap_or((&s, ""));
    let digits = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || part.len() > 2 || !digits(whole) || !digits(part) {
        return None;
    }
    whole
        .parse::<i64>()
        .ok()?
        .checked_mul(100)?
        .checked_add(format!("{part:0<2}").parse().ok()?)
}

/// Razorpay signs the raw body and gives every event an id that stays the same when it is sent again.
fn razorpay(p: &Providers, h: &HeaderMap, body: &[u8]) -> Option<Message> {
    let sig = hex::decode(h.get("x-razorpay-signature")?.to_str().ok()?).ok()?;
    if !signed(p.razorpay_webhook_secret.as_deref()?, &[body], &sig) {
        return None;
    }
    let v: Value = serde_json::from_slice(body).ok()?;
    let link = &v["payload"]["payment_link"]["entity"];
    let kind = v["event"].as_str().unwrap_or("").to_string();
    Some(Message {
        event_id: match h.get("x-razorpay-event-id").and_then(|e| e.to_str().ok()) {
            Some(e) => short(e),
            None => crate::auth::sha256_hex(&String::from_utf8_lossy(body)),
        },
        reference: link["reference_id"].as_str().and_then(|r| r.parse().ok()),
        state: match kind.as_str() {
            "payment_link.paid" => Some(LinkState::Paid),
            "payment_link.expired" => Some(LinkState::Expired),
            "payment_link.cancelled" => Some(LinkState::Cancelled),
            _ => None,
        },
        paid_minor: link["amount_paid"].as_i64().unwrap_or(-1),
        payment_id: v["payload"]["payment"]["entity"]["id"]
            .as_str()
            .map(Into::into),
        kind,
    })
}

/// Cashfree signs its timestamp followed by the raw body, and gives no event id: the body is the event.
fn cashfree(p: &Providers, h: &HeaderMap, body: &[u8]) -> Option<Message> {
    let sig = BASE64_STANDARD
        .decode(h.get("x-webhook-signature")?.as_bytes())
        .ok()?;
    let at = h.get("x-webhook-timestamp")?.as_bytes();
    if !signed(p.cashfree_secret.as_deref()?, &[at, body], &sig) {
        return None;
    }
    let v: Value = serde_json::from_slice(body).ok()?;
    let d = &v["data"];
    let status = d["link_status"].as_str().unwrap_or("");
    Some(Message {
        event_id: crate::auth::sha256_hex(&String::from_utf8_lossy(body)),
        kind: format!("{}:{status}", v["type"].as_str().unwrap_or("")),
        reference: d["link_id"].as_str().and_then(|r| r.parse().ok()),
        state: match status {
            "PAID" => Some(LinkState::Paid),
            "EXPIRED" => Some(LinkState::Expired),
            "CANCELLED" => Some(LinkState::Cancelled),
            _ => None,
        },
        paid_minor: paise(&d["link_amount_paid"]).unwrap_or(-1),
        payment_id: d["order"]["order_id"].as_str().map(Into::into),
    })
}

/// Public, because a provider has no account here: the signature is the proof.
pub async fn webhook(
    pool: &PgPool,
    cfg: &Config,
    provider: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<StatusCode, ApiError> {
    let msg = match provider {
        "razorpay" => razorpay(&cfg.payments, headers, body),
        "cashfree" => cashfree(&cfg.payments, headers, body),
        _ => None,
    }
    .ok_or_else(ApiError::unauthorized)?;
    let mut tx = pool.begin().await?;
    let row = match msg.reference {
        Some(id) => lock(&mut tx, id).await?.map(|r| (id, r)),
        None => None,
    };
    let first = sqlx::query(
        "INSERT INTO payment_events (provider, event_id, payment_id, kind) VALUES ($1,$2,$3,$4)
         ON CONFLICT DO NOTHING",
    )
    .bind(provider)
    .bind(&msg.event_id)
    .bind(row.as_ref().map(|(id, _)| id))
    .bind(short(&msg.kind))
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if let (true, Some((id, row)), Some(state)) = (first, &row, msg.state) {
        apply(
            &mut tx,
            *id,
            row,
            provider,
            state,
            msg.paid_minor,
            msg.payment_id,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rupees_become_paise_without_rounding() {
        for (v, want) in [
            (json!("55.00"), Some(5500)),
            (json!("55"), Some(5500)),
            (json!(55.5), Some(5550)),
            (json!("0.07"), Some(7)),
            (json!("55.001"), None),
            (json!("-5"), None),
            (json!("5e3"), None),
            (json!(null), None),
        ] {
            assert_eq!(paise(&v), want, "{v}");
        }
    }

    #[test]
    fn only_test_keys_connect() {
        let with = |id: &'static str, secret: &'static str| {
            Providers::from(move |k| match k {
                "RAZORPAY_KEY_ID" => Some(id.into()),
                "RAZORPAY_KEY_SECRET" | "CASHFREE_SECRET_KEY" => Some(secret.into()),
                "CASHFREE_APP_ID" => Some("app".into()),
                _ => None,
            })
        };
        let p = with("rzp_test_x", "cfsk_ma_test_x");
        assert_eq!((p.razorpay, p.cashfree), (Keys::Test, Keys::Test));
        let p = with("rzp_live_x", "cfsk_ma_prod_x");
        assert_eq!((p.razorpay, p.cashfree), (Keys::Live, Keys::Live));
        assert!(!p.connected());
        assert!(!with("", "").connected());
    }

    #[test]
    fn phones() {
        assert_eq!(phone("+91 98765-43210").unwrap(), "+919876543210");
        assert!(phone("98765").is_err());
        assert!(phone("98765abcde").is_err());
    }
}
