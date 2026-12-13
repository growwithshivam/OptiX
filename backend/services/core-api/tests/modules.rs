//! ADR 0024: switching parts of the product off for one workspace.

mod common;

use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use core_api::config::Config;
use core_api::modules::MODULES;
use core_api::{calendar, routes, seed, supervisor, AppState, MIGRATOR};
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

async fn person(pool: &PgPool, ws: Uuid, role: &str) -> (String, Uuid) {
    let token = format!("tok-{}", Uuid::new_v4());
    let s = seed::seed_workspace(
        pool,
        (ws, Uuid::new_v4(), Uuid::new_v4()),
        "W",
        role,
        &token,
    )
    .await
    .unwrap();
    (token, s.brand_id)
}

async fn call(
    app: &axum::Router,
    token: &str,
    method: &str,
    path: &str,
    body: Value,
) -> (u16, Value) {
    let r = Request::builder()
        .method(method)
        .uri(format!("/api/v1{path}"))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(r).await.unwrap();
    let status = res.status().as_u16();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 22)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn app(pool: &PgPool, home: Uuid) -> axum::Router {
    let mut cfg = Config::for_tests(String::new());
    cfg.editor_workspace = Some(home);
    routes::router(AppState::new(pool.clone(), Arc::new(cfg)))
}

#[tokio::test]
async fn every_module_closes_in_one_workspace_only_and_opens_again_with_its_data() {
    let pool = pool().await;
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let (owner, _) = person(&pool, a, "owner").await;
    let (other, _) = person(&pool, b, "owner").await;
    let app = app(&pool, Uuid::new_v4());
    let reads = [
        ("dashboards", "/dashboards/founder"),
        ("directory", "/creator-directory"),
        ("campaigns", "/campaigns"),
        ("payments", "/payments"),
        ("studio", "/studio/projects"),
        ("videos", "/jobs"),
        ("calendar", "/calendar?from=2026-12-01&to=2026-12-07"),
        ("agents", "/skills"),
        ("runs", "/agent-runs"),
        ("radar", "/radar"),
        ("research", "/topics"),
        ("swipe", "/references"),
        ("analytics", "/analytics"),
        ("results", "/results"),
    ];
    assert_eq!(
        reads.len(),
        MODULES.len(),
        "a new module needs a line in this test"
    );
    for (key, path) in reads {
        assert_eq!(call(&app, &owner, "GET", path, json!({})).await.0, 200);
        let at = format!("/workspaces/{a}/modules/{key}");
        for _ in 0..2 {
            let (s, v) = call(&app, &owner, "PUT", &at, json!({"on": false})).await;
            assert_eq!(s, 204, "{key}: {v}");
        }
        let (s, v) = call(&app, &owner, "GET", path, json!({})).await;
        assert_eq!(
            (s, &v["error"]["code"]),
            (403, &json!("module_off")),
            "{key}"
        );
        assert_eq!(call(&app, &other, "GET", path, json!({})).await.0, 200);
        let (_, me) = call(&app, &owner, "GET", "/me", json!({})).await;
        assert!(me["modules_off"].as_array().unwrap().contains(&json!(key)));

        call(&app, &owner, "PUT", &at, json!({"on": true})).await;
        assert_eq!(call(&app, &owner, "GET", path, json!({})).await.0, 200);
    }
    // Repeating a switch is not a second event.
    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND action IN ('module.on', 'module.off')",
    )
    .bind(a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(events, 2 * MODULES.len() as i64);
    let (_, log) = call(&app, &owner, "GET", "/activity?limit=1", json!({})).await;
    assert!(
        MODULES.iter().any(|m| log["items"][0]["module"] == m.key),
        "{log}"
    );
}

