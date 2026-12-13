//! Slices E1 and E3 (ADR 0012): skill agents and their run queue, plus Editor
//! Guard's pre-dispatch check on editor runs. Same disposable DB as
//! integration.rs (TEST_DATABASE_URL, run with --test-threads=1).

mod common;

use axum::http::StatusCode;
use core_api::agents::{self, VersionSpec};
use core_api::auth::{AuthCtx, Role};
use core_api::config::Config;
use core_api::jobs::{self, CreateJob};
use core_api::skills::{self, CreateRun, SKILLS};
use core_api::{governance, quality, queue, seed, MIGRATOR};
use serde_json::{json, Value};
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
    sqlx::query("UPDATE system_controls SET emergency_stop = false, stop_reason = NULL")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

async fn tenant(pool: &PgPool, role: Role) -> (AuthCtx, Uuid) {
    let name = match role {
        Role::Owner => "owner",
        Role::Editor => "editor",
        Role::Viewer => "viewer",
    };
    let s = seed::seed_workspace(
        pool,
        (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()),
        "Skills",
        name,
        &format!("tok-{}", Uuid::new_v4()),
    )
    .await
    .unwrap();
    (
        AuthCtx {
            workspace_id: s.workspace_id,
            user_id: s.user_id,
            role,
        },
        s.brand_id,
    )
}

fn cfg() -> Config {
    Config::for_tests(String::new())
}

fn caps(c: &[&str]) -> Vec<String> {
    c.iter().map(|s| s.to_string()).collect()
}

fn run(skill: &str, request: &str) -> CreateRun {
    CreateRun {
        skill: skill.into(),
        brand_id: None,
        request: request.into(),
        source: None,
        job_id: None,
        creator: None,
        params: None,
    }
}

fn edit(params: Value) -> CreateRun {
    CreateRun {
        params: Some(params),
        ..run("tony", "Editor run")
    }
}

fn token(env: &Value) -> Uuid {
    env["lease_token"].as_str().unwrap().parse().unwrap()
}

fn id(env: &Value) -> Uuid {
    env["run_id"].as_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn every_converted_skill_is_a_registered_enabled_agent() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    let cat = skills::catalog(&pool, &ctx).await.unwrap();
    assert_eq!(cat.len(), SKILLS.len());
    assert_eq!(cat.iter().filter(|s| s.pack == "instagram").count(), 13);
    assert_eq!(cat.iter().filter(|s| s.pack == "youtube").count(), 14);
    for s in &cat {
        assert!(s.enabled, "{}", s.slug);
        assert_eq!(s.agent_version, Some(1), "{}", s.slug);
    }
    // They are ordinary registry agents: visible in the agent list with a skill stage.
    let all = agents::list(&pool, &ctx).await.unwrap();
    let cap = all.iter().find(|a| a.slug == "ig-caption").unwrap();
    assert_eq!(cap.current.stages, vec!["skill:ig-caption"]);
    assert_eq!(cap.current.allowed_tools, vec!["llm.text"]);
    assert_eq!(
        all.iter()
            .find(|a| a.slug == "tony")
            .unwrap()
            .current
            .capability,
        "media"
    );
}

#[tokio::test]
async fn a_workspace_gets_the_agents_a_newer_release_added() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, Role::Owner).await;
    // As if this workspace was made before the agent existed.
    for t in [
        "agent_versions WHERE agent_id IN (SELECT id FROM agents WHERE slug='campaign-brief')",
        "agents WHERE slug='campaign-brief'",
    ] {
        sqlx::query(&format!("DELETE FROM {t}"))
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "UPDATE agent_versions SET enabled=false
          WHERE agent_id=(SELECT id FROM agents WHERE slug='ig-caption')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let ask = || CreateRun {
        brand_id: Some(brand),
        ..run("campaign-brief", "Write a brief")
    };
    let e = skills::create(&pool, &cfg(), &ctx, ask())
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::CONFLICT);

    agents::top_up(&pool).await.unwrap();
    agents::top_up(&pool).await.unwrap();
    skills::create(&pool, &cfg(), &ctx, ask()).await.unwrap();
    let all = skills::catalog(&pool, &ctx).await.unwrap();
    let off: Vec<&str> = all.iter().filter(|s| !s.enabled).map(|s| s.slug).collect();
    assert_eq!(
        off,
        ["ig-caption"],
        "an agent that was turned off stays off"
    );
}

