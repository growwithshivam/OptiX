//! Optivon AIx: role dashboards with hand-calculated numbers, targets, and demo requests.

mod common;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_api::{config::Config, routes, seed, AppState, MIGRATOR};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn pool() -> PgPool {
    let url = common::test_db_url();
    let pool = PgPool::connect(&url).await.unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    sqlx::query("TRUNCATE workspaces, users CASCADE")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

struct Person {
    user: Uuid,
    brand: Uuid,
    token: String,
}

async fn member(pool: &PgPool, ws: Uuid, role: &str, duties: &[&str]) -> Person {
    let (user, brand, token) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4().to_string());
    let name = format!("w{user}");
    seed::seed_workspace(pool, (ws, user, brand), &name, role, &token)
        .await
        .unwrap();
    sqlx::query("UPDATE memberships SET duties=$3 WHERE workspace_id=$1 AND user_id=$2")
        .bind(ws)
        .bind(user)
        .bind(duties)
        .execute(pool)
        .await
        .unwrap();
    Person { user, brand, token }
}

fn app(pool: &PgPool, home: Uuid) -> axum::Router {
    let mut cfg = Config::for_tests(String::new());
    cfg.editor_workspace = Some(home);
    routes::router(AppState::new(pool.clone(), Arc::new(cfg)))
}

