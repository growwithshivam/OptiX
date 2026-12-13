//! Creator Studios (ADR 0019): ownership, uploads, saving, runs and clean-up.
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

struct App {
    pool: PgPool,
    router: axum::Router,
}

impl App {
    async fn new() -> Self {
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
        let router = routes::router(AppState::new(
            pool.clone(),
            Arc::new(Config::for_tests(String::new())),
        ));
        Self { pool, router }
    }

    /// A workspace and the token of its owner.
    async fn workspace(&self) -> (Uuid, String) {
        let token = format!("tok-{}-{}", Uuid::new_v4(), Uuid::new_v4());
        let ids = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let w = seed::seed_workspace(&self.pool, ids, "W", "owner", &token)
            .await
            .unwrap();
        (w.workspace_id, token)
    }

    async fn call(&self, method: &str, path: &str, who: &str, body: Value) -> (StatusCode, Value) {
        let res = self
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {who}"))
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 22)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn project(&self, who: &str) -> String {
        let body =
            json!({"title": "My short", "kind": "viral", "composition": composition(json!([]))});
        let (s, p) = self
            .call("POST", "/api/v1/studio/projects", who, body)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{p}");
        p["id"].as_str().unwrap().into()
    }

    async fn asset(&self, who: &str, project: &str) -> (StatusCode, Value) {
        let body = json!({"filename": "talk.mov", "mime": "video/quicktime", "bytes": 1000});
        self.call(
            "POST",
            &format!("/api/v1/studio/projects/{project}/assets"),
            who,
            body,
        )
        .await
    }

    /// What the media worker does: take the next run.
    async fn claim(&self) -> Value {
        skills::claim(&self.pool, &["media".into()], "w")
            .await
            .unwrap()
            .expect("a run to claim")
    }

    async fn complete(&self, run: &Value, output: Value) -> StatusCode {
        let body = json!({"lease_token": run["lease_token"], "output": output});
        let path = format!(
            "/internal/skill-runs/{}/complete",
            run["run_id"].as_str().unwrap()
        );
        self.call("POST", &path, "test-internal-token-0123456789", body)
            .await
            .0
    }

    /// An uploaded and prepared file. Leaves the automatic caption run queued.
    async fn ready_asset(&self, ws: Uuid, who: &str, project: &str) -> String {
        let (s, a) = self.asset(who, project).await;
        assert_eq!(s, StatusCode::CREATED, "{a}");
        let id = a["id"].as_str().unwrap().to_string();
        let (s, e) = self
            .call(
                "POST",
                &format!("/api/v1/studio/assets/{id}/uploaded"),
                who,
                json!({}),
            )
            .await;
        assert_eq!(s, StatusCode::ACCEPTED, "{e}");
        let run = self.claim().await;
        assert_eq!(run["input"]["params"]["op"], "ingest");
        assert_eq!(run["input"]["params"]["key"], format!("incoming/{ws}/{id}"));
        let out = json!({"key": format!("studio/{ws}/{id}/original.mov"), "play_key": null,
            "thumb_key": format!("studio/{ws}/{id}/thumb.jpg"), "duration_ms": 20_000, "width": 1080,
            "height": 1920, "fps": 30.0, "has_audio": true, "peaks": [1, 2]});
        assert_eq!(self.complete(&run, out).await, StatusCode::OK);
        id
    }
}

fn composition(clips: Value) -> Value {
    json!({"version": 1, "ratio": "9:16", "fit": "fill", "clips": clips})
}