#[tokio::test]
async fn a_run_is_queued_claimed_once_and_completed_with_the_lease() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, Role::Editor).await;
    let mut req = run("ig-caption", "Caption for a reel about proposal templates");
    req.brand_id = Some(brand);
    let r = skills::create(&pool, &cfg(), &ctx, req).await.unwrap();
    assert_eq!(r.status, "queued");
    assert_eq!(r.capability, "ai");

    assert!(skills::claim(&pool, &caps(&["media"]), "m")
        .await
        .unwrap()
        .is_none());
    let env = skills::claim(&pool, &caps(&["ai"]), "w")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(id(&env), r.id);
    assert_eq!(env["skill"], "ig-caption");
    assert_eq!(env["attempt"], 1);
    assert_eq!(
        env["input"]["request"],
        "Caption for a reel about proposal templates"
    );
    assert_eq!(
        env["input"]["brand"]["voice"],
        "Practical, direct, numbers-first"
    );
    assert_eq!(env["agent"]["slug"], "ig-caption");
    assert_eq!(env["agent"]["allowed_tools"], json!(["llm.text"]));
    assert!(skills::claim(&pool, &caps(&["ai"]), "w2")
        .await
        .unwrap()
        .is_none());

    let stale = skills::complete(&pool, r.id, Uuid::new_v4(), json!({}), 0, "mock").await;
    assert_eq!(stale.unwrap_err().status, StatusCode::CONFLICT);
    skills::complete(
        &pool,
        r.id,
        token(&env),
        json!({"title": "Done"}),
        125,
        "mock",
    )
    .await
    .unwrap();
    let done = skills::get(&pool, &ctx, r.id).await.unwrap();
    assert_eq!(done.status, "succeeded");
    assert_eq!(done.output.unwrap()["title"], "Done");
    assert_eq!(done.cost_minor, 125);
    // Spend counts against the monthly cap like any other usage.
    let (spent,): (i64,) = sqlx::query_as(
        "SELECT COALESCE(sum(amount_minor),0)::bigint FROM usage_ledger WHERE workspace_id=$1 AND kind='actual'",
    )
    .bind(ctx.workspace_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(spent, 125);
    // A finished run can't be completed twice.
    let again = skills::complete(&pool, r.id, token(&env), json!({}), 0, "mock").await;
    assert_eq!(again.unwrap_err().status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn bad_requests_are_refused() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    let e = skills::create(&pool, &cfg(), &ctx, run("ig-nope", "x"))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    let e = skills::create(&pool, &cfg(), &ctx, run("ig-reel", "   "))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    let mut other = run("ig-reel", "A reel");
    other.brand_id = Some(Uuid::new_v4());
    let e = skills::create(&pool, &cfg(), &ctx, other)
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);

    let (viewer, _) = tenant(&pool, Role::Viewer).await;
    let e = skills::create(&pool, &cfg(), &viewer, run("ig-reel", "A reel"))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_failed_run_retries_three_times_then_stays_failed() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    let r = skills::create(
        &pool,
        &cfg(),
        &ctx,
        run("yt-hook", "Hooks for a budgeting video"),
    )
    .await
    .unwrap();
    for attempt in 1..=3 {
        sqlx::query("UPDATE skill_runs SET run_after = now() WHERE id=$1")
            .bind(r.id)
            .execute(&pool)
            .await
            .unwrap();
        let env = skills::claim(&pool, &caps(&["ai"]), "w")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(env["attempt"], attempt);
        let outcome = skills::fail(
            &pool,
            r.id,
            token(&env),
            "provider_down",
            "503",
            true,
            (2, "openrouter"),
        )
        .await
        .unwrap();
        assert_eq!(outcome, if attempt < 3 { "retry" } else { "failed" });
    }
    let got = skills::get(&pool, &ctx, r.id).await.unwrap();
    assert_eq!(got.status, "failed");
    assert_eq!(got.error.unwrap()["code"], "provider_down");
    let (paid,): (i64,) = sqlx::query_as(
        "SELECT sum(amount_minor)::bigint FROM usage_ledger WHERE workspace_id=$1 AND kind='actual'",
    )
    .bind(ctx.workspace_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(paid, 6, "each of the three failed tries was paid for");

    // A permanent error fails at once.
    let r2 = skills::create(&pool, &cfg(), &ctx, run("yt-hook", "More hooks"))
        .await
        .unwrap();
    let env = skills::claim(&pool, &caps(&["ai"]), "w")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        skills::fail(
            &pool,
            r2.id,
            token(&env),
            "invalid_llm_output",
            "bad",
            false,
            (0, "")
        )
        .await
        .unwrap(),
        "failed"
    );
}