async fn call(
    app: &axum::Router,
    token: Option<&str>,
    method: &str,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let mut r = Request::builder()
        .method(method)
        .uri(format!("/api/v1{path}"))
        .header("content-type", "application/json");
    if let Some(t) = token {
        r = r.header("authorization", format!("Bearer {t}"));
    }
    let res = app
        .clone()
        .oneshot(r.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// One video. `sql` sees $1 workspace, $2 job, $3 user and adds what happened to it.
async fn video(pool: &PgPool, ws: Uuid, p: &Person, status: &str, sql: &[&str]) -> Uuid {
    let job = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO content_jobs (id, workspace_id, brand_id, topic, format, language, target_seconds, status, budget_minor)
         VALUES ($1,$2,$3,'A topic','short','en',30,$4,1000)",
    )
    .bind(job)
    .bind(ws)
    .bind(p.brand)
    .bind(status)
    .execute(pool)
    .await
    .unwrap();
    for q in sql {
        sqlx::query(&format!(
            "WITH i AS (SELECT $1::uuid AS ws, $2::uuid AS job, $3::uuid AS usr) {q}"
        ))
        .bind(ws)
        .bind(job)
        .bind(p.user)
        .execute(pool)
        .await
        .unwrap();
    }
    job
}

fn approval(decision: &str, at: &str) -> String {
    format!("INSERT INTO approvals (id, workspace_id, job_id, version, artifact_hash, actor, decision, created_at)
             SELECT gen_random_uuid(), ws, job, 1, 'x', usr, '{decision}', '{at}' FROM i")
}

async fn post(pool: &PgPool, ws: Uuid, p: &Person, job: Uuid, at: &str, metrics: Value) {
    let (account, queue, post) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    sqlx::query("INSERT INTO channel_accounts (id, workspace_id, platform, label, mode, created_by) VALUES ($1,$2,'instagram','a','mock',$3)")
        .bind(account).bind(ws).bind(p.user).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO publishing_queue (id, workspace_id, job_id, job_version, artifact_hash, platform, account_id, scheduled_at, status, operation_id)
                 VALUES ($1,$2,$3,1,'x','instagram',$4,now(),'published',gen_random_uuid())")
        .bind(queue).bind(ws).bind(job).bind(account).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO published_posts (id, workspace_id, queue_id, job_id, platform, external_id, url, synthetic, published_at)
                 VALUES ($1,$2,$3,$4,'instagram','e','u',true,$5::timestamptz)")
        .bind(post).bind(ws).bind(queue).bind(job).bind(at).execute(pool).await.unwrap();
    // An older, smaller reading must not be added to the latest one.
    for (window, seen, m) in [
        ("d1", "2026-11-01T00:00Z", json!({"views": 1, "likes": 1})),
        ("d3", "2026-11-03T00:00Z", metrics),
    ] {
        sqlx::query("INSERT INTO analytics_snapshots (id, workspace_id, post_id, job_id, platform, snapshot_window, observed_at, metrics, source, synthetic)
                     VALUES (gen_random_uuid(),$1,$2,$3,'instagram',$4,$5::timestamptz,$6,'mock',true)")
            .bind(ws).bind(post).bind(job).bind(window).bind(seen).bind(m).execute(pool).await.unwrap();
    }
}

fn kpi<'a>(board: &'a Value, key: &str) -> &'a Value {
    board["kpis"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["key"] == key)
        .unwrap_or_else(|| panic!("{key} is not on the {} board", board["role"]))
}

const NOV: &str = "from=2026-11-01&to=2026-11-30";

#[tokio::test]
async fn numbers_match_a_hand_calculation() {
    let pool = pool().await;
    let (ws, other) = (Uuid::new_v4(), Uuid::new_v4());
    let me = member(&pool, ws, "owner", &[]).await;
    let stranger = member(&pool, other, "owner", &[]).await;
    let app = app(&pool, ws);

    // Two posts in November. The first went out at 00:30 on 1 November in India, still October in UTC.
    let ready = "INSERT INTO job_events (workspace_id, job_id, event_type, created_at) SELECT ws, job, 'job.awaiting_approval', '2026-11-10T00:00Z' FROM i";
    let task = |status: &str, attempt: i32, secs: i32| {
        format!("INSERT INTO tasks (id, workspace_id, job_id, stage, capability, status, attempt, idempotency_key, created_at, completed_at)
                 SELECT gen_random_uuid(), ws, job, 'script', 'ai', '{status}', {attempt}, gen_random_uuid()::text,
                        '2026-11-10T00:00Z', '2026-11-10T00:00Z'::timestamptz + interval '{secs} seconds' FROM i")
    };
    let cost = "INSERT INTO usage_ledger (id, workspace_id, job_id, kind, provider, amount_minor, created_at) SELECT gen_random_uuid(), ws, job, 'actual', 'm', 5000, '2026-11-10T00:00Z' FROM i";
    let held = "INSERT INTO usage_ledger (id, workspace_id, job_id, kind, provider, amount_minor, created_at) SELECT gen_random_uuid(), ws, job, 'reservation', 'm', 999999, '2026-11-10T00:00Z' FROM i";
    let a = video(
        &pool,
        ws,
        &me,
        "PUBLISHED",
        &[
            ready,
            &approval("rejected", "2026-11-10T02:00Z"),
            &approval("approved", "2026-11-10T06:00Z"),
            &task("succeeded", 1, 10),
            &task("succeeded", 2, 10),
            &task("failed", 3, 10),
            cost,
            held,
        ],
    )
    .await;
    let b = video(
        &pool,
        ws,
        &me,
        "PUBLISHED",
        &[&approval("approved", "2026-11-12T00:00Z"), cost],
    )
    .await;
    post(&pool, ws, &me, a, "2026-10-31T19:00Z", json!({"views": 100, "likes": 5, "comments": 1, "shares": 1, "saves": 1, "avg_view_seconds": 10})).await;
    post(
        &pool,
        ws,
        &me,
        b,
        "2026-11-20T00:00Z",
        json!({"views": 300, "likes": 4, "avg_view_seconds": 20}),
    )
    .await;
    let waiting = video(&pool, ws, &me, "AWAITING_APPROVAL", &[]).await;
    // Somebody else's work must not show up here.
    let x = video(
        &pool,
        other,
        &stranger,
        "PUBLISHED",
        &[&approval("approved", "2026-11-12T00:00Z"), cost],
    )
    .await;
    post(
        &pool,
        other,
        &stranger,
        x,
        "2026-11-20T00:00Z",
        json!({"views": 9000}),
    )
    .await;

    let (s, creator) = call(
        &app,
        Some(&me.token),
        "GET",
        &format!("/dashboards/creator?{NOV}"),
        json!(null),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{creator}");
    assert_eq!(kpi(&creator, "published")["value"], 2.0);
    assert_eq!(kpi(&creator, "published")["previous"], 0.0);
    assert_eq!(kpi(&creator, "published")["demo"], true);
    assert_eq!(kpi(&creator, "engagement")["value"], 3.0); // (8 + 4) / 400
    assert_eq!(kpi(&creator, "watch_time")["value"], 17.5); // (100*10 + 300*20) / 400
    assert_eq!(kpi(&creator, "cost_per_post")["value"], 5000.0);
    let rate = kpi(&creator, "approval_rate")["value"].as_f64().unwrap();
    assert!((rate - 200.0 / 3.0).abs() < 1e-9);
    // Nothing planned and no lead ever recorded: unknown, not zero.
    assert_eq!(kpi(&creator, "on_time")["value"], Value::Null);
    assert_eq!(kpi(&creator, "leads")["value"], Value::Null);
    assert!(creator["unmeasured"]
        .as_array()
        .unwrap()
        .iter()
        .any(|u| u["key"] == "retention_3s"));
    assert_eq!(creator["series"]["days"].as_array().unwrap().len(), 30);
    assert_eq!(creator["series"]["values"][0], 1);
    assert_eq!(creator["attention"][0]["link"], format!("/jobs/{waiting}"));

    let (_, ops) = call(
        &app,
        Some(&me.token),
        "GET",
        &format!("/dashboards/devops?{NOV}"),
        json!(null),
    )
    .await;
    let ok = kpi(&ops, "job_success")["value"].as_f64().unwrap();
    assert!((ok - 200.0 / 3.0).abs() < 1e-9);
    assert_eq!(kpi(&ops, "failed_tasks")["value"], 1.0);
    assert_eq!(kpi(&ops, "stage_p95")["value"], 10.0);
    let (_, growth) = call(
        &app,
        Some(&me.token),
        "GET",
        &format!("/dashboards/brand_growth?{NOV}"),
        json!(null),
    )
    .await;
    assert_eq!(kpi(&growth, "approval_wait")["value"], 4.0); // median of 2 h and 6 h
    assert_eq!(kpi(&growth, "backlog")["value"], 1.0);

    // Every role's screen works, for all channels and for one; another workspace's channel does not exist here.
    for role in [
        "founder",
        "brand",
        "creator",
        "creator_ops",
        "brand_growth",
        "marketer",
        "fde",
        "devops",
    ] {
        for q in ["".to_string(), format!("?brand_id={}", me.brand)] {
            let (s, b) = call(
                &app,
                Some(&me.token),
                "GET",
                &format!("/dashboards/{role}{q}"),
                json!(null),
            )
            .await;
            assert_eq!(s, StatusCode::OK, "{role}{q}: {b}");
        }
    }
    let path = format!("/dashboards/brand?brand_id={}", stranger.brand);
    assert_eq!(
        call(&app, Some(&me.token), "GET", &path, json!(null))
            .await
            .0,
        404
    );
    let path = "/dashboards/brand?from=2026-11-30&to=2026-11-01";
    assert_eq!(
        call(&app, Some(&me.token), "GET", path, json!(null))
            .await
            .0,
        422
    );
    assert_eq!(
        call(
            &app,
            Some(&me.token),
            "GET",
            "/dashboards/king",
            json!(null)
        )
        .await
        .0,
        404
    );
}

#[tokio::test]
async fn a_role_opens_its_own_screen_and_only_owners_set_targets() {
    let pool = pool().await;
    let ws = Uuid::new_v4();
    let owner = member(&pool, ws, "owner", &[]).await;
    let marketer = member(&pool, ws, "editor", &["marketer"]).await;
    let client = member(&pool, ws, "viewer", &["brand"]).await;
    let app = app(&pool, ws);
    for (who, role, want) in [
        (&marketer, "marketer", 200),
        (&marketer, "founder", 403),
        (&marketer, "devops", 403),
        (&client, "brand", 200),
        (&client, "creator_ops", 403),
    ] {
        let path = format!("/dashboards/{role}");
        let (s, _) = call(&app, Some(&who.token), "GET", &path, json!(null)).await;
        assert_eq!(s.as_u16(), want, "{role}");
    }
    assert_eq!(
        call(&app, None, "GET", "/dashboards/brand", json!(null))
            .await
            .0,
        401
    );

    let t = "/kpi-targets/published";
    let set = |target: f64, from: &str| json!({"target": target, "effective_from": from});
    assert_eq!(
        call(
            &app,
            Some(&marketer.token),
            "POST",
            t,
            set(1.0, "2026-01-01")
        )
        .await
        .0,
        403
    );
    for (target, from) in [(30.0, "2026-01-01"), (60.0, "2026-11-01")] {
        assert_eq!(
            call(&app, Some(&owner.token), "POST", t, set(target, from))
                .await
                .0,
            204
        );
    }
    assert_eq!(
        call(
            &app,
            Some(&owner.token),
            "POST",
            "/kpi-targets/on_time",
            json!({"target": 101})
        )
        .await
        .0,
        422
    );
    // The target in force on the period's last day, scaled to its length.
    for (q, month, period) in [
        ("from=2026-10-01&to=2026-10-30", 30.0, 30.0),
        ("from=2026-11-01&to=2026-11-15", 60.0, 30.0),
    ] {
        let (_, b) = call(
            &app,
            Some(&owner.token),
            "GET",
            &format!("/dashboards/creator?{q}"),
            json!(null),
        )
        .await;
        let k = kpi(&b, "published");
        assert_eq!(
            (&k["target"], &k["target_for_period"]),
            (&json!(month), &json!(period))
        );
        assert_eq!(k["target_is_proposal"], false);
        assert_eq!(kpi(&b, "on_time")["target_is_proposal"], true);
    }
    let (_, h) = call(&app, Some(&client.token), "GET", t, json!(null)).await;
    assert_eq!(h["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn demo_requests_reach_only_the_home_owner() {
    let pool = pool().await;
    let (home, other) = (Uuid::new_v4(), Uuid::new_v4());
    let owner = member(&pool, home, "owner", &[]).await;
    let editor = member(&pool, home, "editor", &[]).await;
    let stranger = member(&pool, other, "owner", &[]).await;
    let app = app(&pool, home);
    let ask = |email: &str, goal: &str| json!({"name": "Asha", "email": email, "company": "Chai Co", "industry": "d2c", "goal": goal, "consent": true});
    let p = "/demo-requests";
    assert_eq!(
        call(&app, None, "POST", p, ask("A@Chai.example", "First"))
            .await
            .0,
        204
    );
    assert_eq!(
        call(&app, None, "POST", p, ask("a@chai.example ", "Second"))
            .await
            .0,
        204
    );
    let mut bad = [
        ask("nope", "x"),
        ask("a@b.example", " "),
        ask("a@b.example", "x"),
        ask("a@b.example", "x"),
    ];
    bad[2]["consent"] = json!(false);
    bad[3]["industry"] = json!("spies");
    for b in bad {
        assert_eq!(call(&app, None, "POST", p, b).await.0, 422);
    }
    for (who, want) in [(None, 401), (Some(&editor), 404), (Some(&stranger), 404)] {
        let t = who.map(|w| w.token.as_str());
        assert_eq!(call(&app, t, "GET", p, json!(null)).await.0.as_u16(), want);
    }
    let t = Some(owner.token.as_str());
    let (_, list) = call(&app, t, "GET", p, json!(null)).await;
    let items = list["items"].as_array().unwrap();
    assert_eq!(
        (items.len(), &items[0]["goal"], &items[0]["email"]),
        (1, &json!("Second"), &json!("a@chai.example"))
    );
    let one = format!("{p}/{}", items[0]["id"].as_str().unwrap());
    let close = json!({"status": "closed"});
    assert_eq!(
        call(&app, Some(&stranger.token), "PATCH", &one, close.clone())
            .await
            .0,
        404
    );
    assert_eq!(call(&app, t, "PATCH", &one, close).await.0, 204);
    // Asking after the first request was closed opens a new one.
    assert_eq!(
        call(&app, None, "POST", p, ask("a@chai.example", "Third"))
            .await
            .0,
        204
    );
    assert_eq!(
        call(&app, t, "PATCH", &one, json!({"status": "new"}))
            .await
            .0,
        409
    );
    assert_eq!(call(&app, t, "DELETE", &one, json!(null)).await.0, 204);
    // The public form is limited.
    let mut last = StatusCode::OK;
    for i in 0..12 {
        last = call(&app, None, "POST", p, ask(&format!("p{i}@x.example"), "x"))
            .await
            .0;
    }
    assert_eq!(last, 429);
}
