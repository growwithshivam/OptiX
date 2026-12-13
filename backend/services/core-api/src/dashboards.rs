//! Optivon AIx role dashboards (spec 03 and section 10): one screen per role, each number with its
//! formula, source, target and earlier period. A number nothing measures yet is listed with what it
//! needs, and a share of nothing is empty. Neither is ever shown as zero.

use std::collections::HashMap;

use chrono::{DateTime, Datelike, Days, FixedOffset, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::{AuthCtx, Role};
use crate::config::Config;
use crate::error::ApiError;
use crate::team;

/// Key, name, and the numbers on the role's screen, most important first.
#[rustfmt::skip]
const ROLES: [(&str, &str, &[&str]); 8] = [
    ("founder", "Founder", &["published", "spend", "cost_per_post", "budget_used", "approval_rate", "contracts_active",
        "checks_passed", "creators_ready", "demo_requests", "mrr", "gross_margin", "gmv", "take_rate", "client_retention"]),
    ("brand", "Brand", &["delivery", "verified_posts", "leads", "views", "engagement", "budget_used", "backlog", "cost_per_lead",
        "roas", "cac", "revenue", "follower_growth"]),
    ("creator", "Creator", &["published", "on_time", "overdue", "approval_rate", "engagement", "watch_time", "leads",
        "cost_per_post", "retention_3s", "completion"]),
    ("creator_ops", "Creator Ops", &["creators_total", "creators_ready", "creators_waiting", "consent", "creators_new",
        "import_rejects", "contact_views", "acceptance", "verified_posts", "fraud_excluded"]),
    ("brand_growth", "Brand Growth", &["contracts_active", "delivery", "backlog", "approval_wait", "approval_rate",
        "checks_passed", "client_retention", "satisfaction"]),
    ("marketer", "Performance Marketer", &["leads", "cost_per_lead", "views", "engagement", "experiments",
        "paying_customers", "roas", "cac", "ctr", "landing_conversion", "ltv_cac", "trial_to_paid"]),
    ("fde", "Forward Deployed Engineer", &["first_value", "agent_success", "job_success", "live_channels", "backlog",
        "sla", "csat", "demo_to_paid"]),
    ("devops", "DevOps", &["job_success", "agent_success", "failed_tasks", "retried", "stage_p95", "queue_age", "spend",
        "uptime", "api_p95", "recovery", "deploy_success"]),
];

struct Def {
    key: &'static str,
    label: &'static str,
    /// count, percent, inr (paise), hours or seconds
    unit: &'static str,
    higher_is_better: bool,
    /// The spec's proposal; an owner's own target wins.
    proposed: Option<f64>,
    /// The target is for 30 days and shrinks or grows with the period.
    monthly: bool,
    /// The state right now, whatever the period; it has no earlier period.
    now: bool,
    formula: &'static str,
    source: &'static str,
}

const UP: bool = true;
const DOWN: bool = false;

const fn d(
    key: &'static str,
    label: &'static str,
    unit: &'static str,
    higher_is_better: bool,
    proposed: Option<f64>,
    formula: &'static str,
    source: &'static str,
) -> Def {
    Def {
        key,
        label,
        unit,
        higher_is_better,
        proposed,
        monthly: false,
        now: false,
        formula,
        source,
    }
}
const fn monthly(mut x: Def) -> Def {
    x.monthly = true;
    x
}
const fn now(mut x: Def) -> Def {
    x.now = true;
    x
}

#[rustfmt::skip]
const MEASURED: &[Def] = &[
    monthly(d("published", "Posts published", "count", UP, Some(20.0), "Posts that went out in this period", "Publishing queue")),
    d("on_time", "On time", "percent", UP, Some(95.0), "Planned videos published on or before their day / planned videos published", "Calendar and publishing queue"),
    d("overdue", "Overdue", "count", DOWN, Some(0.0), "Planned days that have passed without a published video", "Calendar"),
    d("approval_rate", "Approval rate", "percent", UP, Some(90.0), "Approved versions / versions somebody decided on", "Approvals"),
    d("approval_wait", "Wait for approval", "hours", DOWN, Some(24.0), "Median time from ready for review to a decision", "Approvals"),
    d("views", "Views", "count", UP, None, "Views in the latest reading of each post published in this period", "Post analytics"),
    d("engagement", "Engagement", "percent", UP, Some(4.0), "Likes, comments, shares and saves / views (views, not impressions)", "Post analytics"),
    d("watch_time", "Average watch time", "seconds", UP, None, "Average seconds watched, weighted by views", "Post analytics"),
    d("leads", "Leads from videos", "count", UP, None, "Recorded leads whose campaign code belongs to a video", "Lead events"),
    d("cost_per_lead", "Cost per lead", "inr", DOWN, None, "AI and media cost / leads from videos. Advertising is not included", "Usage ledger and lead events"),
    d("spend", "AI and media cost", "inr", DOWN, None, "Every charged model, voice and render call", "Usage ledger"),
    d("cost_per_post", "Cost per post", "inr", DOWN, None, "AI and media cost / posts published", "Usage ledger and publishing queue"),
    d("budget_used", "Budget used", "percent", DOWN, Some(100.0), "AI and media cost / monthly limit, scaled to this period", "Usage ledger"),
    now(d("contracts_active", "Outcome contracts running", "count", UP, None, "Contracts that are active now", "Outcome contracts")),
    d("delivery", "Delivery", "percent", UP, Some(95.0), "Approved videos so far / videos promised, for contracts running in this period", "Outcome contracts"),
    d("checks_passed", "Outcome checks passed", "percent", UP, Some(95.0), "Passed checks / checks with a clear answer", "Contract verification"),
    monthly(d("experiments", "Experiments", "count", UP, Some(4.0), "Improvement rounds started on outcome contracts", "Optimisation cycles")),
    now(d("backlog", "Waiting for a decision", "count", DOWN, Some(0.0), "Videos and requests that need a person now", "Approvals")),
    d("job_success", "Pipeline success", "percent", UP, Some(99.0), "Stages that succeeded / stages that finished", "Task queue"),
    d("agent_success", "Agent success", "percent", UP, Some(99.0), "Agent runs that succeeded / agent runs that finished", "Agent runs"),
    d("failed_tasks", "Failed stages", "count", DOWN, Some(0.0), "Stages that failed after every retry", "Task queue"),
    d("retried", "Needed a retry", "percent", DOWN, None, "Finished stages that took more than one attempt / finished stages", "Task queue"),
    d("stage_p95", "Stage time, slowest 5%", "seconds", DOWN, None, "95 of 100 stages finish within this time, waiting included", "Task queue"),
    now(d("queue_age", "Oldest waiting task", "seconds", DOWN, Some(60.0), "How long the oldest ready task has waited", "Task queue")),
    d("first_value", "Time to first approved video", "hours", DOWN, Some(48.0), "Median time from adding a channel to its first approved video, for channels added in this period", "Creators and approvals"),
    now(d("live_channels", "Live channels connected", "count", UP, None, "Channels that can really post", "Integrations")),
    now(d("creators_total", "Creators in the directory", "count", UP, None, "Everyone in the creator directory", "Creator directory")),
    now(d("creators_ready", "Creators ready for campaigns", "count", UP, None, "Reviewed, with recorded consent", "Creator directory")),
    now(d("creators_waiting", "Waiting for review", "count", DOWN, Some(0.0), "Imported and not reviewed yet", "Creator directory")),
    now(d("consent", "Consent on record", "percent", UP, Some(100.0), "Creators with recorded consent / all creators", "Creator directory")),
    d("creators_new", "Creators added", "count", UP, None, "Added to the directory in this period", "Creator directory"),
    d("import_rejects", "Import rows left out", "percent", DOWN, None, "Rejected rows / rows imported", "Creator imports"),
    d("contact_views", "Contact details opened", "count", DOWN, None, "Times somebody looked at a phone number or email", "Audit log"),
    d("acceptance", "Offers accepted", "percent", UP, Some(40.0), "Accepted offers / offers answered or run out, by creators in brand campaigns", "Campaigns"),
    d("verified_posts", "Posts verified", "count", UP, None, "Campaign posts checked as live and labelled as paid. The check is made by hand", "Campaigns"),
    d("demo_requests", "Demo requests", "count", UP, None, "People who asked for a demo on the public page", "Demo requests"),
];

/// Numbers the spec asks for that nothing can measure yet, and what each one needs.
#[rustfmt::skip]
const NEEDS: &[(&str, &str, &str)] = &[
    ("mrr", "Monthly recurring revenue", "Paid plans. Razorpay is not connected yet."),
    ("gross_margin", "Gross margin", "Revenue. Razorpay is not connected yet."),
    ("gmv", "Brand spend on campaigns", "Campaign payments. Razorpay is not connected yet."),
    ("take_rate", "Our share of campaign spend", "Campaign payments and creator payouts."),
    ("client_retention", "Client retention", "Paying clients over at least two months."),
    ("satisfaction", "Client satisfaction", "A short survey after each delivery."),
    ("roas", "Return on ad spend", "An ad account and store orders (Meta, Shopify)."),
    ("cac", "Cost to win a customer", "An ad account and store orders (Meta, Shopify)."),
    ("revenue", "Attributed revenue", "Store orders (Shopify or WooCommerce)."),
    ("follower_growth", "Follower growth", "A connected Instagram or YouTube channel."),
    ("retention_3s", "Watched past 3 seconds", "Instagram or YouTube insights from a connected channel."),
    ("completion", "Watched to the end", "Instagram or YouTube insights from a connected channel."),
    ("fraud_excluded", "Results excluded as fraud", "Campaign results and the fraud check."),
    ("paying_customers", "New paying customers", "Store orders or paid plans."),
    ("ctr", "Click-through rate", "An ad account (Meta)."),
    ("landing_conversion", "Landing page conversion", "Visitor counts for the public page."),
    ("ltv_cac", "Customer value against cost", "Several months of orders and ad spend."),
    ("trial_to_paid", "Trials that became customers", "Paid plans."),
    ("sla", "Answered in time", "A support inbox."),
    ("csat", "Support satisfaction", "A support inbox."),
    ("demo_to_paid", "Demos that became customers", "Paid plans."),
    ("uptime", "Uptime", "An outside monitor, once the platform is hosted."),
    ("api_p95", "API response time", "Request timing from the hosted platform."),
    ("recovery", "Recovery time", "An incident log."),
    ("deploy_success", "Deployment success", "Release records from the hosted platform."),
];

fn def(key: &str) -> Option<&'static Def> {
    MEASURED.iter().find(|x| x.key == key)
}