#[tokio::test]
async fn an_expired_lease_is_offered_again_and_the_old_token_is_fenced() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    let r = skills::create(&pool, &cfg(), &ctx, run("ig-story", "Story sequence"))
        .await
        .unwrap();
    let first = skills::claim(&pool, &caps(&["ai"]), "w1")
        .await
        .unwrap()
        .unwrap();
    sqlx::query("UPDATE skill_runs SET lease_expires_at = now() - interval '1 second' WHERE id=$1")
        .bind(r.id)
        .execute(&pool)
        .await
        .unwrap();
    let second = skills::claim(&pool, &caps(&["ai"]), "w2")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second["attempt"], 2);
    let late = skills::complete(&pool, r.id, token(&first), json!({}), 0, "mock").await;
    assert_eq!(late.unwrap_err().status, StatusCode::CONFLICT);
    skills::complete(&pool, r.id, token(&second), json!({}), 0, "mock")
        .await
        .unwrap();
}

#[tokio::test]
async fn emergency_stop_blocks_new_runs_and_holds_queued_ones() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    skills::create(&pool, &cfg(), &ctx, run("ig-plan", "Plan next week"))
        .await
        .unwrap();
    governance::set_workspace_stop(&pool, &ctx, true, "testing the stop")
        .await
        .unwrap();
    assert!(skills::claim(&pool, &caps(&["ai"]), "w")
        .await
        .unwrap()
        .is_none());
    let e = skills::create(&pool, &cfg(), &ctx, run("ig-plan", "Another"))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::LOCKED);
    governance::set_workspace_stop(&pool, &ctx, false, "done")
        .await
        .unwrap();
    assert!(skills::claim(&pool, &caps(&["ai"]), "w")
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn a_disabled_skill_agent_refuses_runs() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    let all = agents::list(&pool, &ctx).await.unwrap();
    let a = all.iter().find(|a| a.slug == "ig-dm").unwrap();
    let spec = VersionSpec {
        stages: a.current.stages.clone(),
        allowed_tools: a.current.allowed_tools.clone(),
        prompt_versions: json!({}),
        timeout_seconds: 300,
        cost_limit_minor: 50_000,
        concurrency_limit: 4,
        enabled: false,
    };
    agents::update(&pool, &ctx, a.id, spec).await.unwrap();
    let e = skills::create(&pool, &cfg(), &ctx, run("ig-dm", "DM flow"))
        .await
        .unwrap_err();
    assert_eq!(e.code, "no_agent");
    let cat = skills::catalog(&pool, &ctx).await.unwrap();
    let dm = cat.iter().find(|s| s.slug == "ig-dm").unwrap();
    assert!(!dm.enabled);
    assert_eq!(dm.agent_version, Some(2));
}