#[tokio::test]
async fn a_module_is_off_while_one_it_needs_is_off_and_there_is_no_way_around() {
    let pool = pool().await;
    let ws = Uuid::new_v4();
    let (owner, brand) = person(&pool, ws, "owner").await;
    let app = app(&pool, Uuid::new_v4());
    let put = format!("/workspaces/{ws}/modules");
    call(
        &app,
        &owner,
        "PUT",
        &format!("{put}/videos"),
        json!({"on": false}),
    )
    .await;
    let nil = Uuid::nil();
    for path in [
        "/calendar/plan".to_string(),
        "/results".into(),
        "/agent-runs".into(),
        format!("/ideas/{nil}/job"),
        format!("/jobs/{nil}/approve"),
    ] {
        let (s, v) = call(&app, &owner, "POST", &path, json!({})).await;
        assert_eq!(
            (s, &v["error"]["code"]),
            (403, &json!("module_off")),
            "{path}"
        );
    }
    // The page says which one is off itself, and which one only waits for it.
    let (_, v) = call(&app, &owner, "GET", &put, json!({})).await;
    let of = |k: &str| {
        let i = v["items"].as_array().unwrap();
        i.iter().find(|m| m["key"] == k).unwrap().clone()
    };
    assert_eq!(
        (&of("videos")["on"], &of("videos")["works"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(
        (&of("calendar")["on"], &of("calendar")["works"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(
        v["workspaces"],
        json!([]),
        "an ordinary owner sees no other workspace"
    );

    // The background plan does not fill the calendar of a workspace that switched it off.
    sqlx::query(
        "INSERT INTO topics (id, workspace_id, brand_id, title, dedup_key, scores, score, synthetic)
         VALUES (gen_random_uuid(), $1, $2, 'A topic', 'a topic', '{}', 50, true)",
    )
    .bind(ws)
    .bind(brand)
    .execute(&pool)
    .await
    .unwrap();
    let friday = "2026-12-11T06:00:00Z".parse().unwrap();
    assert_eq!(calendar::auto_plan(&pool, friday).await.unwrap(), 0);
    call(
        &app,
        &owner,
        "PUT",
        &format!("{put}/videos"),
        json!({"on": true}),
    )
    .await;
    assert_eq!(calendar::auto_plan(&pool, friday).await.unwrap(), 1);
}

#[tokio::test]
async fn the_site_admin_decides_for_every_workspace_and_others_only_for_their_own() {
    let pool = pool().await;
    let (home, b) = (Uuid::new_v4(), Uuid::new_v4());
    let (admin, _) = person(&pool, home, "owner").await;
    let (helper, _) = person(&pool, home, "editor").await;
    let (owner, _) = person(&pool, b, "owner").await;
    let (editor, _) = person(&pool, b, "editor").await;
    let app = app(&pool, home);
    let at = |ws: Uuid| format!("/workspaces/{ws}/modules/radar");
    let off = json!({"on": false});
    let on = json!({"on": true});

    assert_eq!(call(&app, &editor, "PUT", &at(b), off.clone()).await.0, 403);
    assert_eq!(call(&app, &helper, "PUT", &at(b), off.clone()).await.0, 403);
    assert_eq!(
        call(&app, &owner, "PUT", &at(home), off.clone()).await.0,
        404
    );
    let see = format!("/workspaces/{home}/modules");
    assert_eq!(call(&app, &owner, "GET", &see, json!({})).await.0, 404);
    assert_eq!(call(&app, &helper, "GET", &see, json!({})).await.0, 200);
    let (_, v) = call(&app, &admin, "GET", &see, json!({})).await;
    assert_eq!(v["workspaces"].as_array().unwrap().len(), 2);

    // The owner switched it off; the admin does too, and then only the admin opens it.
    assert_eq!(call(&app, &owner, "PUT", &at(b), off.clone()).await.0, 204);
    assert_eq!(call(&app, &owner, "PUT", &at(b), on.clone()).await.0, 204);
    assert_eq!(call(&app, &owner, "PUT", &at(b), off.clone()).await.0, 204);
    assert_eq!(call(&app, &admin, "PUT", &at(b), off.clone()).await.0, 204);
    let (s, v) = call(&app, &owner, "PUT", &at(b), on.clone()).await;
    assert_eq!((s, &v["error"]["code"]), (409, &json!("module_locked")));
    // Off again by the owner does not take the lock away.
    call(&app, &owner, "PUT", &at(b), off).await;
    assert_eq!(call(&app, &owner, "PUT", &at(b), on.clone()).await.0, 409);
    assert_eq!(call(&app, &admin, "PUT", &at(b), on).await.0, 204);
    assert_eq!(call(&app, &owner, "GET", "/radar", json!({})).await.0, 200);
    let (s, _) = call(
        &app,
        &admin,
        "PUT",
        &format!("/workspaces/{}/modules/radar", Uuid::new_v4()),
        json!({"on": false}),
    )
    .await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn a_running_plan_and_the_approvals_page_respect_the_switch() {
    let pool = pool().await;
    let ws = Uuid::new_v4();
    let (owner, brand) = person(&pool, ws, "owner").await;
    let app = app(&pool, Uuid::new_v4());
    let cfg = Config::for_tests(String::new());
    let (s, run) = call(
        &app,
        &owner,
        "POST",
        "/agent-runs",
        json!({"objective": "One video for the test", "brand_id": brand, "platforms": ["instagram"], "max_parallel": 1,
               "nodes": [{"key": "v1", "topic": "A topic for a video", "target_seconds": 45, "depends_on": []}]}),
    )
    .await;
    assert_eq!(s, 202, "{run}");
    sqlx::query("UPDATE agent_runs SET status='active' WHERE workspace_id=$1")
        .bind(ws)
        .execute(&pool)
        .await
        .unwrap();
    for (action, subject) in [
        ("campaign.plan", Uuid::new_v4()),
        ("run.dispatch", Uuid::new_v4()),
    ] {
        sqlx::query(
            "INSERT INTO approval_requests (id, workspace_id, action, subject_id, action_digest, policy_version,
                                            summary, status, expires_at)
             VALUES ($1,$2,$3,$1,repeat('a', 64),'x','DEMO','pending', now() + interval '1 hour')",
        )
        .bind(subject)
        .bind(ws)
        .bind(action)
        .execute(&pool)
        .await
        .unwrap();
        let key = if action == "run.dispatch" {
            "runs"
        } else {
            "campaigns"
        };
        let put = format!("/workspaces/{ws}/modules/{key}");
        let waits = |v: &Value| {
            let i = v["items"].as_array().unwrap();
            i.iter().any(|r| r["id"] == json!(subject))
        };
        assert!(waits(
            &call(&app, &owner, "GET", "/approval-requests", json!({}))
                .await
                .1
        ));
        call(&app, &owner, "PUT", &put, json!({"on": false})).await;
        assert!(!waits(
            &call(&app, &owner, "GET", "/approval-requests", json!({}))
                .await
                .1
        ));
        let at = format!("/approval-requests/{subject}/resolve");
        let (s, v) = call(
            &app,
            &owner,
            "POST",
            &at,
            json!({"decision": "approved", "action_digest": "a".repeat(64)}),
        )
        .await;
        assert_eq!(
            (s, &v["error"]["code"]),
            (403, &json!("module_off")),
            "{action}"
        );
        call(&app, &owner, "PUT", &put, json!({"on": true})).await;
    }

    for key in ["videos", "runs"] {
        let put = format!("/workspaces/{ws}/modules/{key}");
        call(&app, &owner, "PUT", &put, json!({"on": false})).await;
        assert_eq!(supervisor::tick(&pool, &cfg).await.unwrap(), 0, "{key}");
        call(&app, &owner, "PUT", &put, json!({"on": true})).await;
    }
    assert_eq!(supervisor::tick(&pool, &cfg).await.unwrap(), 1);

    sqlx::query("UPDATE content_jobs SET status='AWAITING_APPROVAL' WHERE workspace_id=$1")
        .bind(ws)
        .execute(&pool)
        .await
        .unwrap();
    let put = format!("/workspaces/{ws}/modules/videos");
    for (on, n) in [(false, 0), (true, 1)] {
        call(&app, &owner, "PUT", &put, json!({"on": on})).await;
        let (_, v) = call(&app, &owner, "GET", "/approvals", json!({})).await;
        assert_eq!(v["items"].as_array().unwrap().len(), n);
    }
}