/// A value, and whether demo or simulated data is part of it.
type Values = HashMap<&'static str, (Option<f64>, bool)>;

fn share(part: i64, whole: i64) -> Option<f64> {
    (whole > 0).then(|| part as f64 / whole as f64 * 100.0)
}

fn per(x: Option<f64>, y: Option<f64>) -> Option<f64> {
    match (x, y) {
        (Some(x), Some(y)) if y > 0.0 => Some(x / y),
        _ => None,
    }
}

#[derive(Debug, Deserialize)]
pub struct Period {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    brand_id: Option<Uuid>,
}

#[derive(Clone, Copy)]
struct Span {
    from: NaiveDate,
    to: NaiveDate,
}

impl Span {
    fn days(self) -> u64 {
        (self.to - self.from).num_days() as u64 + 1
    }
    fn before(self) -> Span {
        let n = Days::new(self.days());
        Span {
            from: self.from - n,
            to: self.to - n,
        }
    }
    /// Days are Indian days; the database keeps UTC.
    fn utc(self) -> (DateTime<Utc>, DateTime<Utc>) {
        let at = |day: NaiveDate| {
            ist()
                .from_local_datetime(&day.and_time(NaiveTime::MIN))
                .unwrap() // a fixed offset has no gaps
                .to_utc()
        };
        (at(self.from), at(self.to + Days::new(1)))
    }
}