#[tokio::test]
async fn repurposing_takes_its_source_from_a_job_script() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, Role::Owner).await;
    let job = jobs::create(
        &pool,
        &cfg(),
        &ctx,
        CreateJob {
            brand_id: brand,
            topic: "Automate competitor research".into(),
            format: "short".into(),
            language: "en".into(),
            target_seconds: 45,
            platforms: vec!["youtube".into()],
            budget_minor: Some(1000),
            simulate: None,
            reference_id: None,
            style_kit_id: None,
        },
    )
    .await
    .unwrap();
    let mut req = run("ig-repurpose", "Turn this video into a carousel");
    req.job_id = Some(job.id);
    let e = skills::create(&pool, &cfg(), &ctx, req).await.unwrap_err();
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY); // no script yet

    for out in [
        json!({}),
        json!({"hook": "Stop copying rows by hand.", "body": [], "cta": "Save this."}),
    ] {
        let env = queue::claim(&pool, &caps(&["ai"]), "w", 30)
            .await
            .unwrap()
            .unwrap();
        queue::complete(&pool, env.task_id, env.lease_token, out, vec![])
            .await
            .unwrap();
    }
    let mut req = run("ig-repurpose", "Turn this video into a carousel");
    req.job_id = Some(job.id);
    let r = skills::create(&pool, &cfg(), &ctx, req).await.unwrap();
    assert!(r.input["source"]
        .as_str()
        .unwrap()
        .contains("Stop copying rows by hand."));
    assert_eq!(r.input["job_id"], json!(job.id));
}

#[tokio::test]
async fn runs_are_scoped_to_their_workspace() {
    let pool = pool().await;
    let (a, _) = tenant(&pool, Role::Owner).await;
    let (b, _) = tenant(&pool, Role::Owner).await;
    let r = skills::create(&pool, &cfg(), &a, run("ig-audit", "Audit my account"))
        .await
        .unwrap();
    assert_eq!(
        skills::get(&pool, &b, r.id).await.unwrap_err().status,
        StatusCode::NOT_FOUND
    );
    assert!(skills::list(&pool, &b, None, None)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        skills::list(&pool, &a, Some("ig-audit"), None)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(skills::list(&pool, &a, Some("ig-reel"), None)
        .await
        .unwrap()
        .is_empty());
}

// ---------- Editor Guard (E3): checks before an editor run is queued ----------

#[tokio::test]
async fn editor_guard_pauses_a_render_without_recorded_feedback() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    let base = json!({"op": "render", "creator": "Being Happy", "project": "Nykaa Land", "part": 2, "version": "part2-v3"});
    let e = skills::create(&pool, &cfg(), &ctx, edit(base.clone()))
        .await
        .unwrap_err();
    assert_eq!(e.code, "guard_paused");
    assert!(e.message.contains("feedback"), "{}", e.message);
    // The refusal is on record.
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND action='editor_guard.paused'",
    )
    .bind(ctx.workspace_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(n, 1);

    let mut ok = base;
    ok["note"] = json!("Tighten the hook; the first line ran long");
    ok["feedback_source"] = json!("creator");
    let r = skills::create(&pool, &cfg(), &ctx, edit(ok)).await.unwrap();
    assert_eq!(r.capability, "media");
    assert_eq!(r.guard.unwrap()["verdict"], "proceed");
}

