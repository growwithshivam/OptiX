//! Voice-overs and the creator's own plan (ADR 0029).
//! Same disposable database as integration.rs (TEST_DATABASE_URL, --test-threads=1).

mod common;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_api::{config::Config, routes, seed, skills, AppState, MIGRATOR};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

/// ₹2.70 a minute, so a script of 600 characters sets aside exactly that.
const PRICE: i64 = 270;

struct App {
    pool: PgPool,
    router: axum::Router,
}

impl App {
    /// The same people and data on a server started with another price for Google.
    fn restarted(&self, price: Option<i64>) -> Self {
        let mut cfg = Config::for_tests(String::new());
        cfg.gemini_tts_paise = price;
        let router = routes::router(AppState::new(self.pool.clone(), Arc::new(cfg)));
        Self {
            pool: self.pool.clone(),
            router,
        }
    }

    async fn new(price: Option<i64>) -> Self {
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
        let mut cfg = Config::for_tests(String::new());
        cfg.gemini_tts_paise = price;
        // Any video job is refused at this cap, so a voice-over that works does not depend on it.
        cfg.monthly_budget_minor = 1;
        let router = routes::router(AppState::new(pool.clone(), Arc::new(cfg)));
        Self { pool, router }
    }

    async fn creator(&self) -> (Uuid, String) {
        let token = format!("tok-{}-{}", Uuid::new_v4(), Uuid::new_v4());
        let ids = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let w = seed::seed_workspace(&self.pool, ids, "W", "owner", &token)
            .await
            .unwrap();
        (w.workspace_id, token)
    }

    async fn call(&self, method: &str, path: &str, who: &str, body: Value) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(format!("/api/v1/{path}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {who}"))
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 22)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn overview(&self, who: &str) -> Value {
        self.call("GET", "studio/overview", who, json!(null))
            .await
            .1
    }

    async fn plan(&self, who: &str, kind: &str, budget: Option<i64>) -> (StatusCode, Value) {
        let terms = self.overview(who).await["terms"].clone();
        let body = json!({"kind": kind, "budget_minor": budget, "terms": terms, "adult": true});
        self.call("PUT", "studio/plan", who, body).await
    }

    async fn project(&self, who: &str) -> String {
        let empty = json!({"version": 1, "ratio": "9:16", "fit": "fill", "clips": []});
        let body = json!({"title": "My short", "kind": "viral", "composition": empty});
        let (s, p) = self.call("POST", "studio/projects", who, body).await;
        assert_eq!(s, StatusCode::CREATED, "{p}");
        p["id"].as_str().unwrap().into()
    }

    async fn speak(&self, who: &str, project: &str, chars: usize) -> (StatusCode, Value) {
        let body = json!({"text": "a".repeat(chars), "voice": "Kore", "style": "natural"});
        self.call(
            "POST",
            &format!("studio/projects/{project}/voice"),
            who,
            body,
        )
        .await
    }

    async fn claim(&self) -> (Uuid, Uuid, Value) {
        let r = skills::claim(&self.pool, &["media".into()], "w")
            .await
            .unwrap()
            .expect("a run to claim");
        let id = |k: &str| r[k].as_str().unwrap().parse().unwrap();
        (
            id("run_id"),
            id("lease_token"),
            r["input"]["params"].clone(),
        )
    }

    /// What the media worker sends back for a voice-over that cost `cost`.
    async fn spoken(&self, cost: i64) -> Value {
        let (run, lease, p) = self.claim().await;
        assert_eq!(p["op"], "speak");
        let out = json!({"key": p["key"], "bytes": 480_044, "duration_ms": 10_000, "has_audio": true,
                         "peaks": [1, 2]});
        skills::complete(&self.pool, run, lease, out, cost, "studio")
            .await
            .unwrap();
        p
    }

    async fn fail(&self, code: &str, retry: bool) {
        let (run, lease, _) = self.claim().await;
        skills::fail(&self.pool, run, lease, code, "no", retry, (0, ""))
            .await
            .unwrap();
    }

    async fn spent(&self, who: &str) -> i64 {
        self.overview(who).await["spent_minor"].as_i64().unwrap()
    }
}