fn ist() -> FixedOffset {
    FixedOffset::east_opt(19800).unwrap()
}

pub fn today() -> NaiveDate {
    Utc::now().with_timezone(&ist()).date_naive()
}

fn span(p: &Period, today: NaiveDate) -> Result<Span, ApiError> {
    let to = p.to.unwrap_or(today);
    let from = p.from.unwrap_or_else(|| to.with_day(1).unwrap());
    let s = Span { from, to };
    if from > to || from.year() < 2000 || to.year() > 2100 || s.days() > 366 {
        return Err(ApiError::bad_request(
            "choose a period of 1 to 366 days that ends after it starts",
        ));
    }
    Ok(s)
}

pub async fn show(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    role: &str,
    p: Period,
) -> Result<Value, ApiError> {
    let &(key, name, metrics) = ROLES
        .iter()
        .find(|r| r.0 == role)
        .ok_or_else(ApiError::not_found)?;
    if ctx.role != Role::Owner && !team::duties(pool, ctx).await?.iter().any(|x| x == key) {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            "duty_required",
            "a workspace owner has to give you this role on the Team page",
        ));
    }
    let today = today();
    let s = span(&p, today)?;
    let ws = ctx.workspace_id;
    if let Some(b) = p.brand_id {
        let known: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM brands WHERE id=$1 AND workspace_id=$2)",
        )
        .bind(b)
        .bind(ws)
        .fetch_one(pool)
        .await?;
        if !known {
            return Err(ApiError::not_found());
        }
    }
    let values = measure(pool, cfg, ws, p.brand_id, s, today).await?;
    let earlier = measure(pool, cfg, ws, p.brand_id, s.before(), today).await?;
    let own: Vec<(String, f64)> = sqlx::query_as(
        "SELECT DISTINCT ON (metric) metric, target FROM kpi_targets
          WHERE workspace_id=$1 AND effective_from <= $2
          ORDER BY metric, effective_from DESC, created_at DESC",
    )
    .bind(ws)
    .bind(s.to)
    .fetch_all(pool)
    .await?;
    let own: HashMap<String, f64> = own.into_iter().collect();

    let home = ws == cfg.home_workspace();
    let (mut kpis, mut unmeasured) = (vec![], vec![]);
    for m in metrics.iter().filter(|m| home || **m != "demo_requests") {
        let Some(x) = def(m) else {
            if let Some((k, label, needs)) = NEEDS.iter().find(|n| n.0 == *m) {
                unmeasured.push(json!({"key": k, "label": label, "needs": needs}));
            }
            continue;
        };
        let (value, demo) = values.get(x.key).copied().unwrap_or((None, false));
        let previous = earlier.get(x.key).and_then(|v| v.0).filter(|_| !x.now);
        let target = own.get(x.key).copied().or(x.proposed);
        let scale = if x.monthly {
            s.days() as f64 / 30.0
        } else {
            1.0
        };
        kpis.push(json!({
            "key": x.key, "label": x.label, "unit": x.unit, "higher_is_better": x.higher_is_better,
            "value": value, "previous": previous, "demo": demo, "now": x.now,
            "target": target, "target_for_period": target.map(|t| t * scale),
            "target_is_proposal": !own.contains_key(x.key), "monthly_target": x.monthly,
            "formula": x.formula, "source": x.source,
        }));
    }
    Ok(json!({
        "role": key, "name": name, "from": s.from, "to": s.to,
        "previous_from": s.before().from, "previous_to": s.before().to,
        "measured_at": Utc::now(), "kpis": kpis, "unmeasured": unmeasured,
        "series": series(pool, ws, p.brand_id, key, s).await?,
        "attention": attention(pool, ws, p.brand_id, key, today, home).await?,
    }))
}

