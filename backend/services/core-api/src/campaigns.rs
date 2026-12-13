//! Optivon AIx slice S4 (ADR 0023): a brand campaign from brief to report. Two state machines, the
//! campaign and each creator in it, and every change is written to `campaign_events`. The four human
//! gates (contract, plan, master brief, each draft) are ordinary approval requests, so only a signed-in
//! person can pass one. Money is practice money: a ledger that has to balance, and no payment provider.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::auth::{sha256_hex, AuthCtx, Role};
use crate::config::Config;
use crate::error::ApiError;
use crate::{dashboards::today, demo_requests, governance, skills, team};

type Tx<'a> = Transaction<'a, Postgres>;

pub const BRIEF_SKILL: &str = "campaign-brief";
/// Campaign states in which creators can be at different points at the same time.
const RUNNING: [&str; 6] = [
    "outreach",
    "in_production",
    "review_pending",
    "live",
    "measuring",
    "settling",
];
/// Everyone who holds a place: an open offer, or an accepted one that was not given up.
const HOLDS_PLACE: [&str; 9] = [
    "offered",
    "drafting",
    "submitted",
    "changes_requested",
    "approved",
    "published",
    "verified",
    "disputed",
    "failed_verification",
];

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    pub industry: String,
    pub goal: String,
    pub product: String,
    #[serde(default)]
    pub audience: String,
    pub platform: String,
    /// Empty lists mean any language, any niche and all of India.
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub niches: Vec<String>,
    #[serde(default)]
    pub places: Vec<String>,
    pub budget_minor: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewCampaign {
    pub brand_id: Uuid,
    pub name: String,
    pub intent: Intent,
}

/// The unit sold is one verified post: live, labelled as paid, and still there after `window_days`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub posts: i64,
    pub unit_price_minor: i64,
    pub creator_share_percent: i64,
    pub window_days: i32,
}

impl Contract {
    fn total(&self) -> i64 {
        self.posts * self.unit_price_minor
    }
    /// What one creator gets for one post; the rest of the price is the platform's, to the paisa.
    fn creator_pay(&self) -> i64 {
        self.unit_price_minor * self.creator_share_percent / 100
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanIn {
    pub offer_hours: i32,
    pub draft_days: i32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Brief {
    pub text: String,
    /// The label that marks the post as paid, for example #ad.
    pub disclosure: String,
    #[serde(default)]
    pub must_say: Vec<String>,
    #[serde(default)]
    pub must_avoid: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    pub action: String,
    pub reason: String,
}

/// What happened with one creator. People record it, or the creator does with their own login (my_offers.rs).
#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    /// Take somebody off the shortlist.
    Remove {
        reason: String,
    },
    Answer {
        accepted: bool,
        note: String,
    },
    Draft {
        caption: String,
        media_url: Option<String>,
    },
    /// An accepted creator does not deliver; the place becomes free again.
    Drop {
        reason: String,
    },
    Published {
        url: String,
    },
    Check {
        live: bool,
        disclosed: bool,
        note: String,
    },
    /// Something is wrong with a verified post: its money stays where it is until the owner decides.
    Dispute {
        reason: String,
    },
    DecideDispute {
        counts: bool,
        reason: String,
    },
}

#[derive(sqlx::FromRow)]
struct Campaign {
    id: Uuid,
    brand_id: Uuid,
    name: String,
    intent: Value,
    status: String,
    paused_from: Option<String>,
}

fn text(what: &str, v: &str, max: usize) -> Result<String, ApiError> {
    let v = v.trim();
    if (1..=max).contains(&v.chars().count()) {
        Ok(v.into())
    } else {
        Err(ApiError::bad_request(format!(
            "{what} must be 1 to {max} characters"
        )))
    }
}

fn texts(what: &str, v: &[String]) -> Result<Vec<String>, ApiError> {
    if v.len() > 20 {
        return Err(ApiError::bad_request(format!("{what}: at most 20")));
    }
    v.iter().map(|x| text(what, x, 100)).collect()
}

fn within<T: PartialOrd + std::fmt::Display>(
    what: &str,
    v: T,
    min: T,
    max: T,
) -> Result<(), ApiError> {
    if v >= min && v <= max {
        Ok(())
    } else {
        Err(ApiError::bad_request(format!(
            "{what} must be {min} to {max}"
        )))
    }
}

fn wrong_state(status: &str, what: &str) -> ApiError {
    ApiError::conflict(
        "illegal_transition",
        format!("{what} is not possible while this is {status}"),
    )
}

fn expect(c: &Campaign, allowed: &[&str], what: &str) -> Result<(), ApiError> {
    if allowed.contains(&c.status.as_str()) {
        Ok(())
    } else {
        Err(wrong_state(&c.status, what))
    }
}

fn broken() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        "internal",
        "a stored campaign record is incomplete",
    )
}

fn read<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, ApiError> {
    serde_json::from_value(v).map_err(|_| broken())
}

/// Fingerprint of exactly what a person is asked to approve.
fn digest(subject: Uuid, kind: &str, version: i32, body: &Value) -> String {
    sha256_hex(&format!("{subject}|{kind}|{version}|{body}"))
}

