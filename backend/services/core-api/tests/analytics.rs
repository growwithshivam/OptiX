//! Slice 15 analytics integration tests. Same disposable DB as integration.rs
//! (TEST_DATABASE_URL, run with --test-threads=1).

mod common;

use chrono::{DateTime, Duration, Utc};
use core_api::analytics;
use core_api::auth::{AuthCtx, Role};
use core_api::config::Config;
use core_api::jobs::{self, CreateJob};
use core_api::{seed, MIGRATOR};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

async fn pool() -> PgPool {
    let url = common::test_db_url();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(10)
        .connect(&url)
        .await
        .unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    sqlx::query("TRUNCATE workspaces, users CASCADE")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE system_controls SET emergency_stop = false")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

struct Tenant {
    ctx: AuthCtx,
    brand: Uuid,
}

async fn tenant(pool: &PgPool) -> Tenant {
    let s = seed::seed_workspace(
        pool,
        (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()),
        "T",
        "owner",
        &format!("tok-{}-{}", Uuid::new_v4(), Uuid::new_v4()),
    )
    .await
    .unwrap();
    Tenant {
        ctx: AuthCtx {
            workspace_id: s.workspace_id,
            user_id: s.user_id,
            role: Role::Owner,
        },
        brand: s.brand_id,
    }
}

fn t(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

/// A job with a published post on `platform` (fixture rows; publishing itself is tested in integration.rs).
async fn published(
    pool: &PgPool,
    ten: &Tenant,
    platform: &str,
    at: DateTime<Utc>,
    synthetic: bool,
) -> (Uuid, Uuid) {
    let job = jobs::create(
        pool,
        &Config::for_tests(String::new()),
        &ten.ctx,
        CreateJob {
            brand_id: ten.brand,
            topic: format!("Topic {}", Uuid::new_v4().simple()),
            format: "short".into(),
            language: "en".into(),
            target_seconds: 45,
            platforms: vec![],
            budget_minor: Some(1000),
            simulate: None,
            reference_id: None,
            style_kit_id: None,
        },
    )
    .await
    .unwrap();
    let acct = Uuid::new_v4();
    sqlx::query("INSERT INTO channel_accounts (id, workspace_id, platform, label, mode) VALUES ($1,$2,$3,'m','mock')")
        .bind(acct)
        .bind(ten.ctx.workspace_id)
        .bind(platform)
        .execute(pool)
        .await
        .unwrap();
    let q = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO publishing_queue (id, workspace_id, job_id, job_version, artifact_hash, platform, account_id,
                                       scheduled_at, status, operation_id)
         VALUES ($1,$2,$3,1,'h',$4,$5,$6,'published',$7)",
    )
    .bind(q)
    .bind(ten.ctx.workspace_id)
    .bind(job.id)
    .bind(platform)
    .bind(acct)
    .bind(at)
    .bind(Uuid::new_v4())
    .execute(pool)
    .await
    .unwrap();
    let post = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO published_posts (id, workspace_id, queue_id, job_id, platform, external_id, url, synthetic, published_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(post)
    .bind(ten.ctx.workspace_id)
    .bind(q)
    .bind(job.id)
    .bind(platform)
    .bind(format!("mock-{}", &post.simple().to_string()[..12]))
    .bind(format!("mock://{platform}/x"))
    .bind(synthetic)
    .bind(at)
    .execute(pool)
    .await
    .unwrap();
    (job.id, post)
}

fn post_of(all: &[analytics::PostAnalytics], post: Uuid) -> &analytics::PostAnalytics {
    all.iter().find(|p| p.post_id == post).expect("post listed")
}

#[test]
fn median_of_odd_and_even_lists() {
    assert_eq!(analytics::median(&mut [3.0, 1.0, 2.0]), Some(2.0));
    assert_eq!(analytics::median(&mut [4.0, 1.0, 3.0, 2.0]), Some(2.5));
    assert_eq!(analytics::median(&mut []), None);
}

#[tokio::test]
async fn snapshots_are_taken_once_per_window_when_due() {
    let pool = pool().await;
    let ten = tenant(&pool).await;
    let at = t("2026-12-01T06:00:00Z");
    let (_, post) = published(&pool, &ten, "youtube", at, true).await;
    assert_eq!(
        analytics::collect(&pool, at + Duration::hours(12))
            .await
            .unwrap(),
        0,
        "D1 not due yet"
    );
    assert_eq!(
        analytics::collect(&pool, at + Duration::hours(25))
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        analytics::collect(&pool, at + Duration::hours(26))
            .await
            .unwrap(),
        0,
        "no duplicate D1"
    );
    assert_eq!(
        analytics::collect(&pool, at + Duration::days(8))
            .await
            .unwrap(),
        2,
        "D3 and D7"
    );
    let all = analytics::posts(&pool, &ten.ctx).await.unwrap();
    let windows: Vec<_> = post_of(&all, post)
        .snapshots
        .iter()
        .map(|s| s.window.as_str())
        .collect();
    assert_eq!(windows, vec!["d1", "d3", "d7"]);
    let views: Vec<f64> = post_of(&all, post)
        .snapshots
        .iter()
        .map(|s| s.metrics["views"].as_f64().unwrap())
        .collect();
    assert!(
        views.windows(2).all(|w| w[0] <= w[1]),
        "views don't go down over time: {views:?}"
    );
}

#[tokio::test]
async fn unavailable_metrics_are_absent_not_zero_and_carry_provenance() {
    let pool = pool().await;
    let ten = tenant(&pool).await;
    let at = t("2026-12-01T06:00:00Z");
    let (_, post) = published(&pool, &ten, "youtube", at, true).await;
    analytics::collect(&pool, at + Duration::days(2))
        .await
        .unwrap();
    let all = analytics::posts(&pool, &ten.ctx).await.unwrap();
    let s = &post_of(&all, post).snapshots[0];
    assert!(s.metrics.get("views").is_some());
    assert!(
        s.metrics.get("saves").is_none(),
        "the mock YouTube API doesn't report saves: absent, not 0"
    );
    assert_eq!(s.source, "mock-analytics");
    assert!(s.synthetic);
    assert!(s.evidence_ref.as_deref().unwrap().starts_with("mock://"));
}

#[tokio::test]
async fn real_posts_are_not_collected_without_an_adapter() {
    let pool = pool().await;
    let ten = tenant(&pool).await;
    let at = t("2026-12-01T06:00:00Z");
    published(&pool, &ten, "youtube", at, false).await;
    assert_eq!(
        analytics::collect(&pool, at + Duration::days(40))
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn leads_are_attributed_by_utm_campaign_and_deduplicated() {
    let pool = pool().await;
    let ten = tenant(&pool).await;
    let at = t("2026-12-01T06:00:00Z");
    let (job, post) = published(&pool, &ten, "instagram", at, true).await;
    let all = analytics::posts(&pool, &ten.ctx).await.unwrap();
    let campaign = post_of(&all, post).utm["utm_campaign"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(campaign, format!("job-{job}"));
    assert_eq!(post_of(&all, post).utm["utm_source"], "instagram");
    let lead = |r: &str, c: &str| analytics::LeadIn {
        utm_campaign: c.into(),
        utm_source: Some("instagram".into()),
        occurred_at: at + Duration::hours(3),
        external_ref: r.into(),
    };
    let out = analytics::record_lead(&pool, &ten.ctx, lead("crm-1", &campaign))
        .await
        .unwrap();
    assert_eq!(
        out,
        analytics::LeadOutcome {
            attributed_job: Some(job),
            duplicate: false
        }
    );
    let again = analytics::record_lead(&pool, &ten.ctx, lead("crm-1", &campaign))
        .await
        .unwrap();
    assert!(again.duplicate);
    let unknown = analytics::record_lead(&pool, &ten.ctx, lead("crm-2", "spring-sale"))
        .await
        .unwrap();
    assert_eq!(
        unknown.attributed_job, None,
        "kept, but not credited to any video"
    );
    let all = analytics::posts(&pool, &ten.ctx).await.unwrap();
    assert_eq!(post_of(&all, post).leads, 1);
}

#[tokio::test]
async fn the_baseline_is_the_median_of_other_posts_and_needs_history() {
    let pool = pool().await;
    let ten = tenant(&pool).await;
    let at = t("2026-12-01T06:00:00Z");
    let mut posts = vec![];
    for _ in 0..3 {
        posts.push(published(&pool, &ten, "youtube", at, true).await.1);
    }
    analytics::collect(&pool, at + Duration::days(2))
        .await
        .unwrap();
    let all = analytics::posts(&pool, &ten.ctx).await.unwrap();
    let d1 = |p: Uuid| {
        post_of(&all, p)
            .baselines
            .iter()
            .find(|b| b.window == "d1")
            .cloned()
            .unwrap()
    };
    assert_eq!(d1(posts[0]).sample, 2);
    assert_eq!(
        d1(posts[0]).median_views,
        None,
        "2 other posts is not enough history"
    );
    assert_eq!(d1(posts[0]).vs_typical, None);

    posts.push(published(&pool, &ten, "youtube", at, true).await.1);
    analytics::collect(&pool, at + Duration::days(2))
        .await
        .unwrap();
    let all = analytics::posts(&pool, &ten.ctx).await.unwrap();
    let views = |p: Uuid| {
        post_of(&all, p)
            .snapshots
            .iter()
            .find(|s| s.window == "d1")
            .unwrap()
            .metrics["views"]
            .as_f64()
            .unwrap()
    };
    let me = posts[3];
    let mut others: Vec<f64> = posts[..3].iter().map(|p| views(*p)).collect();
    others.sort_by(f64::total_cmp);
    let b = post_of(&all, me)
        .baselines
        .iter()
        .find(|b| b.window == "d1")
        .cloned()
        .unwrap();
    assert_eq!((b.sample, b.median_views), (3, Some(others[1])));
    let ratio = b.vs_typical.unwrap();
    assert!((ratio - views(me) / others[1]).abs() < 1e-9);
}

#[tokio::test]
async fn analytics_are_workspace_scoped() {
    let pool = pool().await;
    let a = tenant(&pool).await;
    let b = tenant(&pool).await;
    let at = t("2026-12-01T06:00:00Z");
    let (job, _) = published(&pool, &a, "youtube", at, true).await;
    analytics::collect(&pool, at + Duration::days(2))
        .await
        .unwrap();
    assert!(analytics::posts(&pool, &b.ctx).await.unwrap().is_empty());
    // b can't credit a lead to a's video by guessing its campaign.
    let out = analytics::record_lead(
        &pool,
        &b.ctx,
        analytics::LeadIn {
            utm_campaign: format!("job-{job}"),
            utm_source: None,
            occurred_at: at,
            external_ref: "x".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(out.attributed_job, None);
    let _ = json!({});
}

#[tokio::test]
async fn posts_can_be_listed_for_one_creator() {
    let pool = pool().await;
    let ten = tenant(&pool).await;
    let second = core_api::creators::create(
        &pool,
        &ten.ctx,
        serde_json::from_value(serde_json::json!({ "name": "Second creator" })).unwrap(),
    )
    .await
    .unwrap();
    let other = Tenant {
        ctx: AuthCtx { ..ten.ctx },
        brand: second.id,
    };
    let at = t("2026-11-01T00:00:00Z");
    let (_, mine) = published(&pool, &ten, "instagram", at, true).await;
    let (_, theirs) = published(&pool, &other, "instagram", at, true).await;

    assert_eq!(analytics::posts(&pool, &ten.ctx).await.unwrap().len(), 2);
    let only = analytics::posts_for(&pool, &ten.ctx, Some(second.id))
        .await
        .unwrap();
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].post_id, theirs);
    let first = analytics::posts_for(&pool, &ten.ctx, Some(ten.brand))
        .await
        .unwrap();
    assert_eq!(first[0].post_id, mine);
}

#[tokio::test]
async fn the_weekly_report_links_own_posts_to_the_hook_they_came_from() {
    let pool = pool().await;
    let ten = tenant(&pool).await;
    let now = t("2026-03-18T12:00:00Z"); // a Wednesday
    let mut jobs = vec![];
    // Four posts in the week before, so each has three others to compare with.
    for day in 9..13 {
        let at = t(&format!("2026-03-{day:02}T06:00:00Z"));
        jobs.push(published(&pool, &ten, "youtube", at, true).await.0);
    }
    for (job, template) in [(jobs[0], Some("Stop [action]")), (jobs[1], None)] {
        sqlx::query(
            "INSERT INTO ideas (id, workspace_id, brand_id, title, platform, angle, hooks, outline, status, job_id, hook_template)
             VALUES ($1,$2,$3,'An idea','youtube','','[\"Stop waiting\"]','[]','in_production',$4,$5)",
        )
        .bind(Uuid::new_v4())
        .bind(ten.ctx.workspace_id)
        .bind(ten.brand)
        .bind(job)
        .bind(template)
        .execute(&pool)
        .await
        .unwrap();
    }
    analytics::collect(&pool, now).await.unwrap();
    let r = core_api::weekly::report(&pool, &ten.ctx, None, now)
        .await
        .unwrap();
    let own = r["own_posts"].as_array().unwrap();
    assert_eq!(own.len(), 4);
    let of = |job: Uuid| own.iter().find(|p| p["job_id"] == json!(job)).unwrap();
    assert_eq!(of(jobs[0])["hook_template"], "Stop [action]");
    assert_eq!(of(jobs[1])["hook"], "Stop waiting");
    assert!(of(jobs[2])["hook"].is_null());
    assert!(of(jobs[0])["views"].as_f64().unwrap() > 0.0);
    let templates = r["hook_templates"].as_array().unwrap();
    assert_eq!(templates.len(), 1);
    assert_eq!(templates[0]["posts"], 1);
    assert_eq!(templates[0]["vs_usual"], of(jobs[0])["vs_usual"]);

    // With Analytics off the report keeps its other parts and shows no posts.
    sqlx::query("INSERT INTO workspace_modules_off (workspace_id, module) VALUES ($1,'analytics')")
        .bind(ten.ctx.workspace_id)
        .execute(&pool)
        .await
        .unwrap();
    let r = core_api::weekly::report(&pool, &ten.ctx, None, now)
        .await
        .unwrap();
    assert_eq!(r["own_posts"], json!([]));
    assert_eq!(r["hook_templates"], json!([]));
}