async fn measure(
    pool: &PgPool,
    cfg: &Config,
    ws: Uuid,
    brand: Option<Uuid>,
    s: Span,
    today: NaiveDate,
) -> Result<Values, sqlx::Error> {
    let (a, b) = s.utc();
    let mut v = Values::new();
    macro_rules! row {
        ($sql:expr) => {
            sqlx::query_as($sql)
                .bind(ws)
                .bind(brand)
                .bind(a)
                .bind(b)
                .fetch_one(pool)
                .await?
        };
    }

    type Posts = (
        i64,
        bool,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        Option<f64>,
    );
    let (posts, demo, views, reactions, watched, watched_views): Posts = row!(
        "WITH p AS (
           SELECT p.synthetic, (SELECT s.metrics FROM analytics_snapshots s WHERE s.post_id = p.id
                                 ORDER BY s.observed_at DESC LIMIT 1) AS m
             FROM published_posts p JOIN content_jobs j ON j.id = p.job_id
            WHERE p.workspace_id=$1 AND ($2::uuid IS NULL OR j.brand_id=$2)
              AND p.published_at >= $3 AND p.published_at < $4)
         SELECT count(*), COALESCE(bool_or(synthetic), false), sum((m->>'views')::float8),
                sum(COALESCE((m->>'likes')::float8, 0) + COALESCE((m->>'comments')::float8, 0)
                  + COALESCE((m->>'shares')::float8, 0) + COALESCE((m->>'saves')::float8, 0))
                  FILTER (WHERE m ? 'views'),
                sum((m->>'avg_view_seconds')::float8 * (m->>'views')::float8),
                sum((m->>'views')::float8) FILTER (WHERE m ? 'avg_view_seconds')
           FROM p"
    );
    let posts = Some(posts as f64);
    v.insert("published", (posts, demo));
    v.insert("views", (views, demo));
    v.insert(
        "engagement",
        (per(reactions, views).map(|r| r * 100.0), demo),
    );
    v.insert("watch_time", (per(watched, watched_views), demo));

    let (done, on_time, overdue): (i64, i64, i64) = sqlx::query_as(
        "WITH e AS (
           SELECT c.slot_date, (SELECT min((p.published_at AT TIME ZONE 'Asia/Kolkata')::date)
                                  FROM published_posts p WHERE p.job_id = c.job_id) AS done
             FROM calendar_entries c
            WHERE c.workspace_id=$1 AND ($2::uuid IS NULL OR c.brand_id=$2)
              AND c.slot_date BETWEEN $3 AND $4)
         SELECT count(done), count(*) FILTER (WHERE done <= slot_date),
                count(*) FILTER (WHERE done IS NULL AND slot_date < $5) FROM e",
    )
    .bind(ws)
    .bind(brand)
    .bind(s.from)
    .bind(s.to)
    .bind(today)
    .fetch_one(pool)
    .await?;
    v.insert("on_time", (share(on_time, done), demo));
    v.insert("overdue", (Some(overdue as f64), false));

    let (decided, approved, wait): (i64, i64, Option<f64>) = row!(
        "SELECT count(*), count(*) FILTER (WHERE a.decision = 'approved'),
                percentile_cont(0.5) WITHIN GROUP (ORDER BY EXTRACT(EPOCH FROM a.created_at -
                  (SELECT max(e.created_at) FROM job_events e WHERE e.job_id = a.job_id
                      AND e.event_type = 'job.awaiting_approval' AND e.created_at <= a.created_at))::float8) / 3600
           FROM approvals a JOIN content_jobs j ON j.id = a.job_id
          WHERE a.workspace_id=$1 AND ($2::uuid IS NULL OR j.brand_id=$2)
            AND a.created_at >= $3 AND a.created_at < $4"
    );
    v.insert("approval_rate", (share(approved, decided), false));
    v.insert("approval_wait", (wait, false));

    // Agent runs outside a video have no channel, so they count only when no channel is chosen.
    let (spend, cap): (i64, Option<i64>) = row!(
        "SELECT COALESCE(sum(u.amount_minor), 0)::bigint,
                (SELECT monthly_budget_minor FROM brands WHERE id=$2 AND workspace_id=$1)
           FROM usage_ledger u LEFT JOIN content_jobs j ON j.id = u.job_id
          WHERE u.workspace_id=$1 AND u.studio_user IS NULL AND u.kind = 'actual' AND ($2::uuid IS NULL OR j.brand_id=$2)
            AND u.created_at >= $3 AND u.created_at < $4"
    );
    let mock = cfg.mock_providers;
    let spend = Some(spend as f64);
    let cap = brand.map_or(Some(cfg.workspace_budget_minor(ws)), |_| cap);
    let cap = cap.map(|c| c as f64 * s.days() as f64 / 30.0);
    v.insert("spend", (spend, mock));
    v.insert("cost_per_post", (per(spend, posts), mock || demo));
    v.insert("budget_used", (per(spend, cap).map(|r| r * 100.0), mock));

    // When no lead was ever recorded, the count is unknown, not zero.
    let (ever, leads): (bool, i64) = row!(
        "SELECT EXISTS (SELECT 1 FROM lead_events WHERE workspace_id=$1),
                (SELECT count(*) FROM lead_events l JOIN content_jobs j ON j.id = l.job_id
                  WHERE l.workspace_id=$1 AND ($2::uuid IS NULL OR j.brand_id=$2)
                    AND l.occurred_at >= $3 AND l.occurred_at < $4)"
    );
    let leads = ever.then_some(leads as f64);
    v.insert("leads", (leads, false));
    v.insert("cost_per_lead", (per(spend, leads), mock));

    let (active, promised, delivered): (i64, Option<f64>, Option<f64>) = row!(
        "WITH c AS (
           SELECT c.status = 'active' AS active, (v.spec->>'approved_videos')::float8 AS promised,
                  c.started_at < $4 AND (c.ends_at IS NULL OR c.ends_at >= $3) AND c.status <> 'cancelled' AS counts,
                  (SELECT count(DISTINCT j.id) FROM plan_nodes n JOIN content_jobs j ON j.id = n.job_id
                    WHERE n.run_id = c.run_id AND j.status IN ('APPROVED','SCHEDULED','PUBLISHED'))::float8 AS done
             FROM result_contracts c
             JOIN contract_versions v ON v.contract_id = c.id
                  AND v.version = COALESCE(c.approved_version, c.current_version)
            WHERE c.workspace_id=$1 AND ($2::uuid IS NULL OR v.spec->>'brand_id' = $2::text))
         SELECT count(*) FILTER (WHERE active), sum(promised) FILTER (WHERE counts),
                sum(LEAST(promised, done)) FILTER (WHERE counts)
           FROM c"
    );
    v.insert("contracts_active", (Some(active as f64), false));
    v.insert(
        "delivery",
        (per(delivered, promised).map(|r| r * 100.0), mock),
    );

    let (passed, clear, rounds): (i64, i64, i64) = row!(
        "WITH r AS (
           SELECT r.outcome FROM result_verifications r JOIN result_contracts c ON c.id = r.contract_id
             JOIN contract_versions v ON v.contract_id = c.id AND v.version = r.contract_version
            WHERE c.workspace_id=$1 AND ($2::uuid IS NULL OR v.spec->>'brand_id' = $2::text)
              AND r.created_at >= $3 AND r.created_at < $4)
         SELECT (SELECT count(*) FROM r WHERE outcome = 'pass'), (SELECT count(*) FROM r WHERE outcome <> 'unknown'),
                (SELECT count(*) FROM optimization_cycles o JOIN result_contracts c ON c.id = o.contract_id
                   JOIN contract_versions v ON v.contract_id = c.id AND v.version = c.current_version
                  WHERE o.workspace_id=$1 AND ($2::uuid IS NULL OR v.spec->>'brand_id' = $2::text)
                    AND o.created_at >= $3 AND o.created_at < $4)"
    );
    v.insert("checks_passed", (share(passed, clear), mock));
    v.insert("experiments", (Some(rounds as f64), false));

    // Every campaign is a practice campaign for now, so these are always marked as demo data.
    let (yes, answered, verified): (i64, i64, i64) = row!(
        "SELECT count(*) FILTER (WHERE e.to_status = 'accepted'),
                count(*) FILTER (WHERE e.to_status IN ('accepted', 'declined', 'expired')),
                count(*) FILTER (WHERE e.to_status = 'verified' AND e.from_status = 'published'
                                   AND x.status IN ('verified', 'paid'))
           FROM campaign_events e JOIN campaigns c ON c.id = e.campaign_id
           JOIN campaign_creators x ON x.id = e.campaign_creator_id
          WHERE c.workspace_id=$1 AND ($2::uuid IS NULL OR c.brand_id=$2)
            AND e.at >= $3 AND e.at < $4"
    );
    v.insert("acceptance", (share(yes, answered), true));
    v.insert("verified_posts", (Some(verified as f64), true));

    let (ok, bad, retried, p95): (i64, i64, i64, Option<f64>) = row!(
        "WITH t AS (
           SELECT t.status, t.attempt, COALESCE(t.completed_at, t.updated_at) AS ended, t.created_at
             FROM tasks t JOIN content_jobs j ON j.id = t.job_id
            WHERE t.workspace_id=$1 AND ($2::uuid IS NULL OR j.brand_id=$2)
              AND t.status IN ('succeeded', 'failed'))
         SELECT count(*) FILTER (WHERE status = 'succeeded'), count(*) FILTER (WHERE status = 'failed'),
                count(*) FILTER (WHERE attempt > 1),
                percentile_cont(0.95) WITHIN GROUP (ORDER BY EXTRACT(EPOCH FROM ended - created_at)::float8)
                  FILTER (WHERE status = 'succeeded')
           FROM t WHERE ended >= $3 AND ended < $4"
    );
    v.insert("job_success", (share(ok, ok + bad), false));
    v.insert("failed_tasks", (Some(bad as f64), false));
    v.insert("retried", (share(retried, ok + bad), false));
    v.insert("stage_p95", (p95, false));

    let (ok, all, first): (i64, i64, Option<f64>) = row!(
        "WITH r AS (
           SELECT status FROM skill_runs WHERE workspace_id=$1 AND check_id IS NULL AND status IN ('succeeded', 'failed')
              AND finished_at >= $3 AND finished_at < $4)
         SELECT (SELECT count(*) FROM r WHERE status = 'succeeded'), (SELECT count(*) FROM r),
                (SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY EXTRACT(EPOCH FROM f.first - b.created_at)::float8) / 3600
                   FROM brands b CROSS JOIN LATERAL (
                        SELECT min(a.created_at) AS first FROM approvals a JOIN content_jobs j ON j.id = a.job_id
                         WHERE j.brand_id = b.id AND a.decision = 'approved') f
                  WHERE b.workspace_id=$1 AND ($2::uuid IS NULL OR b.id=$2) AND f.first IS NOT NULL
                    AND b.created_at >= $3 AND b.created_at < $4)"
    );
    v.insert("agent_success", (share(ok, all), false));
    v.insert("first_value", (first, false));

    let (backlog, oldest, live): (i64, f64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM content_jobs WHERE workspace_id=$1 AND ($2::uuid IS NULL OR brand_id=$2)
                    AND status = 'AWAITING_APPROVAL')
              + (SELECT count(*) FROM approval_requests WHERE workspace_id=$1 AND status = 'pending'
                    AND expires_at > now() AND $2::uuid IS NULL),
                COALESCE(EXTRACT(EPOCH FROM now() - LEAST(
                  (SELECT min(run_after) FROM tasks WHERE workspace_id=$1 AND status = 'queued' AND run_after <= now()),
                  (SELECT min(run_after) FROM skill_runs WHERE workspace_id=$1 AND status = 'queued' AND run_after <= now())
                )), 0)::float8,
                (SELECT count(*) FROM channel_accounts WHERE workspace_id=$1 AND mode = 'live')",
    )
    .bind(ws)
    .bind(brand)
    .fetch_one(pool)
    .await?;
    v.insert("backlog", (Some(backlog as f64), false));
    v.insert("queue_age", (Some(oldest.max(0.0)), false));
    v.insert("live_channels", (Some(live as f64), false));

    // The directory belongs to the workspace, not to one channel.
    type Directory = (i64, i64, i64, i64, i64, bool, i64, i64, i64, i64);
    let (total, ready, waiting, consent, new, demo, rejected, rows, opened, asked): Directory =
        sqlx::query_as(
            "SELECT count(*), count(*) FILTER (WHERE status = 'active'),
                    count(*) FILTER (WHERE status = 'pending_review'), count(consent_at),
                    count(*) FILTER (WHERE created_at >= $2 AND created_at < $3), COALESCE(bool_or(demo), false),
                    (SELECT COALESCE(sum(i.rejected), 0)::bigint FROM creator_imports i
                      WHERE i.workspace_id=$1 AND i.created_at >= $2 AND i.created_at < $3),
                    (SELECT COALESCE(sum(i.total), 0)::bigint FROM creator_imports i
                      WHERE i.workspace_id=$1 AND i.created_at >= $2 AND i.created_at < $3),
                    (SELECT count(*) FROM audit_events e WHERE e.workspace_id=$1 AND e.action = 'creator.contact_viewed'
                        AND e.created_at >= $2 AND e.created_at < $3),
                    (SELECT count(*) FROM demo_requests r WHERE r.workspace_id=$1 AND r.created_at >= $2 AND r.created_at < $3)
               FROM creators WHERE workspace_id=$1",
        )
        .bind(ws)
        .bind(a)
        .bind(b)
        .fetch_one(pool)
        .await?;
    v.insert("creators_total", (Some(total as f64), demo));
    v.insert("creators_ready", (Some(ready as f64), demo));
    v.insert("creators_waiting", (Some(waiting as f64), demo));
    v.insert("consent", (share(consent, total), demo));
    v.insert("creators_new", (Some(new as f64), demo));
    v.insert("import_rejects", (share(rejected, rows), demo));
    v.insert("contact_views", (Some(opened as f64), demo));
    v.insert("demo_requests", (Some(asked as f64), false));
    Ok(v)
}