async fn find(tx: &mut Tx<'_>, ctx: &AuthCtx, id: Uuid) -> Result<Campaign, ApiError> {
    sqlx::query_as(
        "SELECT id, brand_id, name, intent, status, paused_from FROM campaigns
          WHERE id=$1 AND workspace_id=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(ApiError::not_found)
}

/// The campaign, locked, when work on it may go on.
async fn open(tx: &mut Tx<'_>, ctx: &AuthCtx, id: Uuid) -> Result<Campaign, ApiError> {
    let c = find(tx, ctx, id).await?;
    if ["paused", "closed", "cancelled"].contains(&c.status.as_str()) {
        return Err(wrong_state(&c.status, "this"));
    }
    governance::require_not_stopped(&mut **tx, ctx.workspace_id).await?;
    Ok(c)
}

async fn event(
    tx: &mut Tx<'_>,
    campaign: Uuid,
    creator: Option<Uuid>,
    from: Option<&str>,
    to: &str,
    reason: &str,
    actor: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO campaign_events (campaign_id, campaign_creator_id, from_status, to_status, reason, actor)
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(campaign)
    .bind(creator)
    .bind(from)
    .bind(to)
    .bind(reason)
    .bind(actor)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Move the campaign and write it down. Same state: nothing happens.
async fn go(
    tx: &mut Tx<'_>,
    c: &mut Campaign,
    to: &str,
    reason: &str,
    actor: Option<Uuid>,
) -> Result<(), ApiError> {
    if c.status == to {
        return Ok(());
    }
    event(tx, c.id, None, Some(&c.status), to, reason, actor).await?;
    sqlx::query("UPDATE campaigns SET status=$2, updated_at=now() WHERE id=$1")
        .bind(c.id)
        .bind(to)
        .execute(&mut **tx)
        .await?;
    c.status = to.into();
    Ok(())
}

async fn go_creator(
    tx: &mut Tx<'_>,
    campaign: Uuid,
    id: Uuid,
    (from, to): (&str, &str),
    reason: &str,
    actor: Uuid,
) -> Result<(), ApiError> {
    event(tx, campaign, Some(id), Some(from), to, reason, Some(actor)).await?;
    sqlx::query("UPDATE campaign_creators SET status=$2, updated_at=now() WHERE id=$1")
        .bind(id)
        .bind(to)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Add the next version of a document.
async fn write_document(
    tx: &mut Tx<'_>,
    ctx: &AuthCtx,
    campaign: Uuid,
    kind: &str,
    body: &Value,
) -> Result<String, ApiError> {
    let version: i32 = sqlx::query_scalar(
        "SELECT COALESCE(max(version), 0) + 1 FROM campaign_documents WHERE campaign_id=$1 AND kind=$2",
    )
    .bind(campaign)
    .bind(kind)
    .fetch_one(&mut **tx)
    .await?;
    let digest = digest(campaign, kind, version, body);
    sqlx::query(
        "INSERT INTO campaign_documents (campaign_id, kind, version, body, digest, created_by)
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(campaign)
    .bind(kind)
    .bind(version)
    .bind(body)
    .bind(&digest)
    .bind(ctx.user_id)
    .execute(&mut **tx)
    .await?;
    Ok(digest)
}

/// The newest version a person approved.
async fn approved<T: serde::de::DeserializeOwned>(
    tx: &mut Tx<'_>,
    campaign: Uuid,
    kind: &str,
) -> Result<T, ApiError> {
    let body: Option<Value> = sqlx::query_scalar(
        "SELECT body FROM campaign_documents WHERE campaign_id=$1 AND kind=$2 AND approved_at IS NOT NULL
          ORDER BY version DESC LIMIT 1",
    )
    .bind(campaign)
    .bind(kind)
    .fetch_optional(&mut **tx)
    .await?;
    read(body.ok_or_else(broken)?)
}

// ---------------- making and planning ----------------

fn check_intent(i: &mut Intent) -> Result<(), ApiError> {
    if !demo_requests::INDUSTRIES.contains(&i.industry.as_str()) {
        return Err(ApiError::bad_request("unknown industry"));
    }
    if !["instagram", "youtube", "facebook"].contains(&i.platform.as_str()) {
        return Err(ApiError::bad_request(
            "platform must be instagram, youtube or facebook",
        ));
    }
    i.goal = text("goal", &i.goal, 1000)?;
    i.product = text("product", &i.product, 300)?;
    i.audience = i.audience.trim().into();
    if i.audience.chars().count() > 500 {
        return Err(ApiError::bad_request(
            "audience must be at most 500 characters",
        ));
    }
    i.languages = texts("languages", &i.languages)?;
    i.niches = texts("niches", &i.niches)?;
    i.places = texts("places", &i.places)?;
    within("budget_minor (paise)", i.budget_minor, 100, 10_000_000_000)
}

pub async fn create(pool: &PgPool, ctx: &AuthCtx, mut r: NewCampaign) -> Result<Value, ApiError> {
    ctx.require_write()?;
    let name = text("name", &r.name, 120)?;
    check_intent(&mut r.intent)?;
    let mut tx = pool.begin().await?;
    let known: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM brands WHERE id=$1 AND workspace_id=$2 AND status = 'active')",
    )
    .bind(r.brand_id)
    .bind(ctx.workspace_id)
    .fetch_one(&mut *tx)
    .await?;
    if !known {
        return Err(ApiError::bad_request(
            "brand_id is not an active channel of this workspace",
        ));
    }
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO campaigns (id, workspace_id, brand_id, name, intent, created_by) VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(r.brand_id)
    .bind(name)
    .bind(json!(r.intent))
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?;
    event(
        &mut tx,
        id,
        None,
        None,
        "draft_intent",
        "Campaign created",
        Some(ctx.user_id),
    )
    .await?;
    tx.commit().await?;
    Ok(json!({"id": id}))
}

fn rupees(minor: i64) -> String {
    format!("Rs {}.{:02}", minor / 100, minor % 100)
}

fn price_ok(minor: i64) -> Result<(), ApiError> {
    within("unit_price_minor (paise)", minor, 100, 100_000_000)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewRate {
    unit_price_minor: i64,
    /// Default: today in India.
    effective_from: Option<NaiveDate>,
}

/// The owner's price of one verified post, from a day on. It only fills in new contracts.
pub async fn set_rate(pool: &PgPool, ctx: &AuthCtx, r: NewRate) -> Result<(), ApiError> {
    ctx.require_owner()?;
    price_ok(r.unit_price_minor)?;
    let from = r.effective_from.unwrap_or_else(today);
    if from < today() {
        return Err(ApiError::bad_request(
            "a price starts today or later, the past does not change",
        ));
    }
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO rate_card (id, workspace_id, unit_price_minor, effective_from, created_by) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(r.unit_price_minor)
    .bind(from)
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,'rate_card.price_set','workspace',$2,$4)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(format!("user:{}", ctx.user_id))
    .bind(json!({"unit_price_minor": r.unit_price_minor, "effective_from": from}))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The price in force today (null until the owner sets one) and every price set, newest day first.
pub async fn rate_card(pool: &PgPool, ctx: &AuthCtx) -> Result<Value, ApiError> {
    let rows: Vec<(i64, NaiveDate, DateTime<Utc>, String)> = sqlx::query_as(
        "SELECT r.unit_price_minor, r.effective_from, r.created_at, u.display_name
           FROM rate_card r JOIN users u ON u.id = r.created_by
          WHERE r.workspace_id=$1 ORDER BY r.effective_from DESC, r.created_at DESC",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let now = rows.iter().find(|r| r.1 <= today()).map(|r| r.0);
    let items: Vec<Value> = rows
        .iter()
        .map(|(price, from, at, by)| {
            json!({"unit_price_minor": price, "effective_from": from, "created_at": at, "by": by})
        })
        .collect();
    Ok(json!({"unit_price_minor": now, "items": items}))
}

pub async fn propose_contract(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    k: Contract,
) -> Result<(), ApiError> {
    ctx.require_write()?;
    within("posts", k.posts, 1, 50)?;
    price_ok(k.unit_price_minor)?;
    within("creator_share_percent", k.creator_share_percent, 1, 100)?;
    within("window_days", k.window_days, 0, 30)?;
    let mut tx = pool.begin().await?;
    let mut c = open(&mut tx, ctx, id).await?;
    expect(&c, &["draft_intent", "contract_pending"], "a new contract")?;
    let intent: Intent = read(c.intent.clone())?;
    if k.total() > intent.budget_minor {
        return Err(ApiError::bad_request(format!(
            "{} posts cost {}, more than the budget of {}",
            k.posts,
            rupees(k.total()),
            rupees(intent.budget_minor)
        )));
    }
    let d = write_document(&mut tx, ctx, id, "contract", &json!(k)).await?;
    let summary = format!(
        "{}: {} verified posts at {} each",
        c.name,
        k.posts,
        rupees(k.unit_price_minor)
    );
    governance::open_request(
        &mut tx,
        ctx.workspace_id,
        "campaign.contract",
        id,
        &d,
        &summary,
    )
    .await?;
    go(
        &mut tx,
        &mut c,
        "contract_pending",
        "Contract sent for signing",
        Some(ctx.user_id),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Candidate {
    id: Uuid,
    city: Option<String>,
    state: Option<String>,
    languages: Vec<String>,
    niches: Vec<String>,
    followers: Option<i64>,
    tier: Option<String>,
    rate_min_minor: Option<i64>,
}

/// How well somebody fits, 0 to 100, and why. Language and niche count most, then place, then a known
/// price. None: they speak none of the languages, or their own price is above what this campaign pays.
fn fit(i: &Intent, pay: i64, c: &Candidate) -> Option<(i32, Vec<String>)> {
    if c.rate_min_minor.is_some_and(|r| r > pay) {
        return None;
    }
    let shared = |want: &[String], have: &[String]| -> Option<String> {
        want.iter()
            .find(|w| have.iter().any(|h| h.eq_ignore_ascii_case(w)))
            .cloned()
    };
    let here: Vec<String> = [c.city.clone(), c.state.clone()]
        .into_iter()
        .flatten()
        .collect();
    let (mut score, mut why) = (0, vec![]);
    for (points, what, want, have) in [
        (35, "Language", &i.languages, &c.languages),
        (35, "Niche", &i.niches, &c.niches),
        (20, "Place", &i.places, &here),
    ] {
        if want.is_empty() {
            score += points;
        } else if let Some(x) = shared(want, have) {
            score += points;
            why.push(format!("{what} fits: {x}"));
        } else if what == "Language" {
            return None;
        } else {
            why.push(format!("{what} does not fit"));
        }
    }
    if c.rate_min_minor.is_some() {
        score += 10;
        why.push("Their price fits".into());
    } else {
        why.push("No price on file".into());
    }
    Some((score, why))
}

/// Creators who could take part and are not in the campaign yet, best first.
async fn ranked(
    tx: &mut Tx<'_>,
    ctx: &AuthCtx,
    c: &Campaign,
    pay: i64,
) -> Result<Vec<(Candidate, i32, Vec<String>)>, ApiError> {
    let intent: Intent = read(c.intent.clone())?;
    // Demo campaigns take demo creators only, so a trial run never reaches a real person.
    let people: Vec<Candidate> = sqlx::query_as(
        "SELECT c.id, c.city, c.state, c.languages, c.niches, c.followers, c.tier, c.rate_min_minor
           FROM creators c
          WHERE c.workspace_id=$1 AND c.status = 'active' AND c.demo
            AND EXISTS (SELECT 1 FROM creator_accounts a WHERE a.creator_id = c.id AND a.platform = $2)
            AND NOT EXISTS (SELECT 1 FROM campaign_creators x WHERE x.campaign_id = $3 AND x.creator_id = c.id)",
    )
    .bind(ctx.workspace_id)
    .bind(&intent.platform)
    .bind(c.id)
    .fetch_all(&mut **tx)
    .await?;
    let mut out: Vec<_> = people
        .into_iter()
        .filter_map(|p| fit(&intent, pay, &p).map(|(s, why)| (p, s, why)))
        .collect();
    out.sort_by_key(|(p, s, _)| (-s, -p.followers.unwrap_or(0), p.id));
    Ok(out)
}

fn not_enough(found: usize, need: i64) -> ApiError {
    ApiError::conflict(
        "not_enough_creators",
        format!(
            "{found} ready DEMO creators fit the platform, language and price, and the contract needs {need}. \
             Add or review creators in the directory first"
        ),
    )
}

/// The plan is worked out from the signed contract and the creators who are ready now.
pub async fn propose_plan(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    p: PlanIn,
) -> Result<(), ApiError> {
    ctx.require_write()?;
    within("offer_hours", p.offer_hours, 1, 168)?;
    within("draft_days", p.draft_days, 1, 60)?;
    let mut tx = pool.begin().await?;
    let mut c = open(&mut tx, ctx, id).await?;
    expect(&c, &["planning", "plan_pending"], "a new plan")?;
    let k: Contract = approved(&mut tx, id, "contract").await?;
    let people = ranked(&mut tx, ctx, &c, k.creator_pay()).await?;
    if (people.len() as i64) < k.posts {
        return Err(not_enough(people.len(), k.posts));
    }
    let best = &people[..k.posts as usize];
    let mut tiers = json!({"nano": 0, "micro": 0, "mid": 0, "macro": 0, "unknown": 0});
    for (p, _, _) in best {
        let t = p.tier.as_deref().unwrap_or("unknown");
        tiers[t] = json!(tiers[t].as_i64().unwrap_or(0) + 1);
    }
    let body = json!({
        "posts": k.posts, "tiers": tiers, "ready": people.len(),
        "followers": best.iter().filter_map(|(p, _, _)| p.followers).sum::<i64>(),
        "hold_minor": k.total(), "creator_pay_minor": k.creator_pay(),
        "platform_fee_minor": k.unit_price_minor - k.creator_pay(),
        "offer_hours": p.offer_hours, "draft_days": p.draft_days, "window_days": k.window_days,
    });
    let d = write_document(&mut tx, ctx, id, "plan", &body).await?;
    let summary = format!(
        "{}: {} creators, hold {} of practice money",
        c.name,
        k.posts,
        rupees(k.total())
    );
    governance::open_request(&mut tx, ctx.workspace_id, "campaign.plan", id, &d, &summary).await?;
    go(
        &mut tx,
        &mut c,
        "plan_pending",
        "Plan sent for approval",
        Some(ctx.user_id),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Fill the shortlist up to three names per place.
pub async fn shortlist(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Value, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let mut c = open(&mut tx, ctx, id).await?;
    expect(&c, &["matching", "briefing", "outreach"], "a shortlist")?;
    let k: Contract = approved(&mut tx, id, "contract").await?;
    let listed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM campaign_creators WHERE campaign_id=$1 AND status = 'shortlisted'",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let room = (k.posts * 3 - listed).max(0) as usize;
    let people = ranked(&mut tx, ctx, &c, k.creator_pay()).await?;
    if c.status == "matching" && (people.len() as i64) < k.posts {
        return Err(not_enough(people.len(), k.posts));
    }
    let mut added = 0;
    for (p, score, why) in people.into_iter().take(room) {
        let row = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO campaign_creators (id, workspace_id, campaign_id, creator_id, score, reasons)
             VALUES ($1,$2,$3,$4,$5,$6)",
        )
        .bind(row)
        .bind(ctx.workspace_id)
        .bind(id)
        .bind(p.id)
        .bind(score)
        .bind(why)
        .execute(&mut *tx)
        .await?;
        event(
            &mut tx,
            id,
            Some(row),
            None,
            "shortlisted",
            "Ranked by fit",
            Some(ctx.user_id),
        )
        .await?;
        added += 1;
    }
    if c.status == "matching" {
        go(
            &mut tx,
            &mut c,
            "briefing",
            "Shortlist ready",
            Some(ctx.user_id),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(json!({"added": added}))
}

/// Ask the brief agent for a first draft. It only writes text; a person sends the brief for approval.
pub async fn draft_brief(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
) -> Result<Value, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let c = open(&mut tx, ctx, id).await?;
    expect(&c, &["briefing", "brief_pending"], "a brief draft")?;
    tx.commit().await?;
    let i: Intent = read(c.intent)?;
    let or_any = |v: &[String], any: &str| {
        if v.is_empty() {
            any.to_string()
        } else {
            v.join(", ")
        }
    };
    let request = format!(
        "Write the master brief for creators.\nCampaign: {}\nProduct: {}\nGoal: {}\nAudience: {}\n\
         Platform: {}\nLanguages: {}\nPlaces: {}\nEvery post is paid work and must be labelled.",
        c.name,
        i.product,
        i.goal,
        if i.audience.is_empty() {
            "not given"
        } else {
            &i.audience
        },
        i.platform,
        or_any(&i.languages, "the creator's own"),
        or_any(&i.places, "all of India"),
    );
    let run = skills::create(
        pool,
        cfg,
        ctx,
        skills::CreateRun {
            skill: BRIEF_SKILL.into(),
            brand_id: Some(c.brand_id),
            request,
            source: None,
            job_id: None,
            creator: None,
            params: None,
        },
    )
    .await?;
    sqlx::query("UPDATE campaigns SET brief_run_id=$2 WHERE id=$1")
        .bind(id)
        .bind(run.id)
        .execute(pool)
        .await?;
    Ok(json!({"run_id": run.id}))
}

pub async fn propose_brief(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    mut b: Brief,
) -> Result<(), ApiError> {
    ctx.require_write()?;
    b.text = text("the brief", &b.text, 10_000)?;
    b.disclosure = text("the paid label", &b.disclosure, 40)?;
    b.must_say = texts("must say", &b.must_say)?;
    b.must_avoid = texts("must avoid", &b.must_avoid)?;
    let mut tx = pool.begin().await?;
    let mut c = open(&mut tx, ctx, id).await?;
    expect(&c, &["briefing", "brief_pending"], "a new brief")?;
    let d = write_document(&mut tx, ctx, id, "brief", &json!(b)).await?;
    let summary = format!("{}: the brief every creator works from", c.name);
    governance::open_request(
        &mut tx,
        ctx.workspace_id,
        "campaign.brief",
        id,
        &d,
        &summary,
    )
    .await?;
    go(
        &mut tx,
        &mut c,
        "brief_pending",
        "Brief sent for approval",
        Some(ctx.user_id),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

// ---------------- the human gates ----------------

/// Who may decide: the owner, or somebody with the brand's duty. Creator Ops may also approve drafts.
pub async fn may_decide(pool: &PgPool, ctx: &AuthCtx, action: &str) -> Result<(), ApiError> {
    if decides(pool, ctx, action).await? {
        return Ok(());
    }
    Err(ApiError::new(
        axum::http::StatusCode::FORBIDDEN,
        "duty_required",
        "only the owner, or a teammate with the Brand or Brand Growth duty, decides this",
    ))
}

async fn decides(pool: &PgPool, ctx: &AuthCtx, action: &str) -> Result<bool, ApiError> {
    if ctx.role == Role::Owner {
        return Ok(true);
    }
    Ok(team::duties(pool, ctx).await?.iter().any(|d| {
        d == "brand"
            || d == "brand_growth"
            || (action == "campaign.draft" && d == team::CREATOR_OPS)
    }))
}

/// Apply a person's decision. Called by `governance::resolve`, which has checked that the request is open.
pub async fn apply_decision(
    tx: &mut Tx<'_>,
    ctx: &AuthCtx,
    action: &str,
    subject: Uuid,
    asked: &str,
    yes: bool,
    reason: Option<&str>,
) -> Result<(), ApiError> {
    if !yes && reason.is_none() {
        return Err(ApiError::bad_request(
            "say what has to change, so the next version can be better",
        ));
    }
    let who = Some(ctx.user_id);
    let why = reason.unwrap_or(if yes { "Approved" } else { "Rejected" });
    if action == "campaign.draft" {
        return decide_draft(tx, ctx, subject, asked, yes, why).await;
    }
    let kind = action.trim_start_matches("campaign.");
    let mut c = open(tx, ctx, subject).await?;
    expect(&c, &[format!("{kind}_pending").as_str()], "this decision")?;
    let (version, body): (i32, Value) = sqlx::query_as(
        "SELECT version, body FROM campaign_documents WHERE campaign_id=$1 AND kind=$2 ORDER BY version DESC LIMIT 1",
    )
    .bind(c.id)
    .bind(kind)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(broken)?;
    if digest(c.id, kind, version, &body) != asked {
        return Err(changed());
    }
    if !yes {
        let back = match kind {
            "contract" => "draft_intent",
            "plan" => "planning",
            _ => "briefing",
        };
        return go(tx, &mut c, back, why, who).await;
    }
    sqlx::query("UPDATE campaign_documents SET approved_at=now() WHERE campaign_id=$1 AND kind=$2 AND version=$3")
        .bind(c.id)
        .bind(kind)
        .bind(version)
        .execute(&mut **tx)
        .await?;
    match kind {
        "contract" => {
            event(tx, c.id, None, Some(&c.status), "contract_signed", why, who).await?;
            c.status = "contract_signed".into();
            go(tx, &mut c, "planning", "Ready to plan", None).await
        }
        "plan" => {
            let k: Contract = approved(tx, c.id, "contract").await?;
            ledger(tx, c.id, None, "hold", k.total()).await?;
            event(tx, c.id, None, Some(&c.status), "funded", why, who).await?;
            c.status = "funded".into();
            go(tx, &mut c, "matching", "Practice money held", None).await
        }
        _ => go(tx, &mut c, "outreach", why, who).await,
    }
}

fn changed() -> ApiError {
    ApiError::conflict(
        "digest_mismatch",
        "this changed since the request was opened",
    )
}

async fn decide_draft(
    tx: &mut Tx<'_>,
    ctx: &AuthCtx,
    id: Uuid,
    asked: &str,
    yes: bool,
    why: &str,
) -> Result<(), ApiError> {
    let mut c = open_for(tx, ctx, id).await?;
    let status = creator_status(tx, id).await?;
    if status != "submitted" {
        return Err(wrong_state(&status, "this decision"));
    }
    let (version, body): (i32, Value) = sqlx::query_as(
        "SELECT version, body FROM campaign_drafts WHERE campaign_creator_id=$1 ORDER BY version DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(broken)?;
    if digest(id, "draft", version, &body) != asked {
        return Err(changed());
    }
    if yes {
        sqlx::query("UPDATE campaign_drafts SET approved_at=now() WHERE campaign_creator_id=$1 AND version=$2")
            .bind(id)
            .bind(version)
            .execute(&mut **tx)
            .await?;
    }
    let to = if yes { "approved" } else { "changes_requested" };
    let why = format!("Draft {version}: {why}");
    go_creator(tx, c.id, id, (&status, to), &why, ctx.user_id).await?;
    follow(tx, &mut c).await
}

// ---------------- creators at work ----------------

async fn campaign_of(tx: &mut Tx<'_>, ctx: &AuthCtx, id: Uuid) -> Result<Uuid, ApiError> {
    let campaign: Option<Uuid> = sqlx::query_scalar(
        "SELECT campaign_id FROM campaign_creators WHERE id=$1 AND workspace_id=$2",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut **tx)
    .await?;
    campaign.ok_or_else(ApiError::not_found)
}

/// The campaign of one of its creators, locked and open for work.
async fn open_for(tx: &mut Tx<'_>, ctx: &AuthCtx, id: Uuid) -> Result<Campaign, ApiError> {
    let campaign = campaign_of(tx, ctx, id).await?;
    open(tx, ctx, campaign).await
}

/// Read after the campaign is locked, which every change of a creator does first.
async fn creator_status(tx: &mut Tx<'_>, id: Uuid) -> Result<String, sqlx::Error> {
    sqlx::query_scalar("SELECT status FROM campaign_creators WHERE id=$1")
        .bind(id)
        .fetch_one(&mut **tx)
        .await
}

/// A running campaign is as far as its slowest creator.
async fn follow(tx: &mut Tx<'_>, c: &mut Campaign) -> Result<(), ApiError> {
    if !RUNNING.contains(&c.status.as_str()) {
        return Ok(());
    }
    let k: Contract = approved(tx, c.id, "contract").await?;
    let all: Vec<String> =
        sqlx::query_scalar("SELECT status FROM campaign_creators WHERE campaign_id=$1")
            .bind(c.id)
            .fetch_all(&mut **tx)
            .await?;
    let (to, why) = stage(&all, k.posts);
    go(tx, c, to, why, None).await
}

fn stage(creators: &[String], posts: i64) -> (&'static str, &'static str) {
    let has = |s: &[&str]| creators.iter().any(|c| s.contains(&c.as_str()));
    let taken = creators
        .iter()
        .filter(|s| *s != "offered" && HOLDS_PLACE.contains(&s.as_str()))
        .count() as i64;
    if taken < posts {
        ("outreach", "A place is free")
    } else if has(&["submitted"]) {
        ("review_pending", "A draft waits for approval")
    } else if has(&["drafting", "changes_requested"]) {
        ("in_production", "Every place is taken")
    } else if has(&["approved"]) {
        ("live", "Every draft is approved")
    } else if has(&["published"]) {
        ("measuring", "Every post is out")
    } else {
        ("settling", "Every post is checked")
    }
}

/// Offer the free places to the best people on the shortlist. Nothing is sent: a person contacts them.
pub async fn offer(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Value, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let c = open(&mut tx, ctx, id).await?;
    expect(&c, &["outreach"], "an offer")?;
    let k: Contract = approved(&mut tx, id, "contract").await?;
    let plan: Value = approved(&mut tx, id, "plan").await?;
    let taken: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM campaign_creators WHERE campaign_id=$1 AND status = ANY($2)",
    )
    .bind(id)
    .bind(&HOLDS_PLACE[..])
    .fetch_one(&mut *tx)
    .await?;
    if taken >= k.posts {
        return Err(ApiError::conflict(
            "no_free_place",
            "every place has an open offer or a creator",
        ));
    }
    // Consent can be withdrawn after the shortlist was made, so it is checked again here.
    let next: Vec<Uuid> = sqlx::query_scalar(
        "SELECT x.id FROM campaign_creators x JOIN creators c ON c.id = x.creator_id
          WHERE x.campaign_id=$1 AND x.status = 'shortlisted' AND c.status = 'active' AND c.demo
          ORDER BY x.score DESC, c.followers DESC NULLS LAST, c.id LIMIT $2",
    )
    .bind(id)
    .bind(k.posts - taken)
    .fetch_all(&mut *tx)
    .await?;
    if next.is_empty() {
        return Err(ApiError::conflict(
            "shortlist_empty",
            "nobody is left on the shortlist; add more creators to it",
        ));
    }
    let hours = plan["offer_hours"].as_i64().ok_or_else(broken)? as i32;
    let why = format!("Offer of {} for one post", rupees(k.creator_pay()));
    for x in &next {
        sqlx::query("UPDATE campaign_creators SET offer_expires_at = now() + make_interval(hours => $2) WHERE id=$1")
            .bind(x)
            .bind(hours)
            .execute(&mut *tx)
            .await?;
        go_creator(
            &mut tx,
            id,
            *x,
            ("shortlisted", "offered"),
            &why,
            ctx.user_id,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(json!({"offered": next.len()}))
}

/// Offers nobody answered in time. Runs in the background.
pub async fn expire_offers(pool: &PgPool) -> Result<u64, ApiError> {
    Ok(sqlx::query(
        "WITH gone AS (
            UPDATE campaign_creators SET status='expired', updated_at=now()
             WHERE status = 'offered' AND offer_expires_at <= now() RETURNING id, campaign_id)
         INSERT INTO campaign_events (campaign_id, campaign_creator_id, from_status, to_status, reason)
         SELECT campaign_id, id, 'offered', 'expired', 'No answer in time' FROM gone",
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The label has to stand alone: "#ad" is not in "#adventure".
fn contains_label(text: &str, label: &str) -> bool {
    let (text, label) = (text.to_lowercase(), label.to_lowercase());
    text.match_indices(&label).any(|(at, _)| {
        let after = text[at + label.len()..].chars().next();
        !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// What a draft gets wrong against the approved brief. Plain rules, so the answer is always the same.
fn draft_problems(b: &Brief, caption: &str) -> Vec<String> {
    let visible: String = caption.chars().take(125).collect();
    let lower = caption.to_lowercase();
    let mut out = vec![];
    if !contains_label(&visible, &b.disclosure) {
        out.push(format!(
            "The paid label \"{}\" is missing from the first 125 characters",
            b.disclosure
        ));
    }
    for s in &b.must_say {
        if !lower.contains(&s.to_lowercase()) {
            out.push(format!("It does not say \"{s}\""));
        }
    }
    for s in &b.must_avoid {
        if lower.contains(&s.to_lowercase()) {
            out.push(format!("It says \"{s}\", which the brief rules out"));
        }
    }
    out
}

fn https(url: &str) -> Result<(String, String), ApiError> {
    let bad = || ApiError::bad_request("give a full https link");
    let url = text("the link", url, 500)?;
    let rest = url.strip_prefix("https://").ok_or_else(bad)?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if !host.contains('.')
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        || path.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(bad());
    }
    Ok((host.to_ascii_lowercase(), path.into()))
}

/// One spelling per post, so the same post can not be claimed twice with a longer link.
fn post_link(platform: &str, url: &str) -> Result<String, ApiError> {
    let (host, path) = https(url)?;
    let host = host
        .trim_start_matches("www.")
        .trim_start_matches("m.")
        .to_string();
    let (page, query) = path.split_once('?').unwrap_or((&path, ""));
    let page = page.split('#').next().unwrap_or("").trim_matches('/');
    let key = |k: &str| {
        query
            .split(['&', '#'])
            .find_map(|p| p.strip_prefix(k))
            .filter(|v| !v.is_empty())
    };
    let link = match (platform, host.as_str()) {
        // The same post opens under /p/, /reel/ and /name/reel/.
        ("instagram", "instagram.com") => {
            let mut parts = page.split('/');
            match parts
                .find(|p| ["p", "reel", "reels", "tv"].contains(p))
                .and(parts.next())
            {
                Some(id) if !id.is_empty() => format!("instagram.com/p/{id}"),
                _ => String::new(),
            }
        }
        ("youtube", "youtu.be") if !page.is_empty() => format!("youtube.com/watch?v={page}"),
        ("youtube", "youtube.com") => match (page.strip_prefix("shorts/"), key("v=")) {
            (Some(id), _) if !id.is_empty() => format!("youtube.com/watch?v={id}"),
            (None, Some(id)) if page == "watch" => format!("youtube.com/watch?v={id}"),
            _ => String::new(),
        },
        ("facebook", "facebook.com") if page == "watch" || page.ends_with(".php") => {
            match key("v=").or(key("story_fbid=")) {
                Some(id) => format!("facebook.com/watch?v={id}"),
                None => String::new(),
            }
        }
        ("facebook", "facebook.com" | "fb.watch") if !page.is_empty() => format!("{host}/{page}"),
        _ => String::new(),
    };
    if link.is_empty() {
        return Err(ApiError::bad_request(format!(
            "this is not a link to a post on {platform}"
        )));
    }
    Ok(format!("https://{link}"))
}

pub async fn step(pool: &PgPool, ctx: &AuthCtx, id: Uuid, s: Step) -> Result<(), ApiError> {
    match s {
        // The brand's own person may object, also when they can only look at the workspace.
        Step::Dispute { .. } => may_decide(pool, ctx, "campaign.plan").await?,
        Step::DecideDispute { .. } => ctx.require_owner()?,
        _ => ctx.require_write()?,
    }
    if matches!(s, Step::Check { .. }) {
        // A passed check is what the brand pays for.
        team::require_duty(pool, ctx, team::CREATOR_OPS).await?;
    }
    act(pool, ctx, id, s).await
}

/// The step itself. The caller has checked that this person may take it.
pub(crate) async fn act(pool: &PgPool, ctx: &AuthCtx, id: Uuid, s: Step) -> Result<(), ApiError> {
    let mut tx = pool.begin().await?;
    let mut c = if matches!(s, Step::DecideDispute { .. }) {
        // A dispute holds back one post only, so the campaign may have ended meanwhile.
        let campaign = campaign_of(&mut tx, ctx, id).await?;
        find(&mut tx, ctx, campaign).await?
    } else {
        open_for(&mut tx, ctx, id).await?
    };
    let status = creator_status(&mut tx, id).await?;
    let allow = |from: &[&str], what: &str| {
        if from.contains(&status.as_str()) {
            Ok(())
        } else {
            Err(wrong_state(&status, what))
        }
    };
    let me = ctx.user_id;
    match s {
        Step::Remove { reason } => {
            allow(&["shortlisted"], "taking them off the shortlist")?;
            let why = text("reason", &reason, 300)?;
            go_creator(&mut tx, c.id, id, (&status, "removed"), &why, me).await?;
        }
        Step::Answer { accepted, note } => {
            allow(&["offered"], "an answer")?;
            let why = text("how they answered", &note, 300)?;
            let late: bool = sqlx::query_scalar(
                "SELECT offer_expires_at <= now() FROM campaign_creators WHERE id=$1",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if late {
                return Err(ApiError::conflict(
                    "offer_expired",
                    "this offer has run out; offer the place again",
                ));
            }
            if accepted {
                event(
                    &mut tx,
                    c.id,
                    Some(id),
                    Some(&status),
                    "accepted",
                    &why,
                    Some(me),
                )
                .await?;
                go_creator(
                    &mut tx,
                    c.id,
                    id,
                    ("accepted", "drafting"),
                    "Draft wanted",
                    me,
                )
                .await?;
            } else {
                go_creator(&mut tx, c.id, id, (&status, "declined"), &why, me).await?;
            }
        }
        Step::Draft { caption, media_url } => {
            allow(
                &["drafting", "changes_requested", "submitted", "approved"],
                "a draft",
            )?;
            submit(&mut tx, ctx, &c, id, &status, &caption, media_url).await?;
        }
        Step::Drop { reason } => {
            allow(
                &["drafting", "changes_requested", "submitted", "approved"],
                "dropping them",
            )?;
            let why = text("reason", &reason, 300)?;
            governance::supersede_requests(&mut tx, id).await?;
            go_creator(&mut tx, c.id, id, (&status, "dropped"), &why, me).await?;
        }
        Step::Published { url } => {
            allow(&["approved"], "a post")?;
            let i: Intent = read(c.intent.clone())?;
            let link = post_link(&i.platform, &url)?;
            let used: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM campaign_creators WHERE workspace_id=$1 AND post_url=$2)",
            )
            .bind(ctx.workspace_id)
            .bind(&link)
            .fetch_one(&mut *tx)
            .await?;
            if used {
                return Err(ApiError::conflict(
                    "post_already_used",
                    "this post already counts for a creator",
                ));
            }
            sqlx::query("UPDATE campaign_creators SET post_url=$2, published_at=now() WHERE id=$1")
                .bind(id)
                .bind(&link)
                .execute(&mut *tx)
                .await?;
            go_creator(&mut tx, c.id, id, (&status, "published"), &link, me).await?;
        }
        Step::Check {
            live,
            disclosed,
            note,
        } => {
            allow(&["published"], "a check")?;
            let note = text("what you saw", &note, 300)?;
            check(&mut tx, ctx, &c, id, live && disclosed, &note).await?;
        }
        Step::Dispute { reason } => {
            allow(&["verified"], "a dispute")?;
            let why = text("reason", &reason, 300)?;
            go_creator(&mut tx, c.id, id, (&status, "disputed"), &why, me).await?;
        }
        Step::DecideDispute { counts, reason } => {
            allow(&["disputed"], "a decision on a dispute")?;
            let why = text("reason", &reason, 300)?;
            let ended = ["closed", "cancelled"].contains(&c.status.as_str());
            if !counts {
                let k: Contract = approved(&mut tx, c.id, "contract").await?;
                ledger(&mut tx, c.id, Some(id), "returned", k.unit_price_minor).await?;
                if ended {
                    // Closing has already given back the rest; otherwise it will include this.
                    ledger(&mut tx, c.id, Some(id), "refund", k.unit_price_minor).await?;
                }
            }
            let to = match (counts, ended) {
                (false, _) => "failed_verification",
                (true, true) => "paid",
                (true, false) => "verified",
            };
            go_creator(&mut tx, c.id, id, (&status, to), &why, me).await?;
        }
    }
    follow(&mut tx, &mut c).await?;
    tx.commit().await?;
    Ok(())
}

async fn submit(
    tx: &mut Tx<'_>,
    ctx: &AuthCtx,
    c: &Campaign,
    id: Uuid,
    status: &str,
    caption: &str,
    media_url: Option<String>,
) -> Result<(), ApiError> {
    let caption = text("the caption", caption, 5_000)?;
    let media_url = media_url.filter(|u| !u.trim().is_empty());
    if let Some(u) = &media_url {
        https(u)?;
    }
    // shortcut: the approval covers the link, not the file behind it; hash the file once creators upload
    // files here instead of links.
    let body = json!({"caption": caption, "media_url": media_url});
    let brief: Brief = approved(tx, c.id, "brief").await?;
    let problems = draft_problems(&brief, &caption);
    let version: i32 = sqlx::query_scalar(
        "SELECT COALESCE(max(version), 0) + 1 FROM campaign_drafts WHERE campaign_creator_id=$1",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    let d = digest(id, "draft", version, &body);
    sqlx::query(
        "INSERT INTO campaign_drafts (campaign_creator_id, version, body, digest, problems, created_by)
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(id)
    .bind(version)
    .bind(&body)
    .bind(&d)
    .bind(&problems)
    .bind(ctx.user_id)
    .execute(&mut **tx)
    .await?;
    // Whatever was asked or approved before was about an older version.
    governance::supersede_requests(tx, id).await?;
    let (to, why) = if problems.is_empty() {
        let summary = format!("{}: one creator's draft, version {version}", c.name);
        governance::open_request(tx, ctx.workspace_id, "campaign.draft", id, &d, &summary).await?;
        (
            "submitted",
            format!("Draft {version} passed the automatic check"),
        )
    } else {
        (
            "changes_requested",
            format!("Draft {version}: {}", problems.join("; ")),
        )
    };
    go_creator(tx, c.id, id, (status, to), &why, ctx.user_id).await
}

async fn check(
    tx: &mut Tx<'_>,
    ctx: &AuthCtx,
    c: &Campaign,
    id: Uuid,
    pass: bool,
    note: &str,
) -> Result<(), ApiError> {
    let k: Contract = approved(tx, c.id, "contract").await?;
    let (early, until): (bool, DateTime<Utc>) = sqlx::query_as(
        "SELECT published_at + make_interval(days => $2) > now(), published_at + make_interval(days => $2)
           FROM campaign_creators WHERE id=$1",
    )
    .bind(id)
    .bind(k.window_days)
    .fetch_one(&mut **tx)
    .await?;
    if pass && early {
        return Err(ApiError::conflict(
            "window_open",
            format!(
                "the post has to stay up {} days; check it again after {}",
                k.window_days,
                until.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            ),
        ));
    }
    sqlx::query("UPDATE campaign_creators SET checked_at=now(), check_note=$2 WHERE id=$1")
        .bind(id)
        .bind(note)
        .execute(&mut **tx)
        .await?;
    if pass {
        ledger(tx, c.id, Some(id), "creator_pay", k.creator_pay()).await?;
        let fee = k.unit_price_minor - k.creator_pay();
        ledger(tx, c.id, Some(id), "platform_fee", fee).await?;
    }
    let to = if pass {
        "verified"
    } else {
        "failed_verification"
    };
    go_creator(tx, c.id, id, ("published", to), note, ctx.user_id).await
}

async fn ledger(
    tx: &mut Tx<'_>,
    campaign: Uuid,
    creator: Option<Uuid>,
    kind: &str,
    amount: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO campaign_ledger (id, campaign_id, campaign_creator_id, kind, amount_minor) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(Uuid::new_v4())
    .bind(campaign)
    .bind(creator)
    .bind(kind)
    .bind(amount)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

// ---------------- pause, cancel, close ----------------

pub async fn change_state(pool: &PgPool, ctx: &AuthCtx, id: Uuid, m: Move) -> Result<(), ApiError> {
    let why = text("reason", &m.reason, 300)?;
    match m.action.as_str() {
        "pause" | "resume" => ctx.require_write()?,
        "cancel" | "close" => ctx.require_owner()?, // both pay out and end the campaign
        _ => {
            return Err(ApiError::bad_request(
                "action must be pause, resume, cancel or close",
            ))
        }
    }
    let mut tx = pool.begin().await?;
    let mut c = find(&mut tx, ctx, id).await?;
    let who = Some(ctx.user_id);
    if ["closed", "cancelled"].contains(&c.status.as_str()) {
        return Err(wrong_state(&c.status, "this"));
    }
    match m.action.as_str() {
        "pause" => {
            if c.status == "paused" {
                return Err(wrong_state(&c.status, "a pause"));
            }
            event(&mut tx, id, None, Some(&c.status), "paused", &why, who).await?;
            sqlx::query("UPDATE campaigns SET paused_from=status, status='paused', updated_at=now() WHERE id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        "resume" => {
            let Some(back) = c.paused_from.clone() else {
                return Err(wrong_state(&c.status, "resuming"));
            };
            event(&mut tx, id, None, Some("paused"), &back, &why, who).await?;
            sqlx::query("UPDATE campaigns SET status=paused_from, paused_from=NULL, updated_at=now() WHERE id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        "close" => {
            expect(&c, &["settling"], "closing")?;
            settle(&mut tx, ctx, id).await?;
            go(&mut tx, &mut c, "closed", &why, who).await?;
        }
        _ => {
            let out: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM campaign_creators WHERE campaign_id=$1 AND status = 'published'",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if out > 0 {
                return Err(ApiError::conflict(
                    "posts_unchecked",
                    format!("{out} posts are out and not checked yet; check them so their creators are paid"),
                ));
            }
            governance::supersede_requests(&mut tx, id).await?;
            let working: Vec<(Uuid, String)> = sqlx::query_as(
                "SELECT id, status FROM campaign_creators WHERE campaign_id=$1
                    AND status IN ('offered', 'drafting', 'submitted', 'changes_requested', 'approved')",
            )
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
            for (x, was) in working {
                governance::supersede_requests(&mut tx, x).await?;
                go_creator(&mut tx, id, x, (&was, "dropped"), &why, ctx.user_id).await?;
            }
            settle(&mut tx, ctx, id).await?;
            sqlx::query("UPDATE campaigns SET paused_from=NULL, status='cancelled' WHERE id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            event(&mut tx, id, None, Some(&c.status), "cancelled", &why, who).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Mark checked posts as paid and give back what was not used. After this the ledger adds up to zero.
/// A post in dispute is left as it is.
async fn settle(tx: &mut Tx<'_>, ctx: &AuthCtx, id: Uuid) -> Result<(), ApiError> {
    let done: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM campaign_creators WHERE campaign_id=$1 AND status = 'verified'",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    for x in done {
        let why = "Practice payment; no money moved";
        go_creator(tx, id, x, ("verified", "paid"), why, ctx.user_id).await?;
    }
    let (held, left): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE kind = 'hold'),
                COALESCE(sum(CASE WHEN kind IN ('hold', 'returned') THEN amount_minor ELSE -amount_minor END), 0)::bigint
           FROM campaign_ledger WHERE campaign_id=$1",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    if held > 0 {
        ledger(tx, id, None, "refund", left).await?;
    }
    Ok(())
}

// ---------------- reading ----------------

pub async fn list(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<Value>, ApiError> {
    Ok(sqlx::query_scalar(
        "SELECT jsonb_build_object('id', c.id, 'name', c.name, 'brand', b.name, 'status', c.status, 'demo', c.demo,
                'industry', c.intent->>'industry', 'updated_at', c.updated_at,
                'posts', (SELECT (d.body->>'posts')::int FROM campaign_documents d
                           WHERE d.campaign_id = c.id AND d.kind = 'contract' ORDER BY d.version DESC LIMIT 1),
                'verified', (SELECT count(*) FROM campaign_creators x
                              WHERE x.campaign_id = c.id AND x.status IN ('verified', 'paid')))
           FROM campaigns c JOIN brands b ON b.id = c.brand_id
          WHERE c.workspace_id=$1 ORDER BY c.created_at DESC LIMIT 200",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

/// The money of every funded campaign, checked again from the contract and the state of each post.
pub async fn finance(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<Value>, ApiError> {
    ctx.require_owner()?;
    // shortcut: every funded campaign in one list; add pages when a workspace has some hundreds.
    Ok(sqlx::query_scalar(
        "SELECT jsonb_build_object('id', c.id, 'name', c.name, 'brand', b.name, 'status', c.status, 'demo', c.demo,
                'hold_minor', m.hold, 'creator_pay_minor', m.creator_pay, 'platform_fee_minor', m.platform_fee,
                'refund_minor', m.refund, 'frozen_minor', m.frozen,
                'matches', COALESCE(m.hold = k.posts * k.price
                  AND CASE WHEN c.status IN ('closed', 'cancelled')
                       THEN m.hold = m.creator_pay + m.platform_fee + m.refund
                            AND (SELECT sum(CASE WHEN l.kind IN ('hold', 'returned') THEN l.amount_minor ELSE -l.amount_minor END)
                                   FROM campaign_ledger l WHERE l.campaign_id = c.id) = 0
                       ELSE m.refund = 0 AND m.hold >= m.creator_pay + m.platform_fee END
                  AND NOT EXISTS (
                    SELECT 1 FROM campaign_creators x
                      LEFT JOIN campaign_ledger l ON l.campaign_creator_id = x.id
                     WHERE x.campaign_id = c.id GROUP BY x.id, x.status
                    HAVING (x.status IN ('verified', 'disputed', 'paid')) IS DISTINCT FROM
                             (count(*) FILTER (WHERE l.kind = 'creator_pay') > count(*) FILTER (WHERE l.kind = 'returned'))
                        OR bool_or(l.kind = 'creator_pay' AND l.amount_minor <> k.pay)
                        OR bool_or(l.kind = 'platform_fee' AND l.amount_minor <> k.price - k.pay)
                        OR bool_or(l.kind = 'returned' AND l.amount_minor <> k.price)
                        OR count(*) FILTER (WHERE l.kind = 'creator_pay') <> count(*) FILTER (WHERE l.kind = 'platform_fee')
                  ), false))
           FROM campaigns c JOIN brands b ON b.id = c.brand_id JOIN campaign_money m ON m.campaign_id = c.id
           LEFT JOIN LATERAL (
             SELECT (d.body->>'posts')::bigint AS posts, (d.body->>'unit_price_minor')::bigint AS price,
                    (d.body->>'unit_price_minor')::bigint * (d.body->>'creator_share_percent')::bigint / 100 AS pay
               FROM campaign_documents d
              WHERE d.campaign_id = c.id AND d.kind = 'contract' AND d.approved_at IS NOT NULL
              ORDER BY d.version DESC LIMIT 1) k ON true
          WHERE c.workspace_id=$1 ORDER BY c.created_at DESC",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

/// Everything one campaign page shows. Contact details are never part of it.
pub async fn get(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Value, ApiError> {
    let head: Option<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('id', c.id, 'name', c.name, 'brand', b.name, 'intent', c.intent, 'status', c.status,
                'paused_from', c.paused_from, 'demo', c.demo, 'created_at', c.created_at, 'updated_at', c.updated_at,
                'brief_run', (SELECT jsonb_build_object('id', r.id, 'status', r.status, 'output', r.output, 'error', r.error)
                                FROM skill_runs r WHERE r.id = c.brief_run_id))
           FROM campaigns c JOIN brands b ON b.id = c.brand_id WHERE c.id=$1 AND c.workspace_id=$2",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?;
    let mut out = head.ok_or_else(ApiError::not_found)?;
    let parts: Value = sqlx::query_scalar(
        "SELECT jsonb_build_object(
           'documents', (SELECT COALESCE(jsonb_object_agg(d.kind, jsonb_build_object('version', d.version, 'body', d.body,
                                  'approved_at', d.approved_at, 'created_at', d.created_at)), '{}')
              FROM (SELECT DISTINCT ON (kind) * FROM campaign_documents WHERE campaign_id=$1 ORDER BY kind, version DESC) d),
           'requests', (SELECT COALESCE(jsonb_agg(jsonb_build_object('id', r.id, 'action', r.action, 'subject_id', r.subject_id,
                                  'action_digest', r.action_digest, 'expires_at', r.expires_at, 'expired', r.expires_at <= now())
                                  ORDER BY r.created_at), '[]')
              FROM approval_requests r WHERE r.workspace_id=$2 AND r.status = 'pending' AND (r.subject_id = $1
                OR r.subject_id IN (SELECT id FROM campaign_creators WHERE campaign_id=$1))),
           'creators', (SELECT COALESCE(jsonb_agg(jsonb_build_object('id', x.id, 'name', c.display_name, 'city', c.city,
                                  'state', c.state, 'tier', c.tier, 'followers', c.followers, 'handle', a.handle,
                                  'score', x.score, 'reasons', x.reasons, 'status', x.status,
                                  'offer_expires_at', x.offer_expires_at, 'post_url', x.post_url,
                                  'published_at', x.published_at, 'checked_at', x.checked_at, 'check_note', x.check_note,
                                  'draft', d.draft) ORDER BY x.score DESC, c.followers DESC NULLS LAST, x.id), '[]')
              FROM campaign_creators x JOIN campaigns m ON m.id = x.campaign_id
              LEFT JOIN creators c ON c.id = x.creator_id
              LEFT JOIN LATERAL (SELECT handle FROM creator_accounts WHERE creator_id = c.id
                   AND platform = m.intent->>'platform' ORDER BY followers DESC NULLS LAST, handle LIMIT 1) a ON true
              LEFT JOIN LATERAL (SELECT jsonb_build_object('version', version, 'caption', body->>'caption',
                   'media_url', body->>'media_url', 'problems', problems, 'approved_at', approved_at) AS draft
                   FROM campaign_drafts WHERE campaign_creator_id = x.id ORDER BY version DESC LIMIT 1) d ON true
             WHERE x.campaign_id=$1),
           'events', (SELECT COALESCE(jsonb_agg(jsonb_build_object('from', e.from_status, 'to', e.to_status, 'reason', e.reason,
                                  'creator_id', e.campaign_creator_id, 'by', u.display_name, 'at', e.at) ORDER BY e.id DESC), '[]')
              FROM campaign_events e LEFT JOIN users u ON u.id = e.actor WHERE e.campaign_id=$1),
           'report', (SELECT jsonb_build_object(
                'hold_minor', COALESCE(m.hold, 0), 'creator_pay_minor', COALESCE(m.creator_pay, 0),
                'platform_fee_minor', COALESCE(m.platform_fee, 0), 'refund_minor', COALESCE(m.refund, 0),
                'frozen_minor', COALESCE(m.frozen, 0))
              FROM (SELECT 1) one LEFT JOIN campaign_money m ON m.campaign_id=$1)
             || (SELECT jsonb_build_object(
                'offered', count(*) FILTER (WHERE offer_expires_at IS NOT NULL),
                'accepted', (SELECT count(DISTINCT campaign_creator_id) FROM campaign_events
                              WHERE campaign_id=$1 AND to_status = 'accepted'),
                'published', count(*) FILTER (WHERE published_at IS NOT NULL),
                'verified', count(*) FILTER (WHERE status IN ('verified', 'paid')),
                'failed', count(*) FILTER (WHERE status = 'failed_verification')) FROM campaign_creators WHERE campaign_id=$1))",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_one(pool)
    .await?;
    for (k, v) in parts.as_object().into_iter().flatten() {
        out[k] = v.clone();
    }
    out["can"] = json!({
        "work": ctx.role.can_write(),
        "end": ctx.role == Role::Owner,
        "check": team::require_duty(pool, ctx, team::CREATOR_OPS).await.is_ok(),
        "decide": decides(pool, ctx, "campaign.plan").await?,
        "decide_drafts": decides(pool, ctx, "campaign.draft").await?,
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn the_campaign_is_as_far_as_its_slowest_creator() {
        for (creators, expected) in [
            (&["offered", "drafting"][..], "outreach"),
            (&["declined", "verified"], "outreach"),
            (&["drafting", "submitted"], "review_pending"),
            (&["drafting", "published"], "in_production"),
            (&["changes_requested", "approved"], "in_production"),
            (&["approved", "verified"], "live"),
            (&["published", "failed_verification"], "measuring"),
            (
                &["verified", "failed_verification", "dropped", "shortlisted"],
                "settling",
            ),
        ] {
            assert_eq!(stage(&s(creators), 2).0, expected, "{creators:?}");
        }
    }

    #[test]
    fn a_draft_is_checked_against_the_brief() {
        let b = Brief {
            text: "x".into(),
            disclosure: "#ad".into(),
            must_say: s(&["DEMO Serum"]),
            must_avoid: s(&["cures"]),
        };
        assert!(draft_problems(&b, "#ad My week with demo serum").is_empty());
        assert_eq!(draft_problems(&b, "DEMO Serum #adventure").len(), 1);
        let late = format!("DEMO Serum {} #ad", "x".repeat(130));
        assert_eq!(draft_problems(&b, &late).len(), 1);
        assert_eq!(draft_problems(&b, "It cures everything").len(), 3);
        assert!(contains_label("विज्ञापन #ad", "#ad"));
    }

    #[test]
    fn one_post_has_one_link() {
        let ok = |p, u| post_link(p, u).unwrap();
        for u in [
            "https://www.instagram.com/reel/AbC/?utm=1",
            "https://instagram.com/demo.name/p/AbC",
        ] {
            assert_eq!(ok("instagram", u), "https://instagram.com/p/AbC");
        }
        let yt = "https://youtube.com/watch?v=Xy1";
        for u in [
            "https://youtu.be/Xy1?t=3",
            "https://www.youtube.com/shorts/Xy1",
            "https://m.youtube.com/watch?a=b&v=Xy1",
        ] {
            assert_eq!(ok("youtube", u), yt);
        }
        for (p, u) in [
            ("instagram", "http://instagram.com/reel/a"),
            ("instagram", "https://instagram.com.evil.example/reel/a"),
            ("instagram", "https://instagram.com/demo.name"),
            ("instagram", "https://youtu.be/a"),
            ("youtube", "https://youtube.com/@name"),
            ("facebook", "https://user@facebook.com/x"),
        ] {
            assert!(post_link(p, u).is_err(), "{u}");
        }
    }

    #[test]
    fn money_splits_to_the_paisa_and_a_high_price_is_left_out() {
        let k = Contract {
            posts: 3,
            unit_price_minor: 99_999,
            creator_share_percent: 70,
            window_days: 7,
        };
        assert_eq!((k.total(), k.creator_pay()), (299_997, 69_999));
        let i = Intent {
            industry: "d2c".into(),
            goal: "g".into(),
            product: "p".into(),
            audience: String::new(),
            platform: "instagram".into(),
            languages: s(&["hi"]),
            niches: vec![],
            places: s(&["pune"]),
            budget_minor: 300_000,
        };
        let mut c = Candidate {
            id: Uuid::nil(),
            city: Some("Pune".into()),
            state: None,
            languages: s(&["hi"]),
            niches: vec![],
            followers: None,
            tier: None,
            rate_min_minor: Some(50_000),
        };
        assert_eq!(fit(&i, k.creator_pay(), &c).unwrap().0, 100);
        c.city = None;
        c.rate_min_minor = None;
        assert_eq!(fit(&i, k.creator_pay(), &c).unwrap().0, 70);
        c.languages = s(&["ta"]);
        assert!(fit(&i, k.creator_pay(), &c).is_none());
        c.languages = s(&["hi"]);
        c.rate_min_minor = Some(70_000);
        assert!(fit(&i, k.creator_pay(), &c).is_none());
    }
}