#[tokio::test]
async fn one_workspace_can_never_reach_another_ones_studio() {
    let app = App::new().await;
    let ((ws, a), (_, b)) = (app.workspace().await, app.workspace().await);
    let p = app.project(&a).await;
    let file = app.ready_asset(ws, &a, &p).await;
    let run = app.claim().await;
    let run = run["run_id"].as_str().unwrap();
    for (method, path, body) in [
        ("GET", format!("projects/{p}"), json!(null)),
        ("PUT", format!("projects/{p}"), json!({"title": "Taken"})),
        ("DELETE", format!("projects/{p}"), json!(null)),
        ("POST", format!("projects/{p}/duplicate"), json!({})),
        (
            "POST",
            format!("projects/{p}/assets"),
            json!({"filename": "x.mp4", "mime": "video/mp4", "bytes": 5}),
        ),
        (
            "POST",
            format!("projects/{p}/exports"),
            json!({"rev": 1, "long_side": 1280, "fps": 30, "ass": ""}),
        ),
        ("POST", format!("assets/{file}/uploaded"), json!({})),
        (
            "POST",
            format!("assets/{file}/transcript"),
            json!({"language": "en"}),
        ),
        ("GET", format!("assets/{file}/transcript"), json!(null)),
        ("DELETE", format!("assets/{file}"), json!(null)),
        ("POST", format!("runs/{run}/cancel"), json!({})),
        ("GET", format!("runs/{run}/download"), json!(null)),
    ] {
        let (status, body) = app
            .call(method, &format!("/api/v1/studio/{path}"), &b, body)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {body}");
    }
    let (_, list) = app
        .call("GET", "/api/v1/studio/projects", &b, json!(null))
        .await;
    assert_eq!(list["items"], json!([]));
    // Nor can a clip point at someone else's file.
    let mine = app.project(&b).await;
    let stolen = composition(json!([{"id": "c1", "asset": file, "in": 0, "out": 500}]));
    let (status, _) = app
        .call(
            "PUT",
            &format!("/api/v1/studio/projects/{mine}"),
            &b,
            json!({"composition": stolen, "rev": 1}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn an_upload_is_prepared_then_captioned_without_the_browser() {
    let app = App::new().await;
    let (ws, a) = app.workspace().await;
    let p = app.project(&a).await;
    let file = app.ready_asset(ws, &a, &p).await;
    let path = format!("/api/v1/studio/projects/{p}");
    let (_, v) = app.call("GET", &path, &a, json!(null)).await;
    assert_eq!(v["assets"][0]["status"], "ready");
    assert!(v["assets"][0]["url"]
        .as_str()
        .unwrap()
        .contains(&format!("/uploads/studio/{ws}/{file}/original.mov?")));
    assert_eq!(v["runs"][0]["op"], "transcribe");

    let run = app.claim().await;
    assert_eq!(run["input"]["params"]["language"], "auto");
    let words = json!({"language": "en", "segments": [{"start": 0, "end": 500, "words": [[0, 500, "Hi"]]}]});
    assert_eq!(
        app.complete(&run, json!({"transcript": words})).await,
        StatusCode::OK
    );
    let (s, t) = app
        .call(
            "GET",
            &format!("/api/v1/studio/assets/{file}/transcript"),
            &a,
            json!(null),
        )
        .await;
    assert_eq!((s, &t), (StatusCode::OK, &words));

    // Wrong type, too big, and a full workspace are refused before anything is stored.
    for (mime, bytes) in [("text/html", 5_i64), ("video/mp4", 600 * 1024 * 1024)] {
        let body = json!({"filename": "x", "mime": mime, "bytes": bytes});
        let (s, _) = app.call("POST", &format!("{path}/assets"), &a, body).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    }
    sqlx::query("UPDATE studio_assets SET bytes = 2147483648")
        .execute(&app.pool)
        .await
        .unwrap();
    let (s, e) = app.asset(&a, &p).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(e["error"]["code"], "storage_full");
}

#[tokio::test]
async fn a_save_from_an_old_copy_is_refused_and_an_export_needs_the_saved_one() {
    let app = App::new().await;
    let (ws, a) = app.workspace().await;
    let p = app.project(&a).await;
    let file = app.ready_asset(ws, &a, &p).await;
    let path = format!("/api/v1/studio/projects/{p}");
    let edit = composition(json!([{"id": "c1", "asset": file, "in": 0, "out": 5000}]));
    let save = |rev: i32| json!({"composition": edit, "rev": rev});
    let (s, v) = app.call("PUT", &path, &a, save(1)).await;
    assert_eq!((s, &v["rev"]), (StatusCode::OK, &json!(2)));
    let (s, v) = app.call("PUT", &path, &a, save(1)).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(v["error"]["code"], "project_changed");
    // A rename alone never clashes with an edit in progress.
    let (s, v) = app
        .call("PUT", &path, &a, json!({"title": "New name"}))
        .await;
    assert_eq!((s, &v["rev"]), (StatusCode::OK, &json!(2)));

    let export = |rev: i32| json!({"rev": rev, "long_side": 1280, "fps": 30, "ass": "[Events]"});
    let exports = format!("{path}/exports");
    let (s, _) = app.call("POST", &exports, &a, export(1)).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (s, r) = app.call("POST", &exports, &a, export(2)).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let (s, e) = app.call("POST", &exports, &a, export(2)).await;
    assert_eq!(s, StatusCode::CONFLICT, "a double click exports once");
    assert_eq!(e["error"]["code"], "already_running");

    // Captions first, then the export, whose run carries everything the render needs.
    app.claim().await;
    let run = app.claim().await;
    assert_eq!(run["run_id"], r["run_id"]);
    let params = &run["input"]["params"];
    assert_eq!(
        (&params["width"], &params["height"]),
        (&json!(720), &json!(1280))
    );
    assert_eq!(params["clips"][0]["out"], 5000);
    let key = format!("studio/{ws}/exports/{}.mp4", r["run_id"].as_str().unwrap());
    app.complete(&run, json!({"key": key, "bytes": 77})).await;
    let link = format!(
        "/api/v1/studio/runs/{}/download",
        r["run_id"].as_str().unwrap()
    );
    let (s, d) = app.call("GET", &link, &a, json!(null)).await;
    assert_eq!(s, StatusCode::OK);
    assert!(d["url"].as_str().unwrap().contains("New%20name.mp4"));
}

#[tokio::test]
async fn cancelling_takes_the_run_away_from_the_worker() {
    let app = App::new().await;
    let (ws, a) = app.workspace().await;
    let p = app.project(&a).await;
    app.ready_asset(ws, &a, &p).await;
    let run = app.claim().await;
    let id = run["run_id"].as_str().unwrap();
    let report = |pct: i32| {
        let body = json!({"lease_token": run["lease_token"], "percent": pct});
        let path = format!("/internal/skill-runs/{id}/progress");
        let app = &app;
        async move {
            app.call("POST", &path, "test-internal-token-0123456789", body)
                .await
                .0
        }
    };
    assert_eq!(report(40).await, StatusCode::OK);
    let path = format!("/api/v1/studio/projects/{p}");
    let (_, v) = app.call("GET", &path, &a, json!(null)).await;
    assert_eq!(v["runs"][0]["progress"], 40);
    let cancel = format!("/api/v1/studio/runs/{id}/cancel");
    assert_eq!(
        app.call("POST", &cancel, &a, json!({})).await.0,
        StatusCode::OK
    );
    assert_eq!(report(50).await, StatusCode::CONFLICT);
    assert_eq!(
        app.complete(&run, json!({"transcript": {}})).await,
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn a_copy_shares_files_and_they_are_removed_with_the_last_project() {
    let app = App::new().await;
    let (ws, a) = app.workspace().await;
    let p = app.project(&a).await;
    let file = app.ready_asset(ws, &a, &p).await;
    app.claim().await; // the caption run
    let path = format!("/api/v1/studio/projects/{p}");
    let edit = composition(json!([{"id": "c1", "asset": file, "in": 0, "out": 5000}]));
    app.call("PUT", &path, &a, json!({"composition": edit, "rev": 1}))
        .await;
    // A file on the timeline cannot be removed.
    let one = format!("/api/v1/studio/assets/{file}");
    let (s, _) = app.call("DELETE", &one, &a, json!(null)).await;
    assert_eq!(s, StatusCode::CONFLICT);

    let (s, c) = app
        .call("POST", &format!("{path}/duplicate"), &a, json!({}))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{c}");
    let copy = format!("/api/v1/studio/projects/{}", c["id"].as_str().unwrap());
    let (_, v) = app.call("GET", &copy, &a, json!(null)).await;
    assert_eq!(v["composition"]["clips"][0]["asset"], v["assets"][0]["id"]);
    assert_ne!(v["assets"][0]["id"], json!(file));
    let (_, o) = app
        .call("GET", "/api/v1/studio/overview", &a, json!(null))
        .await;
    assert_eq!(o["usage"]["storage_bytes"], 1000, "shared files count once");

    let queued = || async {
        sqlx::query_as::<_, (Value,)>(
            "SELECT input->'params'->'keys' FROM skill_runs WHERE input->'params'->>'op'='cleanup'",
        )
        .fetch_all(&app.pool)
        .await
        .unwrap()
    };
    let (s, _) = app.call("DELETE", &path, &a, json!(null)).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(queued().await.is_empty(), "the copy still uses the file");
    app.call("DELETE", &copy, &a, json!(null)).await;
    assert_eq!(queued().await[0].0, json!([format!("studio/{ws}/{file}/")]));
}

#[tokio::test]
async fn settings_are_saved_per_person_and_checked() {
    let app = App::new().await;
    let (_, a) = app.workspace().await;
    let put = |v: Value| app.call("PUT", "/api/v1/studio/settings", &a, v);
    let good = json!({"target_ms": 30000, "cut_silence": false, "remove_fillers": true,
                      "auto_captions": false, "language": "hinglish"});
    assert_eq!(put(good.clone()).await.0, StatusCode::OK);
    let mut bad = good.clone();
    bad["language"] = json!("klingon");
    assert_eq!(put(bad).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, o) = app
        .call("GET", "/api/v1/studio/overview", &a, json!(null))
        .await;
    assert_eq!(o["settings"], good);
    // The studio agent only runs from a project, never through the general run endpoint.
    let body =
        json!({"skill": "studio", "request": "x", "params": {"op": "cleanup", "keys": ["a"]}});
    let (s, _) = app.call("POST", "/api/v1/skill-runs", &a, body).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn an_export_stays_inside_its_files_the_hour_and_the_allowance() {
    let app = App::new().await;
    let (ws, a) = app.workspace().await;
    let (p, other) = (app.project(&a).await, app.project(&a).await);
    let file = app.ready_asset(ws, &a, &p).await;
    let path = format!("/api/v1/studio/projects/{p}");
    // The file is 20 seconds long.
    for (rev, clips, want) in [
        (
            1,
            json!([{"id": "c", "asset": file, "in": 0, "out": 30_000}]),
            "after its video",
        ),
        (
            2,
            json!(vec![
                json!({"id": "c", "asset": file, "in": 0, "out": 20_000});
                181
            ]),
            "60 minutes",
        ),
    ] {
        let save = json!({"composition": composition(clips), "rev": rev});
        assert_eq!(app.call("PUT", &path, &a, save).await.0, StatusCode::OK);
        let body = json!({"rev": rev + 1, "long_side": 1280, "fps": 30, "ass": ""});
        let (s, e) = app.call("POST", &format!("{path}/exports"), &a, body).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
        assert!(
            e["error"]["message"].as_str().unwrap().contains(want),
            "{e}"
        );
    }
    let clips = json!([{"id": "c", "asset": file, "in": 0, "out": 20_000}]);
    let save = json!({"composition": composition(clips), "rev": 3});
    assert_eq!(app.call("PUT", &path, &a, save).await.0, StatusCode::OK);
    let body = json!({"rev": 4, "long_side": 1280, "fps": 30, "ass": ""});
    let exports = format!("{path}/exports");
    sqlx::query("UPDATE studio_assets SET bytes = 2147483648")
        .execute(&app.pool)
        .await
        .unwrap();
    let (s, e) = app.call("POST", &exports, &a, body.clone()).await;
    assert_eq!(
        (s, &e["error"]["code"]),
        (StatusCode::CONFLICT, &json!("storage_full"))
    );
    sqlx::query("UPDATE studio_assets SET bytes = 5")
        .execute(&app.pool)
        .await
        .unwrap();
    // Another project's export in the same workspace is still going.
    sqlx::query(
        "INSERT INTO skill_runs (id, workspace_id, skill, capability, agent_version_id, input, project_id)
         SELECT gen_random_uuid(), workspace_id, skill, capability, agent_version_id,
                '{\"params\": {\"op\": \"export\"}}', $1::uuid FROM skill_runs LIMIT 1",
    )
    .bind(other)
    .execute(&app.pool)
    .await
    .unwrap();
    let (s, e) = app.call("POST", &exports, &a, body.clone()).await;
    assert_eq!(
        (s, &e["error"]["code"]),
        (StatusCode::CONFLICT, &json!("already_running"))
    );
    sqlx::query("DELETE FROM skill_runs WHERE input->'params'->>'op'='export'")
        .execute(&app.pool)
        .await
        .unwrap();
    let (s, e) = app.call("POST", &exports, &a, body).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{e}");
    // A cancelled run does not keep the caption text.
    let run = e["run_id"].as_str().unwrap();
    let cancel = format!("/api/v1/studio/runs/{run}/cancel");
    assert_eq!(
        app.call("POST", &cancel, &a, json!({})).await.0,
        StatusCode::OK
    );
    let kept: bool =
        sqlx::query_scalar("SELECT input->'params' ? 'ass' FROM skill_runs WHERE id=$1::uuid")
            .bind(run)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(!kept);
}

#[tokio::test]
async fn a_long_queue_in_one_workspace_does_not_hold_up_the_next() {
    let app = App::new().await;
    let (ws_a, a) = app.workspace().await;
    let (ws_b, b) = app.workspace().await;
    let p = app.project(&a).await;
    let file = app.ready_asset(ws_a, &a, &p).await;
    sqlx::query(
        "INSERT INTO skill_runs (id, workspace_id, skill, capability, agent_version_id, input, project_id)
         SELECT gen_random_uuid(), r.workspace_id, r.skill, r.capability, r.agent_version_id, r.input, r.project_id
           FROM skill_runs r, generate_series(1, 30) WHERE r.status='queued'",
    )
    .execute(&app.pool)
    .await
    .unwrap();
    let body = json!({"language": "en"});
    let path = format!("/api/v1/studio/assets/{file}/transcript");
    let (s, e) = app.call("POST", &path, &a, body).await;
    assert_eq!(
        (s, &e["error"]["code"]),
        (StatusCode::TOO_MANY_REQUESTS, &json!("too_many_runs"))
    );

    let first = app.claim().await;
    assert_eq!(first["workspace_id"], json!(ws_a));
    let q = app.project(&b).await;
    let (_, f) = app.asset(&b, &q).await;
    let path = format!(
        "/api/v1/studio/assets/{}/uploaded",
        f["id"].as_str().unwrap()
    );
    assert_eq!(
        app.call("POST", &path, &b, json!({})).await.0,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        app.claim().await["workspace_id"],
        json!(ws_b),
        "B waits behind one run, not thirty"
    );
}

#[tokio::test]
async fn a_workspace_has_a_limited_number_of_projects() {
    let app = App::new().await;
    let (_, a) = app.workspace().await;
    let p = app.project(&a).await;
    sqlx::query(
        "INSERT INTO studio_projects (id, workspace_id, title, kind, composition)
         SELECT gen_random_uuid(), workspace_id, title, kind, composition FROM studio_projects, generate_series(1, 199)",
    )
    .execute(&app.pool)
    .await
    .unwrap();
    let new = json!({"title": "One more", "kind": "reels", "composition": composition(json!([]))});
    let copy = format!("/api/v1/studio/projects/{p}/duplicate");
    for (path, body) in [("/api/v1/studio/projects", new), (copy.as_str(), json!({}))] {
        let (s, e) = app.call("POST", path, &a, body).await;
        assert_eq!(
            (s, &e["error"]["code"]),
            (StatusCode::CONFLICT, &json!("too_many_projects"))
        );
    }
}