/// The role's main number, day by day.
async fn series(
    pool: &PgPool,
    ws: Uuid,
    brand: Option<Uuid>,
    role: &str,
    s: Span,
) -> Result<Value, sqlx::Error> {
    let (label, sql) = match role {
        "devops" | "fde" => (
            "Pipeline stages finished",
            "SELECT (t.completed_at AT TIME ZONE 'Asia/Kolkata')::date, count(*) FROM tasks t
               JOIN content_jobs j ON j.id = t.job_id
              WHERE t.workspace_id=$1 AND ($2::uuid IS NULL OR j.brand_id=$2)
                AND t.completed_at >= $3 AND t.completed_at < $4 GROUP BY 1",
        ),
        "creator_ops" => (
            "Creators added",
            "SELECT (created_at AT TIME ZONE 'Asia/Kolkata')::date, count(*) FROM creators
              WHERE workspace_id=$1 AND ($2::uuid IS NULL OR true)
                AND created_at >= $3 AND created_at < $4 GROUP BY 1",
        ),
        "brand_growth" => (
            "Decisions on videos",
            "SELECT (a.created_at AT TIME ZONE 'Asia/Kolkata')::date, count(*) FROM approvals a
               JOIN content_jobs j ON j.id = a.job_id
              WHERE a.workspace_id=$1 AND ($2::uuid IS NULL OR j.brand_id=$2)
                AND a.created_at >= $3 AND a.created_at < $4 GROUP BY 1",
        ),
        _ => (
            "Posts published",
            "SELECT (p.published_at AT TIME ZONE 'Asia/Kolkata')::date, count(*) FROM published_posts p
               JOIN content_jobs j ON j.id = p.job_id
              WHERE p.workspace_id=$1 AND ($2::uuid IS NULL OR j.brand_id=$2)
                AND p.published_at >= $3 AND p.published_at < $4 GROUP BY 1",
        ),
    };
    let (a, b) = s.utc();
    let found: Vec<(NaiveDate, i64)> = sqlx::query_as(sql)
        .bind(ws)
        .bind(brand)
        .bind(a)
        .bind(b)
        .fetch_all(pool)
        .await?;
    let found: HashMap<NaiveDate, i64> = found.into_iter().collect();
    let days: Vec<NaiveDate> = s.from.iter_days().take(s.days() as usize).collect();
    let values: Vec<i64> = days
        .iter()
        .map(|d| found.get(d).copied().unwrap_or(0))
        .collect();
    Ok(json!({"label": label, "days": days, "values": values}))
}