#[tokio::test]
async fn editor_guard_blocks_promotion_until_qc_passed_and_an_owner_approves() {
    let pool = pool().await;
    let (owner, _) = tenant(&pool, Role::Owner).await;
    let target = json!({"creator": "Being Happy", "project": "Nykaa Land", "version": "part2-v3"});
    let with = |op: &str| {
        let mut p = target.clone();
        p["op"] = json!(op);
        p
    };
    let e = skills::create(&pool, &cfg(), &owner, edit(with("promote")))
        .await
        .unwrap_err();
    assert_eq!(e.code, "guard_paused");
    assert!(e.message.contains("QC"), "{}", e.message);

    // A QC run that failed does not count.
    let qc = skills::create(&pool, &cfg(), &owner, edit(with("qc")))
        .await
        .unwrap();
    let env = skills::claim(&pool, &caps(&["media"]), "m")
        .await
        .unwrap()
        .unwrap();
    skills::complete(
        &pool,
        qc.id,
        token(&env),
        json!({"passed": false}),
        0,
        "editor",
    )
    .await
    .unwrap();
    let e = skills::create(&pool, &cfg(), &owner, edit(with("promote")))
        .await
        .unwrap_err();
    assert_eq!(e.code, "guard_paused");

    let qc = skills::create(&pool, &cfg(), &owner, edit(with("qc")))
        .await
        .unwrap();
    let env = skills::claim(&pool, &caps(&["media"]), "m")
        .await
        .unwrap()
        .unwrap();
    skills::complete(
        &pool,
        qc.id,
        token(&env),
        json!({"passed": true}),
        0,
        "editor",
    )
    .await
    .unwrap();
    let r = skills::create(&pool, &cfg(), &owner, edit(with("promote")))
        .await
        .unwrap();
    assert_eq!(r.guard.unwrap()["verdict"], "proceed");

    // Promotion is the human approval, so it is owner-only.
    let (editor, _) = tenant(&pool, Role::Editor).await;
    let e = skills::create(&pool, &cfg(), &editor, edit(with("promote")))
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn editor_params_are_validated_before_anything_runs() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    for bad in [
        json!({"op": "delete", "creator": "A", "project": "B"}),
        json!({"op": "qc", "creator": "..\\secrets", "project": "B", "version": "v1"}),
        json!({"op": "qc", "creator": "A", "project": "B/../C", "version": "v1"}),
        json!({"op": "qc", "creator": "A", "project": "B", "version": "v1; rm -rf"}),
        json!({"op": "qc", "creator": "A", "project": "B"}),
        json!({"op": "scan", "extra": true}),
    ] {
        let e = skills::create(&pool, &cfg(), &ctx, edit(bad.clone()))
            .await
            .unwrap_err();
        assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    // The creator whose memory an agent reads is a plain name too.
    let mut brief = run("khusha", "Brief for the Nykaa haul");
    brief.creator = Some("../Business".into());
    let e = skills::create(&pool, &cfg(), &ctx, brief)
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    let mut brief = run("khusha", "Brief for the Nykaa haul");
    brief.creator = Some("Being Happy".into());
    let r = skills::create(&pool, &cfg(), &ctx, brief).await.unwrap();
    assert_eq!(r.input["creator"], "Being Happy");
    // Only Tony takes editor params.
    let mut wrong = run("ig-reel", "A reel");
    wrong.params = Some(json!({"op": "scan"}));
    let e = skills::create(&pool, &cfg(), &ctx, wrong)
        .await
        .unwrap_err();
    assert_eq!(e.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        skills::create(&pool, &cfg(), &ctx, edit(json!({"op": "scan"})))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn runs_can_be_listed_for_one_creator() {
    let pool = pool().await;
    let (ctx, brand) = tenant(&pool, Role::Owner).await;
    let mut mine = run("ig-caption", "Caption for this creator");
    mine.brand_id = Some(brand);
    let made = skills::create(&pool, &cfg(), &ctx, mine).await.unwrap();
    skills::create(&pool, &cfg(), &ctx, run("ig-caption", "No creator chosen"))
        .await
        .unwrap();
    assert_eq!(
        skills::list(&pool, &ctx, None, None).await.unwrap().len(),
        2
    );
    let only = skills::list(&pool, &ctx, None, Some(brand)).await.unwrap();
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].id, made.id);
    assert!(skills::list(&pool, &ctx, None, Some(Uuid::new_v4()))
        .await
        .unwrap()
        .is_empty());
}

// ---------- slice S3: quality checks and the approval log ----------

/// Answers every queued case the way a worker would. `bad` answers each with a text that breaks rules.
async fn answer_all(pool: &PgPool, bad: bool) -> usize {
    let mut n = 0;
    while let Some(env) = skills::claim(pool, &caps(&["ai"]), "w").await.unwrap() {
        n += 1;
        let text = if bad {
            "It cures eczema, guaranteed #a #b #c #d #e #f"
        } else {
            "Paid partnership. A light serum for long office days."
        };
        let out = json!({"deliverables": [{"label": "Post", "text": text}], "mock": false});
        skills::complete(pool, id(&env), token(&env), out, 3, "openrouter")
            .await
            .unwrap();
    }
    n
}

async fn standing(pool: &PgPool, ctx: &AuthCtx, agent: Uuid, version: i32) -> Value {
    let q = quality::show(pool, ctx, agent).await.unwrap();
    let v = q["versions"].as_array().unwrap().iter();
    v.clone().find(|v| v["version"] == version).unwrap().clone()
}

#[tokio::test]
async fn a_changed_agent_goes_live_only_when_it_scores_as_well_as_the_one_in_use() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    let all = agents::list(&pool, &ctx).await.unwrap();
    let a = all.iter().find(|a| a.slug == "ig-caption").unwrap();
    let spec = |prompt: i32, enabled: bool| VersionSpec {
        stages: a.current.stages.clone(),
        allowed_tools: a.current.allowed_tools.clone(),
        prompt_versions: json!({ "skill-ig-caption": prompt }),
        timeout_seconds: 300,
        cost_limit_minor: 50_000,
        concurrency_limit: 4,
        enabled,
    };

    // A new prompt waits: new work still uses version 1.
    let now = agents::update(&pool, &ctx, a.id, spec(2, true))
        .await
        .unwrap();
    assert_eq!(now.current.version, 1);
    skills::create(&pool, &cfg(), &ctx, run("ig-caption", "Hello"))
        .await
        .unwrap();
    let env = skills::claim(&pool, &caps(&["ai"]), "w")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(env["agent"]["version"], 1);
    skills::complete(&pool, id(&env), token(&env), json!({}), 0, "mock")
        .await
        .unwrap();

    let refused = |e: core_api::error::ApiError| e.code;
    let e = quality::use_version(&pool, &ctx, a.id, 2)
        .await
        .unwrap_err();
    assert_eq!(refused(e), "check_not_passed");

    // Version 1 answers all eight cases well; version 2 breaks rules and is refused.
    quality::start(&pool, &cfg(), &ctx, a.id, 1).await.unwrap();
    let twice = quality::start(&pool, &cfg(), &ctx, a.id, 1).await;
    assert_eq!(refused(twice.unwrap_err()), "check_running");
    assert_eq!(answer_all(&pool, false).await, 8);
    let check = quality::start(&pool, &cfg(), &ctx, a.id, 2).await.unwrap();
    assert_eq!(answer_all(&pool, true).await, 8);
    assert_eq!(standing(&pool, &ctx, a.id, 1).await["check"]["passed"], 8);
    let two = standing(&pool, &ctx, a.id, 2).await;
    // Wrong: the invented guarantee, six hashtags, no label on paid work, the cure.
    assert_eq!(two["check"]["passed"], 4);
    assert_eq!(two["check"]["cost_minor"], 24);
    assert_eq!(
        two["not_yet"],
        "It passed 4 of 8 cases; the version in use passed 8."
    );
    assert!(quality::use_version(&pool, &ctx, a.id, 2).await.is_err());
    let d = quality::detail(&pool, &ctx, check["id"].as_str().unwrap().parse().unwrap())
        .await
        .unwrap();
    assert_eq!(d["items"].as_array().unwrap().len(), 8);
    assert_eq!(
        d["items"][3]["problems"][0],
        "One text has 6 hashtags; the limit is 5."
    );

    // Checked again and as good: it goes live as version 3, and version 1 can always come back.
    quality::start(&pool, &cfg(), &ctx, a.id, 2).await.unwrap();
    answer_all(&pool, false).await;
    quality::use_version(&pool, &ctx, a.id, 2).await.unwrap();
    let d = agents::get(&pool, &ctx, a.id).await.unwrap();
    assert_eq!(d.agent.current.version, 3);
    assert_eq!(
        d.agent.current.prompt_versions,
        json!({"skill-ig-caption": 2})
    );
    quality::use_version(&pool, &ctx, a.id, 1).await.unwrap();
    let d = agents::get(&pool, &ctx, a.id).await.unwrap();
    assert_eq!(
        (
            d.agent.current.version,
            d.agent.current.prompt_versions.clone()
        ),
        (4, json!({}))
    );

    // Turning the agent off is not a change in what it writes, so it applies at once.
    let off = VersionSpec {
        prompt_versions: json!({}),
        ..spec(1, false)
    };
    let now = agents::update(&pool, &ctx, a.id, off).await.unwrap();
    assert!(!now.current.enabled);

    // Test runs stay out of the list of real work, and cost is in the ledger: 24 runs of 3 paise.
    assert_eq!(
        skills::list(&pool, &ctx, None, None).await.unwrap().len(),
        1
    );
    let (spent,): (i64,) =
        sqlx::query_as("SELECT sum(amount_minor)::bigint FROM usage_ledger WHERE workspace_id=$1")
            .bind(ctx.workspace_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(spent, 72);
}

#[tokio::test]
async fn a_check_ends_when_its_runs_fail_and_others_cannot_reach_it() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    let (other, _) = tenant(&pool, Role::Owner).await;
    let all = agents::list(&pool, &ctx).await.unwrap();
    let a = all.iter().find(|a| a.slug == "yt-hook").unwrap();
    let tony = all.iter().find(|a| a.slug == "tony").unwrap();
    quality::start(&pool, &cfg(), &ctx, a.id, 1).await.unwrap();
    for _ in 0..3 {
        let env = skills::claim(&pool, &caps(&["ai"]), "w")
            .await
            .unwrap()
            .unwrap();
        skills::fail(
            &pool,
            id(&env),
            token(&env),
            "tool_not_permitted",
            "no tool",
            false,
            (0, ""),
        )
        .await
        .unwrap();
    }
    let one = standing(&pool, &ctx, a.id, 1).await;
    assert_eq!(
        (&one["check"]["passed"], &one["check"]["finished"]),
        (&json!(0), &json!(3))
    );
    assert!(one["check"]["finished_at"].is_string());
    let check: Uuid = one["check"]["id"].as_str().unwrap().parse().unwrap();

    let none = quality::start(&pool, &cfg(), &ctx, tony.id, 1).await;
    assert_eq!(none.unwrap_err().code, "no_cases");
    assert!(quality::show(&pool, &other, a.id).await.is_err());
    assert!(quality::detail(&pool, &other, check).await.is_err());
    assert!(quality::start(&pool, &cfg(), &other, a.id, 1)
        .await
        .is_err());
    assert!(quality::use_version(&pool, &other, a.id, 1).await.is_err());
    let editor = AuthCtx {
        role: Role::Editor,
        ..ctx
    };
    assert!(quality::use_version(&pool, &editor, a.id, 1).await.is_err());
}