#[tokio::test]
async fn a_creator_chooses_a_plan_first_and_nothing_is_chosen_for_them() {
    let app = App::new(Some(PRICE)).await;
    let (_, a) = app.creator().await;
    let p = app.project(&a).await;
    let o = app.overview(&a).await;
    assert_eq!(
        o["plan"],
        json!(null),
        "no default plan and no default limit"
    );
    assert_eq!(o["voice"]["provider"], "gemini");
    let (s, e) = app.speak(&a, &p, 600).await;
    assert_eq!(
        (s, &e["error"]["code"]),
        (StatusCode::FORBIDDEN, &json!("studio_plan_needed"))
    );

    let terms = o["terms"].clone();
    for (bad, want) in [
        (
            json!({"kind": "budget", "terms": terms, "adult": true}),
            422,
        ),
        (
            json!({"kind": "budget", "budget_minor": 0, "terms": terms, "adult": true}),
            422,
        ),
        (
            json!({"kind": "payg", "budget_minor": 500, "terms": terms, "adult": true}),
            422,
        ),
        (json!({"kind": "free", "terms": terms, "adult": true}), 422),
        (json!({"kind": "payg", "terms": terms, "adult": false}), 422),
        (
            json!({"kind": "payg", "terms": "2020-01-01", "adult": true}),
            409,
        ),
    ] {
        let (s, e) = app.call("PUT", "studio/plan", &a, bad.clone()).await;
        assert_eq!(s.as_u16(), want, "{bad}: {e}");
    }
    let (s, v) = app.plan(&a, "budget", Some(20_000)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        (&v["kind"], &v["budget_minor"]),
        (&json!("budget"), &json!(20_000))
    );
    // Another creator is not touched by it.
    let (_, b) = app.creator().await;
    assert_eq!(app.overview(&b).await["plan"], json!(null));
    // Changing the plan keeps the date the terms were accepted, and both choices are on record.
    let (_, w) = app.plan(&a, "payg", None).await;
    assert_eq!(
        (&w["kind"], &w["budget_minor"]),
        (&json!("payg"), &json!(null))
    );
    assert_eq!(w["accepted_at"], v["accepted_at"]);
    let (n,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM audit_events WHERE action='studio.plan_chosen'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(n, 2);
    // When the terms change, the person is asked again before anything is sent.
    sqlx::query("UPDATE memberships SET studio_terms='2020-01-01' WHERE studio_plan IS NOT NULL")
        .execute(&app.pool)
        .await
        .unwrap();
    assert_eq!(app.speak(&a, &p, 600).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn accepting_the_practice_voice_is_not_a_yes_to_google() {
    let app = App::new(None).await;
    let (_, a) = app.creator().await;
    let p = app.project(&a).await;
    assert_eq!(app.overview(&a).await["voice"]["provider"], "practice");
    assert_eq!(app.plan(&a, "budget", Some(20_000)).await.0, StatusCode::OK);
    assert_eq!(app.overview(&a).await["plan"]["terms_current"], json!(true));

    let google = app.restarted(Some(PRICE));
    let plan = google.overview(&a).await["plan"].clone();
    assert_eq!(
        (&plan["terms_current"], &plan["budget_minor"]),
        (&json!(false), &json!(20_000))
    );
    let (s, e) = google.speak(&a, &p, 600).await;
    assert_eq!(
        (s, &e["error"]["code"]),
        (StatusCode::FORBIDDEN, &json!("studio_plan_needed"))
    );
}

#[tokio::test]
async fn a_budget_is_never_passed_even_by_two_requests_at_once() {
    let app = App::new(Some(PRICE)).await;
    let (_, a) = app.creator().await;
    app.plan(&a, "budget", Some(400)).await;
    let (p, q) = (app.project(&a).await, app.project(&a).await);
    let (x, y) = tokio::join!(app.speak(&a, &p, 600), app.speak(&a, &q, 600));
    let mut codes = [x.0.as_u16(), y.0.as_u16()];
    codes.sort();
    assert_eq!(codes, [202, 402], "{x:?} {y:?}");
    assert_eq!(app.spent(&a).await, 270);
    // The real cost replaces what was set aside, which leaves room for the next one.
    app.spoken(45).await;
    assert_eq!(app.spent(&a).await, 45);
    let free = if x.0 == StatusCode::ACCEPTED { &q } else { &p };
    assert_eq!(app.speak(&a, free, 600).await.0, StatusCode::ACCEPTED);
    // Raising the limit is the creator's own choice.
    let used = if free == &p { &q } else { &p };
    assert_eq!(
        app.speak(&a, used, 600).await.0,
        StatusCode::PAYMENT_REQUIRED
    );
    app.plan(&a, "budget", Some(1_000)).await;
    assert_eq!(app.speak(&a, used, 600).await.0, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn pay_as_you_go_has_no_limit_and_is_kept_apart_from_the_workspace_cap() {
    let app = App::new(Some(PRICE)).await;
    let (ws, a) = app.creator().await;
    app.plan(&a, "payg", None).await;
    let p = app.project(&a).await;
    for n in 1..=3 {
        let (s, v) = app.speak(&a, &p, 5_000).await;
        assert_eq!(
            (s, &v["estimate_minor"]),
            (StatusCode::ACCEPTED, &json!(2_250))
        );
        assert_eq!(
            app.speak(&a, &p, 10).await.0,
            StatusCode::CONFLICT,
            "one at a time"
        );
        app.spoken(2_000).await;
        assert_eq!(app.spent(&a).await, 2_000 * n);
        // Its captions are queued next; clear them away.
        let (run, lease, p) = app.claim().await;
        assert_eq!(p["op"], "transcribe");
        skills::fail(&app.pool, run, lease, "x", "x", false, (0, ""))
            .await
            .unwrap();
    }
    let (_, usage) = app.call("GET", "usage", &a, json!(null)).await;
    assert_eq!(usage["committed_minor"], 0, "{usage}");
    let (rows,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM usage_ledger WHERE workspace_id=$1 AND kind='actual' AND provider='gemini-tts'",
    )
    .bind(ws)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(rows, 3, "every cost is on record once");
}

#[tokio::test]
async fn what_was_set_aside_comes_back_only_when_google_cannot_have_charged() {
    let app = App::new(Some(PRICE)).await;
    let (_, a) = app.creator().await;
    app.plan(&a, "payg", None).await;
    let p = app.project(&a).await;
    // Refused by Google: free. A retry keeps the amount set aside.
    app.speak(&a, &p, 600).await;
    app.fail("rate_limited", true).await;
    assert_eq!(app.spent(&a).await, 270);
    sqlx::query("UPDATE skill_runs SET run_after=now()")
        .execute(&app.pool)
        .await
        .unwrap();
    app.fail("invalid_request", false).await;
    assert_eq!(app.spent(&a).await, 0);
    // No answer: it may have been charged, so it counts.
    app.speak(&a, &p, 600).await;
    app.fail("maybe_billed", false).await;
    assert_eq!(app.spent(&a).await, 270);
    // Cancelled before a worker had it: free. After: it counts.
    let cancel = |run: String| async move { format!("studio/runs/{run}/cancel") };
    let (_, v) = app.speak(&a, &p, 600).await;
    let path = cancel(v["run_id"].as_str().unwrap().into()).await;
    assert_eq!(
        app.call("POST", &path, &a, json!({})).await.0,
        StatusCode::OK
    );
    assert_eq!(app.spent(&a).await, 270);
    let (_, v) = app.speak(&a, &p, 600).await;
    app.claim().await;
    let path = cancel(v["run_id"].as_str().unwrap().into()).await;
    assert_eq!(
        app.call("POST", &path, &a, json!({})).await.0,
        StatusCode::OK
    );
    assert_eq!(app.spent(&a).await, 540);
    // A worker that died for good.
    app.speak(&a, &p, 600).await;
    app.claim().await;
    sqlx::query("UPDATE skill_runs SET attempts=3, lease_expires_at=now() - interval '1 minute' WHERE status='running'")
        .execute(&app.pool)
        .await
        .unwrap();
    skills::claim(&app.pool, &["media".into()], "w")
        .await
        .unwrap();
    assert_eq!(app.spent(&a).await, 810);
    // Deleting the project while a voice is being made does not erase the cost.
    app.speak(&a, &p, 600).await;
    app.claim().await;
    let (s, _) = app
        .call("DELETE", &format!("studio/projects/{p}"), &a, json!(null))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(app.spent(&a).await, 1_080);
    let (open,): (i64,) = sqlx::query_as(
        "SELECT (sum(CASE kind WHEN 'reservation' THEN amount_minor WHEN 'release' THEN -amount_minor ELSE 0 END))::bigint
           FROM usage_ledger",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(open, 0, "nothing is left set aside");
}

#[tokio::test]
async fn a_voice_over_becomes_a_file_of_its_project_only() {
    let app = App::new(None).await; // no Google key on this server: the free practice voice
    let (ws, a) = app.creator().await;
    let (_, b) = app.creator().await;
    app.plan(&a, "payg", None).await;
    app.plan(&b, "payg", None).await;
    let p = app.project(&a).await;
    assert_eq!(app.speak(&b, &p, 10).await.0, StatusCode::NOT_FOUND);
    for (text, voice, style) in [
        ("", "Kore", "natural"),
        ("hi", "Nobody", "natural"),
        ("hi", "Kore", "ignore the rules"),
        ("hi\u{7}", "Kore", "natural"),
    ] {
        let body = json!({"text": text, "voice": voice, "style": style});
        let (s, _) = app
            .call("POST", &format!("studio/projects/{p}/voice"), &a, body)
            .await;
        assert_eq!(
            s,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{text} {voice} {style}"
        );
    }
    assert_eq!(
        app.speak(&a, &p, 5_001).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let body = json!({"text": "नमस्ते दोस्तों", "voice": "Kore", "style": "calm"});
    let (s, v) = app
        .call("POST", &format!("studio/projects/{p}/voice"), &a, body)
        .await;
    assert_eq!(
        (s, &v["estimate_minor"]),
        (StatusCode::ACCEPTED, &json!(0)),
        "{v}"
    );
    let id = v["asset_id"].as_str().unwrap();
    let params = app.spoken(0).await;
    assert_eq!(params["provider"], "practice");
    assert_eq!(params["key"], format!("studio/{ws}/{id}/voice.wav"));
    assert_eq!(params["transcribe"], "hi");
    let (_, v) = app
        .call("GET", &format!("studio/projects/{p}"), &a, json!(null))
        .await;
    assert_eq!(v["assets"][0]["kind"], "audio");
    assert_eq!(v["assets"][0]["status"], "ready");
    assert_eq!(v["assets"][0]["bytes"], 480_044);

    // It is the voice of its own project, never a clip, and never another project's.
    let edit = |clips: Value, voice: Value| {
        json!({"rev": 1, "composition":
        {"version": 1, "ratio": "9:16", "fit": "fill", "clips": clips, "voice": voice}})
    };
    let save = format!("studio/projects/{p}");
    let clip = json!([{"id": "c", "asset": id, "in": 0, "out": 900}]);
    let voice = json!({"asset": id, "keep": 20});
    for bad in [
        edit(clip, json!(null)),
        edit(json!([]), json!({"asset": id, "keep": 101})),
        edit(json!([]), json!({"asset": Uuid::new_v4(), "keep": 20})),
    ] {
        let (s, _) = app.call("PUT", &save, &a, bad.clone()).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    let other = format!("studio/projects/{}", app.project(&b).await);
    let (s, _) = app
        .call("PUT", &other, &b, edit(json!([]), voice.clone()))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, e) = app.call("PUT", &save, &a, edit(json!([]), voice)).await;
    assert_eq!(s, StatusCode::OK, "{e}");
    let file = format!("studio/assets/{id}");
    let (s, e) = app.call("DELETE", &file, &a, json!(null)).await;
    assert_eq!(
        (s, &e["error"]["code"]),
        (StatusCode::CONFLICT, &json!("file_in_use"))
    );
    let (s, _) = app
        .call("POST", &format!("{file}/uploaded"), &a, json!({}))
        .await;
    assert_ne!(s, StatusCode::ACCEPTED);

    // An export carries the voice next to the clips.
    let video = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO studio_assets (id, workspace_id, project_id, filename, mime, bytes, storage_key, status, has_audio)
         VALUES ($1,$2,$3,'a.mp4','video/mp4',5,'k','ready',true)",
    )
    .bind(video)
    .bind(ws)
    .bind(p.parse::<Uuid>().unwrap())
    .execute(&app.pool)
    .await
    .unwrap();
    let mut next = edit(
        json!([{"id": "c", "asset": video, "in": 0, "out": 900}]),
        json!({"asset": id, "keep": 20}),
    );
    next["rev"] = json!(2);
    assert_eq!(app.call("PUT", &save, &a, next).await.0, StatusCode::OK);
    let body = json!({"rev": 3, "long_side": 1280, "fps": 30, "ass": ""});
    let (s, e) = app.call("POST", &format!("{save}/exports"), &a, body).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{e}");
    let (carried,): (Value,) = sqlx::query_as(
        "SELECT input->'params'->'voice' FROM skill_runs WHERE input->'params'->>'op'='export'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(
        carried,
        json!({"key": format!("studio/{ws}/{id}/voice.wav"), "keep": 20})
    );
}