/// What this role should look at next: oldest first, at most ten, each with its page.
async fn attention(
    pool: &PgPool,
    ws: Uuid,
    brand: Option<Uuid>,
    role: &str,
    today: NaiveDate,
    home: bool,
) -> Result<Value, sqlx::Error> {
    let kinds: &[&str] = match role {
        "creator" => &["review", "changes", "overdue"],
        "creator_ops" => &["creator"],
        "devops" | "fde" => &["failed", "agent_failed"],
        "marketer" => &["contract"],
        "brand" => &["review", "contract"],
        "founder" if home => &["review", "request", "contract", "demo"],
        _ => &["review", "request", "contract"],
    };
    let rows: Vec<(String, String, DateTime<Utc>, String)> = sqlx::query_as(
        "SELECT * FROM (
           SELECT 'review' AS kind, topic AS title, updated_at AS since, '/jobs/' || id AS link FROM content_jobs
            WHERE workspace_id=$1 AND ($2::uuid IS NULL OR brand_id=$2) AND status = 'AWAITING_APPROVAL'
           UNION ALL SELECT 'changes', topic, updated_at, '/jobs/' || id FROM content_jobs
            WHERE workspace_id=$1 AND ($2::uuid IS NULL OR brand_id=$2) AND status = 'REVISION_REQUIRED'
           UNION ALL SELECT 'failed', topic, updated_at, '/jobs/' || id FROM content_jobs
            WHERE workspace_id=$1 AND ($2::uuid IS NULL OR brand_id=$2) AND status IN ('FAILED', 'PUBLISH_UNKNOWN')
           UNION ALL SELECT 'agent_failed', skill, finished_at, '/skills/' || skill FROM skill_runs
            WHERE workspace_id=$1 AND $2::uuid IS NULL AND status = 'failed' AND skill <> 'studio' AND check_id IS NULL
              AND finished_at > now() - interval '30 days'
           UNION ALL SELECT 'request', summary, created_at, '/approvals' FROM approval_requests
            WHERE workspace_id=$1 AND $2::uuid IS NULL AND status = 'pending' AND expires_at > now()
           UNION ALL SELECT 'overdue', t.title, c.slot_date::timestamp AT TIME ZONE 'Asia/Kolkata', '/calendar'
             FROM calendar_entries c JOIN topics t ON t.id = c.topic_id
            WHERE c.workspace_id=$1 AND ($2::uuid IS NULL OR c.brand_id=$2) AND c.slot_date < $4
              AND NOT EXISTS (SELECT 1 FROM published_posts p WHERE p.job_id = c.job_id)
           UNION ALL SELECT 'contract', title, ends_at, '/results/' || id FROM result_contracts
            WHERE workspace_id=$1 AND $2::uuid IS NULL AND status = 'active' AND ends_at < now() + interval '7 days'
           UNION ALL SELECT 'creator', display_name, created_at, '/directory' FROM creators
            WHERE workspace_id=$1 AND $2::uuid IS NULL AND status = 'pending_review'
           UNION ALL SELECT 'demo', company, created_at, '/demo-requests' FROM demo_requests
            WHERE workspace_id=$1 AND $2::uuid IS NULL AND status = 'new'
         ) x WHERE kind = ANY($3) ORDER BY since LIMIT 10",
    )
    .bind(ws)
    .bind(brand)
    .bind(kinds)
    .bind(today)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(kind, title, since, link)| {
            json!({"kind": kind, "title": title, "since": since, "link": link})
        })
        .collect())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewTarget {
    target: f64,
    /// Default: today in India.
    effective_from: Option<NaiveDate>,
}