#[tokio::test]
async fn the_approval_log_counts_decisions_that_went_against_the_agent() {
    let pool = pool().await;
    let (ctx, _) = tenant(&pool, Role::Owner).await;
    let (other, _) = tenant(&pool, Role::Owner).await;
    let empty = governance::approval_log(&pool, &ctx, 30).await.unwrap();
    assert_eq!(empty["override_rate"], Value::Null);
    let add = |status: &'static str, age: i32, expires: i32| {
        let (pool, ws, user) = (pool.clone(), ctx.workspace_id, ctx.user_id);
        async move {
            let by = matches!(status, "approved" | "rejected").then_some(user);
            sqlx::query(
                "INSERT INTO approval_requests (id, workspace_id, action, subject_id, action_digest, policy_version,
                                                summary, status, expires_at, decided_by, decided_at, created_at)
                 VALUES ($1,$2,'run.dispatch',$1,repeat('a',64),'policy-v1',$3,$3, now() + make_interval(hours => $6),
                         $4, CASE WHEN $4::uuid IS NULL THEN NULL ELSE now() - make_interval(days => $5) END,
                         now() - make_interval(days => $5))",
            )
            .bind(Uuid::new_v4())
            .bind(ws)
            .bind(status)
            .bind(by)
            .bind(age)
            .bind(expires)
            .execute(&pool)
            .await
            .unwrap();
        }
    };
    for s in ["approved", "approved", "approved", "rejected", "superseded"] {
        add(s, 1, 1).await;
    }
    add("pending", 1, -1).await;
    add("rejected", 60, 1).await;
    let log = governance::approval_log(&pool, &ctx, 30).await.unwrap();
    assert_eq!(
        (&log["decided"], &log["reversed"], &log["override_rate"]),
        (&json!(4), &json!(1), &json!(25.0))
    );
    let items = log["items"].as_array().unwrap();
    assert_eq!(items.len(), 6);
    assert!(items
        .iter()
        .any(|i| i["outcome"] == "expired" && i["decided_by"].is_null()));
    let theirs = governance::approval_log(&pool, &other, 30).await.unwrap();
    assert_eq!(theirs["items"], json!([]));
    assert!(governance::approval_log(&pool, &ctx, 0).await.is_err());
}
