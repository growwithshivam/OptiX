//! Viral intelligence (ADR 0014+) integration tests. Same disposable DB as
//! integration.rs (TEST_DATABASE_URL, run with --test-threads=1).

mod common;

use chrono::{DateTime, Datelike, Duration, Utc};
use core_api::auth::{AuthCtx, Role};
use core_api::ingestion::{
    self, CreatorIn, ItemIn, Observation, RunFailure, SnapshotResult, SnapshotSubmission,
    Submission,
};
use core_api::sources::{self, CreateSource, PatchSource};
use core_api::{seed, MIGRATOR};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

pub async fn pool() -> PgPool {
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

pub struct Tenant {
    pub ctx: AuthCtx,
    pub brand: Uuid,
}

pub async fn tenant(pool: &PgPool) -> Tenant {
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

fn editor(t: &Tenant) -> AuthCtx {
    AuthCtx {
        role: Role::Editor,
        ..t.ctx.clone()
    }
}

async fn mock_source(pool: &PgPool, t: &Tenant, key: &str) -> Uuid {
    let s = sources::create(
        pool,
        &t.ctx,
        CreateSource {
            brand_id: Some(t.brand),
            connector: "mock".into(),
            source_type: "search".into(),
            source_key: key.into(),
            display_name: format!("Mock {key}"),
            canonical_url: None,
            configuration: None,
            permitted_use: Some("synthetic data, no terms".into()),
            reliability: None,
            interval_minutes: Some(60),
        },
    )
    .await
    .unwrap();
    sources::patch(
        pool,
        &t.ctx,
        s.id,
        PatchSource {
            enabled: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    s.id
}

fn obs(at: DateTime<Utc>, views: i64) -> Observation {
    Observation {
        captured_at: at,
        views: Some(views),
        likes: Some(views / 20),
        ..Default::default()
    }
}

fn video(id: &str, creator: &str, published: DateTime<Utc>, series: &[(i64, i64)]) -> ItemIn {
    ItemIn {
        platform: "youtube".into(),
        external_id: Some(id.into()),
        url: format!("https://www.youtube.com/watch?v={id}&utm_source=x"),
        creator_external_id: Some(creator.into()),
        title: Some(format!("Video {id}")),
        description: None,
        published_at: Some(published),
        duration_seconds: Some(40),
        format: Some("short".into()),
        language: Some("en".into()),
        region: None,
        raw_fields: None,
        extraction_confidence: None,
        observations: series
            .iter()
            .map(|(h, v)| obs(published + Duration::hours(*h), *v))
            .collect(),
    }
}

fn creator(id: &str) -> CreatorIn {
    CreatorIn {
        platform: "youtube".into(),
        external_id: id.into(),
        handle: Some(format!("@{id}")),
        display_name: Some(id.into()),
        profile_url: None,
        followers: Some(1000),
    }
}

#[tokio::test]
async fn sources_start_disabled_and_enabling_needs_owner_and_terms() {
    let pool = pool().await;
    let t = tenant(&pool).await;
    let s = sources::create(
        &pool,
        &t.ctx,
        CreateSource {
            brand_id: None,
            connector: "web".into(),
            source_type: "page".into(),
            source_key: "https://example.com/blog".into(),
            display_name: "Example blog".into(),
            canonical_url: None,
            configuration: Some(json!({"selectors": {"item": "article"}})),
            permitted_use: None,
            reliability: None,
            interval_minutes: None,
        },
    )
    .await
    .unwrap();
    assert!(!s.enabled);
    // No terms review recorded: refused.
    let e = sources::patch(
        &pool,
        &t.ctx,
        s.id,
        PatchSource {
            enabled: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "terms_review_required");
    // An editor may not enable.
    let e = sources::patch(
        &pool,
        &editor(&t),
        s.id,
        PatchSource {
            enabled: Some(true),
            permitted_use: Some("docs/sources/x.md".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert_eq!(e.status, 403);
    let ok = sources::patch(
        &pool,
        &t.ctx,
        s.id,
        PatchSource {
            enabled: Some(true),
            permitted_use: Some("docs/sources/x.md".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(ok.enabled);
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM audit_events WHERE entity='source' AND action='source.enabled'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(n, 1);
    // A web source must be a URL; duplicates conflict.
    let bad = CreateSource {
        brand_id: None,
        connector: "web".into(),
        source_type: "page".into(),
        source_key: "not a url".into(),
        display_name: "x".into(),
        canonical_url: None,
        configuration: None,
        permitted_use: None,
        reliability: None,
        interval_minutes: None,
    };
    assert_eq!(
        sources::create(&pool, &t.ctx, bad)
            .await
            .unwrap_err()
            .status,
        422
    );
}

#[tokio::test]
async fn a_run_stores_items_once_with_snapshots_and_rejects_a_stale_lease() {
    let pool = pool().await;
    let t = tenant(&pool).await;
    let src = mock_source(&pool, &t, "home fitness").await;
    let claimed = ingestion::claim_due(&pool, &["mock".into()], 5)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    let c = &claimed[0];
    assert_eq!(c.source_id, src);
    assert_eq!(c.brand.as_ref().unwrap()["id"], json!(t.brand));
    // Leased: a second claim gets nothing.
    assert!(ingestion::claim_due(&pool, &["mock".into()], 5)
        .await
        .unwrap()
        .is_empty());

    let p = Utc::now() - Duration::hours(80);
    let items = vec![
        video(
            "v1",
            "ch1",
            p,
            &[(1, 100), (6, 900), (24, 5000), (72, 9000)],
        ),
        // Same video twice in one batch (two search pages): stored once.
        video("v1", "ch1", p, &[(1, 100)]),
        // A view count that fell >1%: kept, flagged as a correction.
        video("v2", "ch1", p, &[(1, 1000), (6, 900)]),
        // Bad URL: rejected, the run still succeeds.
        ItemIn {
            url: "ftp://x".into(),
            ..video("v3", "ch1", p, &[])
        },
    ];
    let out = ingestion::submit(
        &pool,
        c.run_id,
        Submission {
            lease_token: c.lease_token,
            creators: vec![creator("ch1")],
            items: items.clone(),
            quota_units: 3,
            degraded: false,
            rejected: 0,
            cost_minor: 0,
        },
    )
    .await
    .unwrap();
    assert_eq!(out.saved, 2);
    assert_eq!(out.deduplicated, 1);
    assert_eq!(out.rejected, 1);
    assert_eq!(out.snapshots, 6);

    // Same lease again: refused (the lease was released on success).
    let e = ingestion::submit(
        &pool,
        c.run_id,
        Submission {
            lease_token: c.lease_token,
            creators: vec![],
            items,
            quota_units: 0,
            degraded: false,
            rejected: 0,
            cost_minor: 0,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(e.status, 409);

    let (url, creator_set, next): (String, bool, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT canonical_url, creator_id IS NOT NULL, next_snapshot_at FROM content_items WHERE external_id='v1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(url, "https://www.youtube.com/watch?v=v1");
    assert!(creator_set);
    assert!(
        next.is_some(),
        "a 80 h old video still has its 7-day checkpoint ahead"
    );
    let (corrected,): (bool,) = sqlx::query_as(
        "SELECT corrected FROM content_metric_snapshots s JOIN content_items c ON c.id=s.content_item_id
          WHERE c.external_id='v2' ORDER BY captured_at DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(corrected);
    let (status, saved, quota): (String, i32, i32) =
        sqlx::query_as("SELECT status, saved, quota_units FROM ingestion_runs WHERE id=$1")
            .bind(c.run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((status.as_str(), saved, quota), ("succeeded", 2, 3));
    // Not due again until the interval passes.
    assert!(ingestion::claim_due(&pool, &["mock".into()], 5)
        .await
        .unwrap()
        .is_empty());
    let v = sources::get(&pool, &t.ctx, src).await.unwrap();
    assert_eq!(v.items, 2);
    assert_eq!(v.last_status.as_deref(), Some("succeeded"));
}

#[tokio::test]
async fn missing_metrics_stay_null_never_zero() {
    let pool = pool().await;
    let t = tenant(&pool).await;
    mock_source(&pool, &t, "q").await;
    let c = ingestion::claim_due(&pool, &["mock".into()], 1)
        .await
        .unwrap()
        .remove(0);
    let p = Utc::now() - Duration::hours(10);
    let mut it = video("n1", "ch", p, &[]);
    it.observations = vec![Observation {
        captured_at: p + Duration::hours(1),
        views: Some(50),
        ..Default::default()
    }];
    ingestion::submit(
        &pool,
        c.run_id,
        Submission {
            lease_token: c.lease_token,
            creators: vec![],
            items: vec![it],
            quota_units: 0,
            degraded: false,
            rejected: 0,
            cost_minor: 0,
        },
    )
    .await
    .unwrap();
    let (likes, saves): (Option<i64>, Option<i64>) =
        sqlx::query_as("SELECT likes, saves FROM content_metric_snapshots")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((likes, saves), (None, None));
}

#[tokio::test]
async fn snapshots_are_leased_in_batches_and_advance_the_schedule() {
    let pool = pool().await;
    let t = tenant(&pool).await;
    mock_source(&pool, &t, "q").await;
    let c = ingestion::claim_due(&pool, &["mock".into()], 1)
        .await
        .unwrap()
        .remove(0);
    let p = Utc::now() - Duration::minutes(50);
    ingestion::submit(
        &pool,
        c.run_id,
        Submission {
            lease_token: c.lease_token,
            creators: vec![],
            items: vec![video("s1", "ch", p, &[]), video("s2", "ch", p, &[])],
            quota_units: 0,
            degraded: false,
            rejected: 0,
            cost_minor: 0,
        },
    )
    .await
    .unwrap();
    // New items without observations are due for a first snapshot? No: nothing to schedule from yet,
    // so make them due explicitly the way a first observation would.
    sqlx::query("UPDATE content_items SET next_snapshot_at = now() - interval '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
    let batch = ingestion::claim_snapshots(&pool, "mock", 50).await.unwrap();
    assert_eq!(batch.items.len(), 2);
    assert!(
        ingestion::claim_snapshots(&pool, "mock", 50)
            .await
            .unwrap()
            .items
            .is_empty(),
        "leased"
    );
    let s1 = batch
        .items
        .iter()
        .find(|i| i.external_id.as_deref() == Some("s1"))
        .unwrap()
        .item_id;
    let s2 = batch
        .items
        .iter()
        .find(|i| i.external_id.as_deref() == Some("s2"))
        .unwrap()
        .item_id;
    let out = ingestion::submit_snapshots(
        &pool,
        SnapshotSubmission {
            lease_token: batch.lease_token,
            connector: "mock".into(),
            results: vec![
                SnapshotResult {
                    item_id: s1,
                    missing: false,
                    observation: Some(obs(Utc::now(), 400)),
                },
                SnapshotResult {
                    item_id: s2,
                    missing: true,
                    observation: None,
                },
            ],
            quota_units: 1,
        },
    )
    .await
    .unwrap();
    assert_eq!((out.stored, out.stopped, out.stale), (1, 1, 0));
    let rows: Vec<(String, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT external_id, next_snapshot_at FROM content_items ORDER BY external_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        rows[0].1.unwrap() > Utc::now(),
        "s1 rescheduled to a later checkpoint"
    );
    assert!(
        rows[1].1.is_none(),
        "a missing video is no longer snapshotted"
    );
    // A wrong token is stale.
    let e = ingestion::submit_snapshots(
        &pool,
        SnapshotSubmission {
            lease_token: Uuid::new_v4(),
            connector: "mock".into(),
            results: vec![SnapshotResult {
                item_id: s1,
                missing: false,
                observation: Some(obs(Utc::now(), 500)),
            }],
            quota_units: 0,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(e.status, 409);
}

#[tokio::test]
async fn failures_back_off_and_repeated_access_denial_disables_the_source() {
    let pool = pool().await;
    let t = tenant(&pool).await;
    let src = mock_source(&pool, &t, "q").await;
    for i in 1..=3 {
        sqlx::query("UPDATE sources SET next_run_at = now(), backoff_until = NULL")
            .execute(&pool)
            .await
            .unwrap();
        let c = ingestion::claim_due(&pool, &["mock".into()], 1)
            .await
            .unwrap()
            .remove(0);
        let out = ingestion::fail(
            &pool,
            c.run_id,
            RunFailure {
                lease_token: c.lease_token,
                code: "access_denied".into(),
                message: "403".into(),
                retryable: false,
                retry_after_seconds: None,
                quota_units: 0,
                cost_minor: 0,
            },
        )
        .await
        .unwrap();
        assert_eq!(out.disabled, i == 3);
        assert!(out.backoff_until > Utc::now());
    }
    let v = sources::get(&pool, &t.ctx, src).await.unwrap();
    assert!(!v.enabled);
    assert_eq!(v.consecutive_failures, 3);
    assert_eq!(v.last_status.as_deref(), Some("failed"));

    // Quota exhaustion waits for the next UTC day.
    sources::patch(
        &pool,
        &t.ctx,
        src,
        PatchSource {
            enabled: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    sqlx::query("UPDATE sources SET next_run_at = now()")
        .execute(&pool)
        .await
        .unwrap();
    let c = ingestion::claim_due(&pool, &["mock".into()], 1)
        .await
        .unwrap()
        .remove(0);
    let out = ingestion::fail(
        &pool,
        c.run_id,
        RunFailure {
            lease_token: c.lease_token,
            code: "quota_exhausted".into(),
            message: "daily quota".into(),
            retryable: false,
            retry_after_seconds: None,
            quota_units: 0,
            cost_minor: 0,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        out.backoff_until.date_naive(),
        (Utc::now() + Duration::days(1)).date_naive()
    );
}

#[tokio::test]
async fn stopped_workspaces_and_lapsed_leases() {
    let pool = pool().await;
    let t = tenant(&pool).await;
    mock_source(&pool, &t, "q").await;
    sqlx::query("UPDATE system_controls SET emergency_stop = true")
        .execute(&pool)
        .await
        .unwrap();
    assert!(ingestion::claim_due(&pool, &["mock".into()], 5)
        .await
        .unwrap()
        .is_empty());
    sqlx::query("UPDATE system_controls SET emergency_stop = false")
        .execute(&pool)
        .await
        .unwrap();
    let c = ingestion::claim_due(&pool, &["mock".into()], 5)
        .await
        .unwrap()
        .remove(0);
    // The worker died: its lease lapses, the run is closed as expired and the source is offered again.
    sqlx::query("UPDATE sources SET lease_until = now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    let again = ingestion::claim_due(&pool, &["mock".into()], 5)
        .await
        .unwrap();
    assert_eq!(again.len(), 1);
    let (status,): (String,) = sqlx::query_as("SELECT status FROM ingestion_runs WHERE id=$1")
        .bind(c.run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "expired");
    // The dead worker's late submit is refused.
    let e = ingestion::submit(
        &pool,
        c.run_id,
        Submission {
            lease_token: c.lease_token,
            creators: vec![],
            items: vec![],
            quota_units: 0,
            degraded: false,
            rejected: 0,
            cost_minor: 0,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(e.status, 409);
}

#[tokio::test]
async fn workspaces_never_see_each_others_sources() {
    let pool = pool().await;
    let a = tenant(&pool).await;
    let b = tenant(&pool).await;
    let src = mock_source(&pool, &a, "q").await;
    assert!(sources::list(&pool, &b.ctx).await.unwrap().is_empty());
    assert_eq!(
        sources::get(&pool, &b.ctx, src).await.unwrap_err().status,
        404
    );
    let e = sources::patch(
        &pool,
        &b.ctx,
        src,
        PatchSource {
            enabled: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert_eq!(e.status, 404);
}

async fn yt_source(pool: &PgPool, t: &Tenant) -> Uuid {
    let s = sources::create(
        pool,
        &t.ctx,
        CreateSource {
            brand_id: Some(t.brand),
            connector: "youtube_data".into(),
            source_type: "search".into(),
            source_key: "home workouts".into(),
            display_name: "YT search".into(),
            canonical_url: None,
            configuration: None,
            permitted_use: Some("docs/sources/youtube-data-api.md".into()),
            reliability: Some(0.9),
            interval_minutes: Some(60),
        },
    )
    .await
    .unwrap();
    sources::patch(
        pool,
        &t.ctx,
        s.id,
        PatchSource {
            enabled: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    s.id
}

#[tokio::test]
async fn youtube_quota_is_metered_daily_and_blocks_claims_at_the_cap() {
    let pool = pool().await;
    sqlx::query("TRUNCATE provider_quota_usage")
        .execute(&pool)
        .await
        .unwrap();
    let t = tenant(&pool).await;
    yt_source(&pool, &t).await;
    let c = ingestion::claim_due(&pool, &["youtube_data".into()], 1)
        .await
        .unwrap()
        .remove(0);
    ingestion::submit(
        &pool,
        c.run_id,
        Submission {
            lease_token: c.lease_token,
            creators: vec![],
            items: vec![],
            quota_units: 103,
            degraded: false,
            rejected: 0,
            cost_minor: 0,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        ingestion::quota_used(&pool, "youtube_data").await.unwrap(),
        103
    );
    assert_eq!(
        ingestion::quota_used(&pool, "mock").await.unwrap(),
        0,
        "mock is unmetered"
    );
    // Near the default cap (8000): no headroom for another collect, nor for snapshots at the cap.
    sqlx::query("UPDATE provider_quota_usage SET units = 7900 WHERE provider='youtube_data'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE sources SET next_run_at = now()")
        .execute(&pool)
        .await
        .unwrap();
    assert!(ingestion::claim_due(&pool, &["youtube_data".into()], 1)
        .await
        .unwrap()
        .is_empty());
    sqlx::query("UPDATE provider_quota_usage SET units = 8000")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE content_items SET next_snapshot_at = now()")
        .execute(&pool)
        .await
        .unwrap();
    assert!(ingestion::claim_snapshots(&pool, "youtube_data", 50)
        .await
        .unwrap()
        .items
        .is_empty());
    // Below the reserve again: claimable.
    sqlx::query("UPDATE provider_quota_usage SET units = 100")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        ingestion::claim_due(&pool, &["youtube_data".into()], 1)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn retention_purges_stale_youtube_and_old_web_items() {
    let pool = pool().await;
    let t = tenant(&pool).await;
    mock_source(&pool, &t, "q").await;
    let c = ingestion::claim_due(&pool, &["mock".into()], 1)
        .await
        .unwrap()
        .remove(0);
    let p = Utc::now() - Duration::hours(30);
    let mut web = video("w1", "ch", p, &[]);
    web.platform = "web".into();
    web.external_id = None;
    web.url = "https://example.com/post".into();
    ingestion::submit(
        &pool,
        c.run_id,
        Submission {
            lease_token: c.lease_token,
            creators: vec![],
            items: vec![
                video("fresh", "ch", p, &[(1, 10)]),
                video("stale", "ch", p, &[(1, 10)]),
                web,
            ],
            quota_units: 0,
            degraded: false,
            rejected: 0,
            cost_minor: 0,
        },
    )
    .await
    .unwrap();
    sqlx::query("UPDATE content_items SET refreshed_at = now() - interval '31 days' WHERE external_id='stale'")
        .execute(&pool)
        .await
        .unwrap();
    let out = ingestion::purge(&pool, Utc::now()).await.unwrap();
    assert_eq!((out.youtube_items, out.web_items), (1, 0));
    sqlx::query(
        "UPDATE content_items SET first_seen_at = now() - interval '181 days' WHERE platform='web'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let out = ingestion::purge(&pool, Utc::now()).await.unwrap();
    assert_eq!((out.youtube_items, out.web_items), (0, 1));
    let (left,): (i64,) = sqlx::query_as("SELECT count(*) FROM content_items")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 1);
    let (audits,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM audit_events WHERE action='ingestion.purged'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(audits, 2);
}

// ---------- VI5/VI6: Radar, analysis runs, ideas ----------

fn test_cfg() -> core_api::config::Config {
    core_api::config::Config::for_tests(String::new())
}

/// 3 creators, each with 6 ordinary uploads and one breakout on a shared theme.
async fn radar_fixture(pool: &PgPool, t: &Tenant, now: DateTime<Utc>) {
    mock_source(pool, t, "ai automation").await;
    let c = ingestion::claim_due(pool, &["mock".into()], 5)
        .await
        .unwrap()
        .remove(0);
    let mut items = vec![];
    let mut creators = vec![];
    for ch in ["cA", "cB", "cC"] {
        creators.push(creator(ch));
        for k in 0..6 {
            let p = now - Duration::days(4 + 3 * k);
            items.push(video(
                &format!("{ch}-b{k}"),
                ch,
                p,
                &[(1, 100), (24, 1000), (70, 1400)],
            ));
        }
        items.push(video(
            &format!("{ch}-hit"),
            ch,
            now - Duration::hours(72),
            &[(1, 900), (24, 9000), (70, 14000)],
        ));
    }
    ingestion::submit(
        pool,
        c.run_id,
        Submission {
            lease_token: c.lease_token,
            creators,
            items,
            quota_units: 0,
            degraded: false,
            rejected: 0,
            cost_minor: 0,
        },
    )
    .await
    .unwrap();
}

async fn claim_one(pool: &PgPool, task: &str) -> serde_json::Value {
    core_api::analysis::claim(pool, &[task.to_string()])
        .await
        .unwrap()
        .expect("a run to claim")
}

fn completion(
    run: &serde_json::Value,
    result: serde_json::Value,
) -> core_api::analysis::Completion {
    core_api::analysis::Completion {
        lease_token: run["lease_token"].as_str().unwrap().parse().unwrap(),
        result,
        provider: "mock".into(),
        model: "mock".into(),
        synthetic: true,
        cost_minor: 0,
    }
}

fn watch(tracked: bool) -> core_api::alerts::WatchIn {
    core_api::alerts::WatchIn {
        tracked: Some(tracked),
        lists: None,
    }
}

fn run_id(run: &serde_json::Value) -> Uuid {
    run["run_id"].as_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn labels_cluster_items_and_the_radar_ranks_the_breakout_theme_first() {
    use core_api::{analysis, ideas, radar};
    let pool = pool().await;
    let t = tenant(&pool).await;
    let now = Utc::now();
    radar_fixture(&pool, &t, now).await;

    assert_eq!(
        analysis::enqueue_labels(&pool, &test_cfg()).await.unwrap(),
        1
    );
    // Items are taken: a second pass queues nothing.
    assert_eq!(
        analysis::enqueue_labels(&pool, &test_cfg()).await.unwrap(),
        0
    );
    let run = claim_one(&pool, "topic_label").await;
    let titles: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, title FROM content_items WHERE workspace_id=$1")
            .bind(t.ctx.workspace_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    let rows: Vec<_> = titles
        .iter()
        .map(|(id, title)| {
            let label = if title.ends_with("-hit") {
                "Claude Code agents"
            } else {
                "general tips"
            };
            json!({"id": format!("ci:{id}"), "labels": [label], "relevance": 8})
        })
        .collect();
    let out = analysis::complete(
        &pool,
        run_id(&run),
        completion(&run, json!({"items": rows})),
    )
    .await
    .unwrap();
    assert_eq!(out["detail"]["labelled"], 21);
    // Near-duplicate label text joins the same cluster (trigram).
    let clusters: Vec<(String,)> =
        sqlx::query_as("SELECT name FROM topic_clusters WHERE workspace_id=$1")
            .bind(t.ctx.workspace_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(clusters.len(), 2, "{clusters:?}");

    radar::recompute(&pool, t.ctx.workspace_id, now)
        .await
        .unwrap();
    let list = radar::list(&pool, &t.ctx, &radar::RadarQuery::default())
        .await
        .unwrap();
    assert!(!list.is_empty());
    let top = &list[0];
    assert_eq!(top.title, "Claude Code agents", "{list:?}");
    assert!(top.opportunity_score.unwrap() > list.last().unwrap().opportunity_score.unwrap_or(0.0));
    assert_eq!(top.evidence_count, 3);
    assert!(top.explanation.as_deref().unwrap_or("").len() > 10);
    // A second recompute within the hour adds no history row.
    radar::recompute(&pool, t.ctx.workspace_id, now + Duration::minutes(5))
        .await
        .unwrap();
    let detail = radar::get(&pool, &t.ctx, top.id).await.unwrap();
    assert_eq!(detail["history"].as_array().unwrap().len(), 1);

    // Brief: a result citing an ID outside the pack fails with 422 and changes nothing.
    ideas::brief(&pool, &test_cfg(), &t.ctx, top.id, now)
        .await
        .unwrap();
    let run = claim_one(&pool, "opportunity_brief").await;
    let pack: Vec<String> = serde_json::from_value(run["evidence_ids"].clone()).unwrap();
    assert!(pack.iter().any(|i| i.starts_with("ts:")));
    let brief = |cite: &str| {
        json!({"summary": "Three creators broke out on agent workflows.", "audience_promise": "Ship an agent today",
               "format": "short", "hook_patterns": ["I let an agent run my week"], "limitations": [],
               "angles": [{"angle": "One agent, one boring task", "why_original": "Nobody shows the failures"}],
               "hypotheses": [{"hypothesis": "Concrete demos beat theory", "confidence": 0.6, "evidence_ids": [cite]}]})
    };
    let e = analysis::complete(
        &pool,
        run_id(&run),
        completion(&run, brief("ci:00000000-0000-0000-0000-000000000000")),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "invalid_result");
    ideas::brief(&pool, &test_cfg(), &t.ctx, top.id, now)
        .await
        .unwrap();
    let run = claim_one(&pool, "opportunity_brief").await;
    analysis::complete(&pool, run_id(&run), completion(&run, brief(&pack[0])))
        .await
        .unwrap();
    let detail = radar::get(&pool, &t.ctx, top.id).await.unwrap();
    assert_eq!(detail["opportunity"]["angle"], "One agent, one boring task");

    // Idea from the opportunity → grounded generation → a video job.
    let idea = ideas::create(
        &pool,
        &t.ctx,
        ideas::CreateIdea {
            topic_id: Some(top.id),
            brand_id: None,
            title: None,
            platform: "tiktok".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(idea.angle, "One agent, one boring task");
    ideas::generate(&pool, &test_cfg(), &t.ctx, idea.id, now)
        .await
        .unwrap();
    assert_eq!(
        ideas::get(&pool, &t.ctx, idea.id).await.unwrap().status,
        "generating"
    );
    let run = claim_one(&pool, "idea_generate").await;
    let pack: Vec<String> = serde_json::from_value(run["evidence_ids"].clone()).unwrap();
    let gen = |cite: &str| {
        json!({"title": "I let an agent run my week", "angle": "One agent, one boring task",
               "hooks": ["What if your inbox cleared itself?"], "outline": ["Problem", "Demo", "What broke"],
               "script": "Hook. Demo. Lesson.", "evidence_ids": [cite]})
    };
    // Forged evidence: 422, and the idea is released back to saved.
    let e = analysis::complete(
        &pool,
        run_id(&run),
        completion(&run, gen(&format!("ci:{}", Uuid::new_v4()))),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "invalid_result");
    assert_eq!(
        ideas::get(&pool, &t.ctx, idea.id).await.unwrap().status,
        "saved"
    );
    ideas::generate(&pool, &test_cfg(), &t.ctx, idea.id, now)
        .await
        .unwrap();
    let run = claim_one(&pool, "idea_generate").await;
    analysis::complete(&pool, run_id(&run), completion(&run, gen(&pack[0])))
        .await
        .unwrap();
    let idea = ideas::get(&pool, &t.ctx, idea.id).await.unwrap();
    assert_eq!(idea.status, "scripted");
    assert_eq!(idea.evidence.as_array().unwrap().len(), 1);
    assert_eq!(idea.hooks, json!(["What if your inbox cleared itself?"]));

    let out = ideas::to_job(&pool, &test_cfg(), &t.ctx, idea.id, None)
        .await
        .unwrap();
    let job: Uuid = serde_json::from_value(out["job_id"].clone()).unwrap();
    let (topic_status,): (String,) = sqlx::query_as("SELECT status FROM topics WHERE id=$1")
        .bind(top.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(topic_status, "used");
    let (platforms,): (Vec<String>,) =
        sqlx::query_as("SELECT platforms FROM content_jobs WHERE id=$1")
            .bind(job)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(platforms.is_empty(), "tiktok is not a publish target yet");
    let draft: String = sqlx::query_scalar("SELECT input->>'draft' FROM content_jobs WHERE id=$1")
        .bind(job)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        draft,
        "Angle: One agent, one boring task\n\nOpening hook: What if your inbox cleared itself?\n\nHook. Demo. Lesson."
    );
    // Twice: refused.
    assert_eq!(
        ideas::to_job(&pool, &test_cfg(), &t.ctx, idea.id, None)
            .await
            .unwrap_err()
            .code,
        "already_a_video"
    );
}

#[tokio::test]
async fn discovery_search_filters_ranks_and_stays_in_its_workspace() {
    use core_api::retrieval::{discover, SearchRequest};
    let pool = pool().await;
    let t = tenant(&pool).await;
    let other = tenant(&pool).await;
    let now = Utc::now();
    radar_fixture(&pool, &t, now).await;
    let hits = discover(
        &pool,
        &t.ctx,
        SearchRequest {
            query: Some("cA-hit".into()),
            ..Default::default()
        },
        now,
    )
    .await
    .unwrap();
    assert!(!hits.is_empty());
    assert!(
        hits[0]["title"].as_str().unwrap().contains("cA-hit"),
        "{hits:?}"
    );
    // No query, outlier sort: breakouts first, at most 3 per creator.
    let hits = discover(
        &pool,
        &t.ctx,
        SearchRequest {
            sort: Some("outlier".into()),
            ..Default::default()
        },
        now,
    )
    .await
    .unwrap();
    assert!(
        hits[0]["title"].as_str().unwrap().ends_with("-hit"),
        "{hits:?}"
    );
    assert!(hits.len() <= 9);
    let e = discover(
        &pool,
        &t.ctx,
        SearchRequest {
            platforms: Some(vec!["myspace".into()]),
            ..Default::default()
        },
        now,
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "validation_error");
    // Another workspace sees nothing.
    assert!(discover(&pool, &other.ctx, SearchRequest::default(), now)
        .await
        .unwrap()
        .is_empty());
}

// ---------- plan completion: analysis, alerts, watchlist, health, backtest, recall ----------

/// Radar fixture plus labels (breakout theme vs general tips) and one recompute.
async fn labelled_radar(pool: &PgPool, t: &Tenant, now: DateTime<Utc>) -> Uuid {
    use core_api::{analysis, radar};
    radar_fixture(pool, t, now).await;
    analysis::enqueue_labels(pool, &test_cfg()).await.unwrap();
    let run = claim_one(pool, "topic_label").await;
    let titles: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, title FROM content_items WHERE workspace_id=$1")
            .bind(t.ctx.workspace_id)
            .fetch_all(pool)
            .await
            .unwrap();
    let rows: Vec<_> = titles
        .iter()
        .map(|(id, title)| {
            let label = if title.ends_with("-hit") {
                "Claude Code agents"
            } else {
                "general tips"
            };
            json!({"id": format!("ci:{id}"), "labels": [label], "relevance": 8})
        })
        .collect();
    analysis::complete(pool, run_id(&run), completion(&run, json!({"items": rows})))
        .await
        .unwrap();
    radar::recompute(pool, t.ctx.workspace_id, now)
        .await
        .unwrap();
    let list = radar::list(pool, &t.ctx, &radar::RadarQuery::default())
        .await
        .unwrap();
    list[0].id
}

fn analysis_result(cite: &str, why: &str) -> serde_json::Value {
    json!({"hook": "Opens on the finished result", "promise": "Ship an agent today", "format": "screen_recording",
           "structure": ["Result", "Setup", "Demo"], "confidence": 0.6, "limitations": ["One item"],
           "why_it_may_work": [{"point": why, "evidence_ids": [cite]}], "evidence_ids": [cite]})
}

#[tokio::test]
async fn outliers_get_one_cached_analysis_and_dishonest_claims_are_refused() {
    use core_api::{analysis, radar, retrieval};
    let pool = pool().await;
    let t = tenant(&pool).await;
    let now = Utc::now();
    let top = labelled_radar(&pool, &t, now).await;
    // The 3 breakouts (≥ 2× usual) are queued; ordinary uploads are not. With live providers and money
    // for one run, only one is.
    let mut short = test_cfg();
    short.mock_providers = false;
    let (busy,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM analysis_runs WHERE workspace_id=$1 AND status IN ('queued','running')",
    )
    .bind(t.ctx.workspace_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let spent = core_api::jobs::usage(&pool, &short, &t.ctx).await.unwrap();
    short.monthly_budget_minor = spent.committed_minor + (busy + 1) * 1000;
    for (cfg, n) in [(&short, 1), (&test_cfg(), 2)] {
        assert_eq!(
            analysis::enqueue_content_analysis(&pool, cfg, now)
                .await
                .unwrap(),
            n
        );
    }
    assert_eq!(
        analysis::enqueue_content_analysis(&pool, &test_cfg(), now)
            .await
            .unwrap(),
        0,
        "no duplicates"
    );
    let run = claim_one(&pool, "content_analysis").await;
    let cite = run["evidence_ids"][0].as_str().unwrap().to_string();
    let e = analysis::complete(
        &pool,
        run_id(&run),
        completion(&run, analysis_result(&cite, "This will go viral")),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "invalid_result");
    for _ in 0..2 {
        let run = claim_one(&pool, "content_analysis").await;
        let cite = run["evidence_ids"][0].as_str().unwrap().to_string();
        analysis::complete(
            &pool,
            run_id(&run),
            completion(&run, analysis_result(&cite, "Shows the result first")),
        )
        .await
        .unwrap();
    }
    let (n,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM content_analyses WHERE workspace_id=$1")
            .bind(t.ctx.workspace_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(n, 2);
    // The refused one is not retried forever; analysed items are not queued again.
    assert_eq!(
        analysis::enqueue_content_analysis(&pool, &test_cfg(), now)
            .await
            .unwrap(),
        0
    );
    // Item detail carries its analysis; the topic pack cites it as an:<run>.
    let item: Uuid = cite.trim_start_matches("ci:").parse().unwrap();
    let detail = radar::content(&pool, &t.ctx, item, now).await;
    assert!(detail.is_ok());
    let (pack, ids) = retrieval::pack_for_topic(&pool, t.ctx.workspace_id, top, now)
        .await
        .unwrap();
    assert!(ids.iter().any(|i| i.starts_with("an:")), "{ids:?}");
    assert!(pack.len() <= retrieval::PACK_MAX + 1 + 4);
}

#[tokio::test]
async fn alert_rules_tracked_creators_and_sources_raise_each_alert_once() {
    use core_api::alerts::{self, RuleIn};
    let pool = pool().await;
    let t = tenant(&pool).await;
    let now = Utc::now();
    labelled_radar(&pool, &t, now).await;
    let rule = alerts::create_rule(
        &pool,
        &t.ctx,
        RuleIn {
            brand_id: Some(t.brand),
            name: "Anything real".into(),
            min_score: 1.0,
            min_confidence: Some("low".into()),
            enabled: None,
        },
    )
    .await
    .unwrap();
    assert!(alerts::create_rule(
        &pool,
        &t.ctx,
        RuleIn {
            brand_id: None,
            name: "x".into(),
            min_score: 101.0,
            min_confidence: None,
            enabled: None
        }
    )
    .await
    .is_err());
    // Track one creator from the watchlist.
    let creators = alerts::external_creators(&pool, &t.ctx, None)
        .await
        .unwrap();
    assert_eq!(creators.len(), 3);
    let ca = creators.iter().find(|c| c["external_id"] == "cA").unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    alerts::watch(&pool, &t.ctx, ca, watch(true)).await.unwrap();
    assert_eq!(
        alerts::external_creators(&pool, &t.ctx, Some(true))
            .await
            .unwrap()
            .len(),
        1
    );

    let raised = alerts::evaluate(&pool, now).await.unwrap();
    assert!(
        raised >= 2,
        "an opportunity alert and a tracked-creator outlier, got {raised}"
    );
    assert_eq!(alerts::evaluate(&pool, now).await.unwrap(), 0, "idempotent");
    let list = alerts::list(&pool, &t.ctx, true).await.unwrap();
    assert!(list
        .iter()
        .any(|a| a.kind == "opportunity" && a.rule_id == Some(rule.id)));
    assert!(list
        .iter()
        .any(|a| a.kind == "tracked_outlier" && a.link.starts_with("/radar/content/")));
    assert!(list.iter().all(|a| a.synthetic));
    assert_eq!(
        alerts::mark_read(&pool, &t.ctx, None).await.unwrap() as usize,
        list.len()
    );
    assert!(alerts::list(&pool, &t.ctx, true).await.unwrap().is_empty());
    // Another workspace sees none of it.
    let other = tenant(&pool).await;
    assert!(alerts::list(&pool, &other.ctx, false)
        .await
        .unwrap()
        .is_empty());
    assert!(alerts::watch(&pool, &other.ctx, ca, watch(false))
        .await
        .is_err());
}

#[tokio::test]
async fn opportunities_can_be_planned_once_and_reported() {
    use core_api::radar::{self, PlanIn, ReportIn};
    let pool = pool().await;
    let t = tenant(&pool).await;
    let now = Utc::now();
    let top = labelled_radar(&pool, &t, now).await;
    let day = (now + Duration::days(3)).date_naive();
    radar::plan(&pool, &t.ctx, top, PlanIn { slot_date: day }, now)
        .await
        .unwrap();
    let e = radar::plan(&pool, &t.ctx, top, PlanIn { slot_date: day }, now)
        .await
        .unwrap_err();
    assert_eq!(e.code, "not_new");
    let e = radar::plan(
        &pool,
        &t.ctx,
        top,
        PlanIn {
            slot_date: (now - Duration::days(3)).date_naive(),
        },
        now,
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "validation_error");
    radar::report(
        &pool,
        &t.ctx,
        "topic",
        top,
        ReportIn {
            reason: "Two of these are the same video".into(),
        },
    )
    .await
    .unwrap();
    assert!(
        radar::report(&pool, &t.ctx, "topic", top, ReportIn { reason: "x".into() })
            .await
            .is_err()
    );
    // Data quality (plan §14): every measured opportunity has evidence and a fresh flag.
    let bad: (i64,) = sqlx::query_as(
        "SELECT count(*) FROM topics WHERE workspace_id=$1 AND opportunity_score IS NOT NULL AND evidence_count < 1",
    )
    .bind(t.ctx.workspace_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(bad.0, 0);
    let cl = radar::cluster(
        &pool,
        &t.ctx,
        radar::get(&pool, &t.ctx, top).await.unwrap()["opportunity"]["cluster_id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(cl["items"], 3);
    assert_eq!(cl["history"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn health_vidiq_credits_and_provider_cost() {
    let pool = pool().await;
    let t = tenant(&pool).await;
    let now = Utc::now();
    radar_fixture(&pool, &t, now).await;
    let h = sources::health(&pool, &t.ctx).await.unwrap();
    let mock = &h["connectors"][0];
    assert_eq!(mock["connector"], "mock");
    assert_eq!(mock["runs_24h"], 1);
    assert_eq!(mock["success_rate_24h"], 1.0);
    assert_eq!(mock["quota_cap"], serde_json::Value::Null);

    // vidIQ: a credit cap per day with headroom for one run (2 calls × 5 credits).
    assert_eq!(ingestion::daily_cap("vidiq"), Some(60));
    let s = sources::create(
        &pool,
        &t.ctx,
        CreateSource {
            brand_id: Some(t.brand),
            connector: "vidiq".into(),
            source_type: "search".into(),
            source_key: "ai automation".into(),
            display_name: "vidIQ: ai automation".into(),
            canonical_url: None,
            configuration: None,
            permitted_use: Some("vidIQ terms reviewed".into()),
            reliability: None,
            interval_minutes: Some(1440),
        },
    )
    .await
    .unwrap();
    sources::patch(
        &pool,
        &t.ctx,
        s.id,
        PatchSource {
            enabled: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    sqlx::query("INSERT INTO provider_quota_usage (provider, day, units) VALUES ('vidiq', (now() AT TIME ZONE 'UTC')::date, 55)")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        ingestion::claim_due(&pool, &["vidiq".into()], 5)
            .await
            .unwrap()
            .is_empty(),
        "55 + 10 > 60"
    );
    sqlx::query("UPDATE provider_quota_usage SET units = 50 WHERE provider='vidiq'")
        .execute(&pool)
        .await
        .unwrap();
    let c = ingestion::claim_due(&pool, &["vidiq".into()], 5)
        .await
        .unwrap()
        .remove(0);
    ingestion::fail(
        &pool,
        c.run_id,
        RunFailure {
            lease_token: c.lease_token,
            code: "vidiq_upstream".into(),
            message: "503".into(),
            retryable: true,
            retry_after_seconds: None,
            quota_units: 5,
            cost_minor: 250,
        },
    )
    .await
    .unwrap();
    assert_eq!(ingestion::quota_used(&pool, "vidiq").await.unwrap(), 55);
    let (spent,): (i64,) = sqlx::query_as(
        "SELECT COALESCE(sum(amount_minor), 0)::bigint FROM usage_ledger WHERE workspace_id=$1 AND provider='vidiq'",
    )
    .bind(t.ctx.workspace_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(spent, 250, "a failed paid call is still recorded");
}

#[tokio::test]
async fn backtest_replays_the_past_and_reports_against_baselines() {
    let pool = pool().await;
    let t = tenant(&pool).await;
    let now = Utc::now();
    labelled_radar(&pool, &t, now).await;
    let r = core_api::backtest::run(&pool, t.ctx.workspace_id, now, 3, 1)
        .await
        .unwrap();
    assert_eq!(r.scoring_version, "opp-v1");
    assert_eq!(r.baselines.len(), 3);
    // Nothing is seen before it was published or captured: 10 days back there is no data.
    let early = core_api::backtest::run(&pool, t.ctx.workspace_id, now - Duration::days(30), 3, 1)
        .await
        .unwrap();
    assert_eq!(early.predictions, 0);
}

#[tokio::test]
async fn recall_at_12_on_the_labelled_set() {
    use core_api::retrieval::{search, SearchRequest};
    use std::collections::HashMap;
    let pool = pool().await;
    let t = tenant(&pool).await;
    let now = Utc::now();
    let set: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/recall_set.json")).unwrap();
    mock_source(&pool, &t, "recall").await;
    let c = ingestion::claim_due(&pool, &["mock".into()], 5)
        .await
        .unwrap()
        .remove(0);
    let corpus = set["corpus"].as_array().unwrap();
    let items: Vec<ItemIn> = corpus
        .iter()
        .enumerate()
        .map(|(i, x)| ItemIn {
            title: Some(x["title"].as_str().unwrap().into()),
            description: Some(x["description"].as_str().unwrap().into()),
            ..video(
                x["id"].as_str().unwrap(),
                x["creator"].as_str().unwrap(),
                now - Duration::hours(10 + i as i64),
                &[(1, 100)],
            )
        })
        .collect();
    let creators = (0..4).map(|k| creator(&format!("c{k}"))).collect();
    ingestion::submit(
        &pool,
        c.run_id,
        Submission {
            lease_token: c.lease_token,
            creators,
            items,
            quota_units: 0,
            degraded: false,
            rejected: 0,
            cost_minor: 0,
        },
    )
    .await
    .unwrap();
    let ext: HashMap<Uuid, String> = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, external_id FROM content_items WHERE workspace_id=$1",
    )
    .bind(t.ctx.workspace_id)
    .fetch_all(&pool)
    .await
    .unwrap()
    .into_iter()
    .collect();
    let queries = set["queries"].as_array().unwrap();
    let mut total = 0.0;
    for q in queries {
        let hits = search(
            &pool,
            t.ctx.workspace_id,
            &SearchRequest {
                query: Some(q["query"].as_str().unwrap().into()),
                limit: Some(12),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
        let got: Vec<&str> = hits
            .iter()
            .filter_map(|h| {
                ext.get(
                    &h["content_item_id"]
                        .as_str()
                        .unwrap()
                        .parse::<Uuid>()
                        .unwrap(),
                )
                .map(String::as_str)
            })
            .collect();
        let rel = q["relevant"].as_array().unwrap();
        let found = rel
            .iter()
            .filter(|r| got.contains(&r.as_str().unwrap()))
            .count();
        total += found as f64 / rel.len() as f64;
    }
    let recall = total / queries.len() as f64;
    println!("FTS Recall@12 over {} queries: {recall:.3}", queries.len());
    assert!(
        recall >= 0.6,
        "Recall@12 {recall:.3} is below the 0.6 gate: add vectors (plan §9.3)"
    );
}

// ---------- Creator Studio upgrade: feed filters, breakdown, remix, staged script ----------

async fn item_id(pool: &PgPool, t: &Tenant, external: &str) -> Uuid {
    sqlx::query_as::<_, (Uuid,)>(
        "SELECT id FROM content_items WHERE workspace_id=$1 AND external_id=$2",
    )
    .bind(t.ctx.workspace_id)
    .bind(external)
    .fetch_one(pool)
    .await
    .unwrap()
    .0
}

#[tokio::test]
async fn the_outlier_feed_filters_by_watchlist_numbers_and_text() {
    use core_api::{alerts, radar};
    let pool = pool().await;
    let t = tenant(&pool).await;
    let now = Utc::now();
    radar_fixture(&pool, &t, now).await;
    let hit = item_id(&pool, &t, "cA-hit").await;
    let (creator,): (Uuid,) = sqlx::query_as("SELECT creator_id FROM content_items WHERE id=$1")
        .bind(hit)
        .fetch_one(&pool)
        .await
        .unwrap();
    // Newest reading: 14000 views. Only this video reports enough likes to pass 5%.
    sqlx::query(
        "UPDATE content_metric_snapshots SET likes=700, comments=300 WHERE content_item_id=$1 AND views=14000",
    )
    .bind(hit)
    .execute(&pool)
    .await
    .unwrap();

    let feed = |q: radar::OutlierQuery| {
        let (pool, ctx) = (pool.clone(), t.ctx.clone());
        async move { radar::outliers(&pool, &ctx, &q, now).await.unwrap() }
    };
    assert_eq!(
        feed(Default::default()).await.len(),
        3,
        "clear outliers only"
    );
    let all = feed(radar::OutlierQuery {
        min_ratio: Some(0.0),
        window_days: Some(90),
        ..Default::default()
    })
    .await;
    assert!(all.len() > 3, "an explicit score shows ordinary videos too");

    let named = alerts::watch(
        &pool,
        &t.ctx,
        creator,
        alerts::WatchIn {
            tracked: None,
            lists: Some(vec![
                " Competitors ".into(),
                "Competitors".into(),
                "AI".into(),
            ]),
        },
    )
    .await
    .unwrap();
    assert_eq!(named["lists"], json!(["Competitors", "AI"]));
    assert_eq!(named["tracked"], false, "lists do not turn alerts on");
    let watchlist = alerts::external_creators(&pool, &t.ctx, Some(true))
        .await
        .unwrap();
    assert_eq!(
        watchlist.len(),
        1,
        "a creator on a list is on the watchlist"
    );
    for q in [
        radar::OutlierQuery {
            list: Some("Competitors".into()),
            ..Default::default()
        },
        radar::OutlierQuery {
            min_engagement: Some(0.05),
            ..Default::default()
        },
        radar::OutlierQuery {
            q: Some("CA-HIT".into()),
            ..Default::default()
        },
    ] {
        let got = feed(q).await;
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["content_item_id"], json!(hit));
    }
    for q in [
        radar::OutlierQuery {
            list: Some("Nobody".into()),
            ..Default::default()
        },
        radar::OutlierQuery {
            tracked: Some(true),
            ..Default::default()
        },
        radar::OutlierQuery {
            min_views: Some(1e9),
            ..Default::default()
        },
        radar::OutlierQuery {
            q: Some("100%".into()),
            ..Default::default()
        },
    ] {
        assert!(feed(q).await.is_empty());
    }
    let by_engagement = feed(radar::OutlierQuery {
        sort: Some("engagement".into()),
        ..Default::default()
    })
    .await;
    assert_eq!(by_engagement[0]["content_item_id"], json!(hit));
    let bad = radar::OutlierQuery {
        sort: Some("luck".into()),
        ..Default::default()
    };
    assert!(radar::outliers(&pool, &t.ctx, &bad, now).await.is_err());
}

#[tokio::test]
async fn a_video_becomes_a_remix_idea_and_a_staged_script() {
    use core_api::{analysis, ideas, radar, references};
    let pool = pool().await;
    let t = tenant(&pool).await;
    let other = tenant(&pool).await;
    let now = Utc::now();
    radar_fixture(&pool, &t, now).await;
    let hit = item_id(&pool, &t, "cA-hit").await;
    let seven = |v: serde_json::Value| -> radar::Breakdown { serde_json::from_value(v).unwrap() };

    // The breakdown belongs to the workspace, and only the seven variables are accepted.
    let good = json!({"variables": {"hook_format": "Question", "audio": " "}, "why_it_worked": "Clear promise"});
    assert!(
        radar::save_breakdown(&pool, &other.ctx, hit, seven(good.clone()))
            .await
            .is_err()
    );
    assert!(radar::save_breakdown(
        &pool,
        &t.ctx,
        hit,
        seven(json!({"variables": {"luck": "x"}}))
    )
    .await
    .is_err());
    radar::save_breakdown(&pool, &t.ctx, hit, seven(good))
        .await
        .unwrap();
    let detail = radar::content(&pool, &t.ctx, hit, now).await.unwrap();
    assert_eq!(
        detail["breakdown"]["variables"],
        json!({"hook_format": "Question"})
    );

    let new = |ctx| {
        let pool = pool.clone();
        async move {
            let req = ideas::CreateIdea {
                content_item_id: Some(hit),
                platform: "instagram".into(),
                ..Default::default()
            };
            ideas::create(&pool, &ctx, req).await
        }
    };
    assert!(new(other.ctx.clone()).await.is_err(), "not their video");
    let idea = new(t.ctx.clone()).await.unwrap();
    assert_eq!(
        idea.variables,
        json!({"hook_format": {"mode": "keep", "value": "Question"}})
    );
    assert!(idea.source_url.is_some());

    // Plan, research notes, hook template and style: none of them is a new script version.
    let style = references::create(
        &pool,
        &t.ctx,
        references::CreateReference {
            title: "Calm teacher".into(),
            transcript: "Sit down. Breathe. Here is the plan.".into(),
            tags: vec!["calm".into()],
            hook_template: Some("The [noun] nobody tells you about".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let patch = |v: serde_json::Value| -> ideas::PatchIdea { serde_json::from_value(v).unwrap() };
    let foreign = patch(json!({"style_ref_id": style.id}));
    let theirs = ideas::create(
        &pool,
        &other.ctx,
        ideas::CreateIdea {
            brand_id: Some(other.brand),
            title: Some("Their own idea".into()),
            platform: "youtube".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(ideas::patch(&pool, &other.ctx, theirs.id, foreign)
        .await
        .is_err());
    let idea = ideas::patch(
        &pool,
        &t.ctx,
        idea.id,
        patch(json!({
            "variables": {"hook_format": {"mode": "change", "value": "Bold claim"}},
            "research": {"questions": "Does it last?", "points": ["Most people stop in week two"]},
            "hook_template": "The [noun] nobody tells you about", "style_ref_id": style.id, "pitch": "go",
        })),
    )
    .await
    .unwrap();
    assert_eq!((idea.version, idea.pitch.as_deref()), (1, Some("go")));
    assert_eq!(idea.style_ref_id, Some(style.id));

    // The research report is written from the collected video and lists what it cites.
    ideas::research(&pool, &test_cfg(), &t.ctx, idea.id, now)
        .await
        .unwrap();
    let run = claim_one(&pool, "opportunity_brief").await;
    let own = format!("ci:{hit}");
    assert_eq!(run["evidence_ids"][0], json!(own));
    analysis::complete(
        &pool,
        run_id(&run),
        completion(
            &run,
            json!({"summary": "s", "audience_promise": "p", "format": "short", "hook_patterns": ["h"],
                   "limitations": [], "angles": [{"angle": "a", "why_original": "w"}],
                   "hypotheses": [{"hypothesis": "h", "confidence": 0.5, "evidence_ids": [own]}]}),
        ),
    )
    .await
    .unwrap();
    let h = ideas::history(&pool, &t.ctx, idea.id).await.unwrap();
    assert_eq!(h["briefs"][0]["sources"][0]["id"], json!(own));
    assert!(ideas::history(&pool, &other.ctx, idea.id).await.is_err());

    // Two more hooks, then the script: the hook and angle already chosen survive it.
    let edit = |target: &str, selection: &str| ideas::EditIdea {
        target: target.into(),
        instruction: "Make it shorter".into(),
        selection: selection.into(),
    };
    ideas::patch(&pool, &t.ctx, idea.id, patch(json!({"angle": "Mine"})))
        .await
        .unwrap();
    ideas::edit(&pool, &test_cfg(), &t.ctx, idea.id, edit("hooks", ""))
        .await
        .unwrap();
    assert_eq!(
        ideas::edit(&pool, &test_cfg(), &t.ctx, idea.id, edit("hooks", ""))
            .await
            .unwrap_err()
            .code,
        "busy"
    );
    let run = claim_one(&pool, "idea_edit").await;
    analysis::complete(
        &pool,
        run_id(&run),
        completion(&run, json!({"texts": ["Hook A", "Hook B"]})),
    )
    .await
    .unwrap();
    let got = ideas::get(&pool, &t.ctx, idea.id).await.unwrap();
    assert_eq!(
        (got.status.as_str(), &got.hooks),
        ("saved", &json!(["Hook A", "Hook B"]))
    );
    ideas::generate(&pool, &test_cfg(), &t.ctx, idea.id, now)
        .await
        .unwrap();
    let run = claim_one(&pool, "idea_generate").await;
    assert_eq!(run["prompt"]["version"], 2);
    assert_eq!(run["input"]["idea"]["chosen_hook"], "Hook A");
    assert_eq!(
        run["input"]["style"],
        "Sit down. Breathe. Here is the plan."
    );
    let ids = run["evidence_ids"].as_array().unwrap();
    assert!(ids.contains(&json!("note:idea")));
    analysis::complete(
        &pool,
        run_id(&run),
        completion(
            &run,
            json!({"title": "t", "angle": "Other", "hooks": ["X"], "outline": ["o"],
                   "script": "Keep me. Change me. Keep me too.", "evidence_ids": [own, "note:idea"]}),
        ),
    )
    .await
    .unwrap();
    let got = ideas::get(&pool, &t.ctx, idea.id).await.unwrap();
    assert_eq!(got.angle, "Mine");
    assert_eq!(got.hooks, json!(["Hook A", "Hook B"]));
    assert_eq!(
        got.evidence.as_array().unwrap().len(),
        1,
        "notes are no source"
    );

    // An edit touches only the selection, and an ambiguous selection is refused.
    for s in ["eep me", "not there"] {
        assert!(
            ideas::edit(&pool, &test_cfg(), &t.ctx, idea.id, edit("script", s))
                .await
                .is_err()
        );
    }
    ideas::edit(
        &pool,
        &test_cfg(),
        &t.ctx,
        idea.id,
        edit("script", " Change me. "),
    )
    .await
    .unwrap();
    let run = claim_one(&pool, "idea_edit").await;
    analysis::complete(
        &pool,
        run_id(&run),
        completion(&run, json!({"texts": ["Changed."]})),
    )
    .await
    .unwrap();
    let got = ideas::get(&pool, &t.ctx, idea.id).await.unwrap();
    assert_eq!(
        got.script.as_deref(),
        Some("Keep me. Changed. Keep me too.")
    );
    let h = ideas::history(&pool, &t.ctx, idea.id).await.unwrap();
    assert_eq!(
        h["versions"][0]["script"],
        "Keep me. Change me. Keep me too."
    );

    // Clearing the style and the decision.
    let got = ideas::patch(
        &pool,
        &t.ctx,
        idea.id,
        patch(json!({"style_ref_id": null, "pitch": null, "hook_template": ""})),
    )
    .await
    .unwrap();
    assert_eq!(
        (got.style_ref_id, got.pitch, got.hook_template),
        (None, None, None)
    );
}

#[tokio::test]
async fn an_original_idea_can_be_written_from_the_creators_own_points() {
    use core_api::ideas;
    let pool = pool().await;
    let t = tenant(&pool).await;
    let idea = ideas::create(
        &pool,
        &t.ctx,
        ideas::CreateIdea {
            brand_id: Some(t.brand),
            title: Some("What my first hire taught me".into()),
            platform: "youtube".into(),
            source_url: Some("https://example.com/letter".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let now = Utc::now();
    assert_eq!(
        ideas::generate(&pool, &test_cfg(), &t.ctx, idea.id, now)
            .await
            .unwrap_err()
            .code,
        "no_evidence"
    );
    let p = serde_json::from_value(json!({"research": {"points": ["Hire for attitude"]}})).unwrap();
    ideas::patch(&pool, &t.ctx, idea.id, p).await.unwrap();
    ideas::generate(&pool, &test_cfg(), &t.ctx, idea.id, now)
        .await
        .unwrap();
    let run = claim_one(&pool, "idea_generate").await;
    assert_eq!(run["evidence_ids"], json!(["note:idea"]));
}

// ---------- collections and the weekly report ----------

#[tokio::test]
async fn collections_hold_videos_of_their_own_workspace_only() {
    use core_api::collections::{self, CollectionIn};
    let pool = pool().await;
    let (t, other) = (tenant(&pool).await, tenant(&pool).await);
    let now = Utc::now();
    radar_fixture(&pool, &t, now).await;
    let (hit, plain) = (
        item_id(&pool, &t, "cA-hit").await,
        item_id(&pool, &t, "cA-b0").await,
    );
    let new = |name: &str, category: &str| CollectionIn {
        name: name.into(),
        category: category.into(),
    };
    let c = collections::create(&pool, &t.ctx, new(" Split screen ", "formats"))
        .await
        .unwrap();
    assert_eq!(c.name, "Split screen");
    let code = |r: Result<collections::Collection, core_api::error::ApiError>| r.unwrap_err().code;
    assert_eq!(
        code(collections::create(&pool, &t.ctx, new("Split screen", "formats")).await),
        "name_taken"
    );
    assert_eq!(
        code(collections::create(&pool, &t.ctx, new("x", "nope")).await),
        "validation_error"
    );

    for item in [plain, hit, hit] {
        collections::add(&pool, &t.ctx, c.id, item).await.unwrap();
    }
    let got = collections::get(&pool, &t.ctx, c.id, now).await.unwrap();
    let videos = got["videos"].as_array().unwrap();
    assert_eq!(videos.len(), 2, "adding twice changes nothing");
    assert_eq!(videos[0]["content_item_id"], json!(hit), "biggest first");
    assert_eq!(videos[0]["views"], 14000);
    assert_eq!(videos[0]["outlier"], true);

    // Another workspace sees, fills and deletes nothing here, and cannot pull a video across.
    let own = collections::create(&pool, &other.ctx, new("Split screen", "formats"))
        .await
        .unwrap();
    let theirs = &other.ctx;
    assert!(collections::get(&pool, theirs, c.id, now).await.is_err());
    assert!(collections::add(&pool, theirs, c.id, hit).await.is_err());
    assert!(collections::add(&pool, theirs, own.id, hit).await.is_err());
    assert!(collections::remove(&pool, theirs, c.id, hit).await.is_err());
    assert!(collections::delete(&pool, theirs, c.id).await.is_err());

    collections::remove(&pool, &t.ctx, c.id, plain)
        .await
        .unwrap();
    // Retention deletes the video: it leaves the collection, the collection stays.
    sqlx::query("DELETE FROM content_items WHERE id=$1")
        .bind(hit)
        .execute(&pool)
        .await
        .unwrap();
    let left = collections::list(&pool, &t.ctx).await.unwrap();
    assert!(left[0].content_item_ids.is_empty());
    let viewer = AuthCtx {
        role: Role::Viewer,
        ..t.ctx.clone()
    };
    assert!(collections::delete(&pool, &viewer, c.id).await.is_err());
    collections::delete(&pool, &t.ctx, c.id).await.unwrap();
    assert!(collections::list(&pool, &t.ctx).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_weekly_report_covers_one_week_and_is_announced_once() {
    use core_api::{alerts, radar, weekly};
    let pool = pool().await;
    let t = tenant(&pool).await;
    // A past Wednesday, noon UTC: the three hits (72 h old) are Sunday's, in the week before.
    let today = Utc::now().date_naive();
    let monday = today - Duration::days(7 + i64::from(today.weekday().num_days_from_monday()));
    let last = monday - Duration::days(7);
    let now = (monday + Duration::days(2))
        .and_hms_opt(12, 0, 0)
        .unwrap()
        .and_utc();
    radar_fixture(&pool, &t, now).await;
    for ext in ["cA-hit", "cB-hit"] {
        let id = item_id(&pool, &t, ext).await;
        let b = serde_json::from_value(json!({"variables": {"hook_format": "Result first"}}));
        radar::save_breakdown(&pool, &t.ctx, id, b.unwrap())
            .await
            .unwrap();
    }
    let r = weekly::report(&pool, &t.ctx, None, now).await.unwrap();
    assert_eq!(r["week"], json!(last));
    assert_eq!(r["watchlist_only"], false, "nobody is watched yet");
    assert_eq!(r["outliers"].as_array().unwrap().len(), 3);
    assert_eq!(
        r["patterns"]["hook_format"],
        json!([{"value": "Result first", "videos": 2}])
    );
    assert_eq!(r["creators"].as_array().unwrap().len(), 3);

    // Once someone is watched, the list is theirs and the rest are suggestions.
    let creators = alerts::external_creators(&pool, &t.ctx, None)
        .await
        .unwrap();
    let id = creators[0]["id"].as_str().unwrap().parse().unwrap();
    alerts::watch(&pool, &t.ctx, id, watch(true)).await.unwrap();
    let r = weekly::report(&pool, &t.ctx, Some(last), now)
        .await
        .unwrap();
    assert_eq!(r["outliers"].as_array().unwrap().len(), 1);
    assert_eq!(r["outliers_total"], 3);
    assert_eq!(r["creators"].as_array().unwrap().len(), 2);

    let this_week = weekly::report(&pool, &t.ctx, Some(monday), now)
        .await
        .unwrap();
    assert_eq!(this_week["complete"], false);
    assert_eq!(this_week["outliers_total"], 0);
    for off in [1, 7, -371] {
        let bad = Some(monday + Duration::days(off));
        assert!(weekly::report(&pool, &t.ctx, bad, now).await.is_err());
    }

    assert_eq!(weekly::notify(&pool, now).await.unwrap(), 1);
    assert_eq!(weekly::notify(&pool, now).await.unwrap(), 0, "once a week");
    let all = alerts::list(&pool, &t.ctx, true).await.unwrap();
    assert_eq!(all[0].kind, "weekly_report");
    assert_eq!(all[0].link, format!("/radar/weekly?week={last}"));
}

#[tokio::test]
async fn one_workspace_cannot_use_up_everybodys_daily_allowance() {
    let pool = pool().await;
    sqlx::query("DELETE FROM provider_quota_usage")
        .execute(&pool)
        .await
        .unwrap();
    let (a, b) = (tenant(&pool).await, tenant(&pool).await);
    yt_source(&pool, &a).await;
    let youtube = ["youtube_data".to_string()];
    let claim = || ingestion::claim_due(&pool, &youtube, 5);
    let due =
        || sqlx::query("UPDATE sources SET next_run_at=now(), lease_until=NULL").execute(&pool);
    let c = claim().await.unwrap().remove(0);
    sqlx::query("UPDATE ingestion_runs SET quota_units=2000, status='succeeded' WHERE id=$1")
        .bind(c.run_id)
        .execute(&pool)
        .await
        .unwrap();
    due().await.unwrap();
    assert_eq!(claim().await.unwrap().len(), 1, "nobody else wants it");
    yt_source(&pool, &b).await;
    due().await.unwrap();
    let got = claim().await.unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].workspace_id, b.ctx.workspace_id);
}