pub async fn set_target(
    pool: &PgPool,
    ctx: &AuthCtx,
    metric: &str,
    t: NewTarget,
) -> Result<(), ApiError> {
    ctx.require_owner()?;
    let x = def(metric).ok_or_else(ApiError::not_found)?;
    let most = if x.unit == "percent" { 100.0 } else { 1e15 };
    if !(0.0..=most).contains(&t.target) {
        return Err(ApiError::bad_request(
            "a target is zero or more, and a percentage is at most 100",
        ));
    }
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO kpi_targets (id, workspace_id, metric, target, effective_from, created_by)
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(x.key)
    .bind(t.target)
    .bind(t.effective_from.unwrap_or_else(today))
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,'kpi.target_set','workspace',$2,$4)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(format!("user:{}", ctx.user_id))
    .bind(json!({"metric": x.key, "target": t.target}))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn target_history(pool: &PgPool, ctx: &AuthCtx, metric: &str) -> Result<Value, ApiError> {
    let x = def(metric).ok_or_else(ApiError::not_found)?;
    let rows: Vec<(f64, NaiveDate, DateTime<Utc>, String)> = sqlx::query_as(
        "SELECT t.target, t.effective_from, t.created_at, u.display_name
           FROM kpi_targets t JOIN users u ON u.id = t.created_by
          WHERE t.workspace_id=$1 AND t.metric=$2
          ORDER BY t.effective_from DESC, t.created_at DESC LIMIT 50",
    )
    .bind(ctx.workspace_id)
    .bind(x.key)
    .fetch_all(pool)
    .await?;
    let items: Vec<Value> = rows
        .into_iter()
        .map(|(target, from, at, by)| {
            json!({"target": target, "effective_from": from, "created_at": at, "by": by})
        })
        .collect();
    Ok(json!({"proposed": x.proposed, "items": items}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_number_on_a_screen_is_either_measured_or_explained() {
        for (role, _, metrics) in ROLES {
            for m in metrics {
                let (a, b) = (def(m).is_some(), NEEDS.iter().any(|n| n.0 == *m));
                assert!(a != b, "{role}: {m}");
            }
        }
    }

    #[test]
    fn a_period_is_whole_indian_days_and_compares_with_the_one_before() {
        let day = |m, d| NaiveDate::from_ymd_opt(2026, m, d).unwrap();
        let p = |from, to| Period {
            from,
            to,
            brand_id: None,
        };
        let s = span(&p(None, None), day(12, 10)).unwrap();
        assert_eq!((s.from, s.to, s.days()), (day(12, 1), day(12, 10), 10));
        assert_eq!(s.before().to, day(11, 30));
        assert_eq!(s.utc().0.to_rfc3339(), "2026-11-30T18:30:00+00:00");
        assert!(span(&p(Some(day(12, 9)), Some(day(12, 8))), day(12, 10)).is_err());
    }
}
