//! Optivon AIx slice S4: one DEMO campaign from brief to report, its human gates and its money.

mod common;

use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use core_api::{campaigns, config::Config, routes, seed, team, AppState, MIGRATOR};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

struct World {
    pool: PgPool,
    app: axum::Router,
    ws: Uuid,
    brand: Uuid,
    owner: String,
}

impl World {
    async fn new() -> Self {
        let url = common::test_db_url();
        let pool = PgPool::connect(&url).await.unwrap();
        MIGRATOR.run(&pool).await.unwrap();
        sqlx::query("TRUNCATE workspaces, users CASCADE")
            .execute(&pool)
            .await
            .unwrap();
        let app = routes::router(AppState::new(
            pool.clone(),
            Arc::new(Config::for_tests(String::new())),
        ));
        let ws = Uuid::new_v4();
        let (owner, brand) = person(&pool, ws, "owner", &[]).await;
        World {
            pool,
            app,
            ws,
            brand,
            owner,
        }
    }

    async fn call(&self, token: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
        let r = Request::builder()
            .method(method)
            .uri(format!("/api/v1{path}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = self.app.clone().oneshot(r).await.unwrap();
        let status = res.status().as_u16();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 22)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// As the owner; the call has to succeed.
    async fn ok(&self, method: &str, path: &str, body: Value) -> Value {
        let (s, v) = self.call(&self.owner, method, path, body).await;
        assert!((200..300).contains(&s), "{method} {path}: {s} {v}");
        v
    }

    async fn refused(&self, path: &str, body: Value, status: u16, code: &str) {
        let (s, v) = self.call(&self.owner, "POST", path, body).await;
        assert_eq!(
            (s, v["error"]["code"].as_str()),
            (status, Some(code)),
            "{path}: {v}"
        );
    }

    async fn see(&self, id: &str) -> Value {
        self.ok("GET", &format!("/campaigns/{id}"), json!({})).await
    }

    async fn creator(&self, name: &str, followers: i64, rate: Option<i64>, demo: bool) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO creators (id, workspace_id, display_name, city, languages, niches, followers, tier, rate_min_minor,
                                   rate_max_minor, status, consent_basis, consent_at, demo)
             VALUES ($1,$2,$3,'Pune','{hi}','{beauty}',$4,'nano',$5,$5,'active','demo',now(),$6)",
        )
        .bind(id)
        .bind(self.ws)
        .bind(name)
        .bind(followers)
        .bind(rate)
        .bind(demo)
        .execute(&self.pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO creator_accounts (workspace_id, creator_id, platform, handle) VALUES ($1,$2,'instagram',$3)")
            .bind(self.ws)
            .bind(id)
            .bind(id.to_string())
            .execute(&self.pool)
            .await
            .unwrap();
        id
    }

    async fn campaign(&self, budget: i64) -> String {
        let made = self
            .ok(
                "POST",
                "/campaigns",
                json!({"brand_id": self.brand, "name": "DEMO serum launch", "intent": {
                    "industry": "d2c", "goal": "Try the serum", "product": "DEMO serum", "platform": "instagram",
                    "languages": ["hi"], "niches": ["beauty"], "places": ["Pune"], "budget_minor": budget}}),
            )
            .await;
        made["id"].as_str().unwrap().into()
    }

    /// Decide the one open request of this kind.
    async fn decide(&self, token: &str, id: &str, action: &str, yes: bool) -> (u16, Value) {
        let c = self.see(id).await;
        let r = c["requests"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["action"] == action)
            .unwrap_or_else(|| panic!("no open {action}: {c}"))
            .clone();
        let path = format!("/approval-requests/{}/resolve", r["id"].as_str().unwrap());
        let body = json!({"decision": if yes { "approved" } else { "rejected" }, "action_digest": r["action_digest"],
                          "reason": if yes { Value::Null } else { json!("Change it") }});
        self.call(token, "POST", &path, body).await
    }

    async fn approve(&self, id: &str, action: &str) {
        let (s, v) = self.decide(&self.owner, id, action, true).await;
        assert_eq!(s, 200, "{action}: {v}");
    }

    /// Bring a campaign to the point where offers can go out.
    async fn ready(&self, posts: i64, window: i64) -> String {
        let id = self.campaign(10_000_000).await;
        let at = format!("/campaigns/{id}");
        self.ok("POST", &format!("{at}/contract"), contract(posts, window))
            .await;
        self.approve(&id, "campaign.contract").await;
        self.ok("POST", &format!("{at}/plan"), plan()).await;
        self.approve(&id, "campaign.plan").await;
        self.ok("POST", &format!("{at}/shortlist"), json!({})).await;
        self.ok("POST", &format!("{at}/brief"), brief()).await;
        self.approve(&id, "campaign.brief").await;
        id
    }

    async fn step(&self, creator: &str, body: Value) {
        self.ok("POST", &format!("/campaign-creators/{creator}/steps"), body)
            .await;
    }
}

fn contract(posts: i64, window: i64) -> Value {
    json!({"posts": posts, "unit_price_minor": 99_999, "creator_share_percent": 70, "window_days": window})
}
fn plan() -> Value {
    json!({"offer_hours": 48, "draft_days": 5})
}
fn brief() -> Value {
    json!({"text": "Show your evening routine.", "disclosure": "#ad", "must_say": ["DEMO serum"], "must_avoid": ["cures"]})
}
fn draft(caption: &str) -> Value {
    json!({"action": "draft", "caption": caption, "media_url": "https://example.com/video"})
}

async fn person(pool: &PgPool, ws: Uuid, role: &str, duties: &[&str]) -> (String, Uuid) {
    let (user, brand, token) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4().to_string());
    seed::seed_workspace(pool, (ws, user, brand), &format!("w{user}"), role, &token)
        .await
        .unwrap();
    sqlx::query("UPDATE memberships SET duties=$3 WHERE workspace_id=$1 AND user_id=$2")
        .bind(ws)
        .bind(user)
        .bind(duties)
        .execute(pool)
        .await
        .unwrap();
    (token, brand)
}

fn with(c: &Value, status: &str) -> Vec<String> {
    c["creators"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["status"] == status)
        .map(|x| x["id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn one_demo_campaign_runs_from_brief_to_report_and_the_money_adds_up() {
    let w = World::new().await;
    for (name, followers, rate) in [
        ("DEMO A", 9_000, Some(60_000)),
        ("DEMO B", 8_000, Some(60_000)),
        ("DEMO C", 7_000, None),
        ("DEMO too dear", 99_000, Some(70_000)),
    ] {
        w.creator(name, followers, rate, true).await;
    }
    // A real person is never part of a practice campaign.
    w.creator("Real person", 50_000, None, false).await;

    let id = w.campaign(250_000).await;
    let at = format!("/campaigns/{id}");
    // Nothing can be skipped, and the price has to fit the budget.
    w.refused(&format!("{at}/plan"), plan(), 409, "illegal_transition")
        .await;
    w.refused(
        &format!("{at}/offers"),
        json!({}),
        409,
        "illegal_transition",
    )
    .await;
    w.refused(
        &format!("{at}/contract"),
        contract(3, 0),
        422,
        "validation_error",
    )
    .await;
    w.ok("POST", &format!("{at}/contract"), contract(2, 0))
        .await;
    // Turned down with a reason, then sent again as version 2.
    let (s, _) = w.decide(&w.owner, &id, "campaign.contract", false).await;
    assert_eq!(s, 200);
    assert_eq!(w.see(&id).await["status"], "draft_intent");
    w.ok("POST", &format!("{at}/contract"), contract(2, 0))
        .await;
    w.approve(&id, "campaign.contract").await;
    let c = w.see(&id).await;
    assert_eq!(
        (&c["status"], &c["documents"]["contract"]["version"]),
        (&json!("planning"), &json!(2))
    );
    w.ok("POST", &format!("{at}/plan"), plan()).await;
    let p = w.see(&id).await["documents"]["plan"]["body"].clone();
    assert_eq!(
        (&p["ready"], &p["hold_minor"], &p["tiers"]["nano"]),
        (&json!(3), &json!(199_998), &json!(2))
    );
    w.approve(&id, "campaign.plan").await;
    w.ok("POST", &format!("{at}/shortlist"), json!({})).await;
    let c = w.see(&id).await;
    let names: Vec<&str> = c["creators"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["DEMO A", "DEMO B", "DEMO C"]);
    assert_eq!(c["report"]["hold_minor"], 199_998);

    // The agent only writes a draft; the campaign does not move.
    w.ok("POST", &format!("{at}/brief-draft"), json!({})).await;
    let c = w.see(&id).await;
    assert_eq!(
        (&c["status"], &c["brief_run"]["status"]),
        (&json!("briefing"), &json!("queued"))
    );
    w.ok("POST", &format!("{at}/brief"), brief()).await;
    w.approve(&id, "campaign.brief").await;

    assert_eq!(
        w.ok("POST", &format!("{at}/offers"), json!({})).await["offered"],
        2
    );
    w.refused(&format!("{at}/offers"), json!({}), 409, "no_free_place")
        .await;
    let offered = with(&w.see(&id).await, "offered");
    let (a, b) = (&offered[0], &offered[1]);
    w.step(
        a,
        json!({"action": "answer", "accepted": true, "note": "Said yes on the phone"}),
    )
    .await;
    // B lets the offer run out; the place goes to C.
    sqlx::query("UPDATE campaign_creators SET offer_expires_at = now() WHERE id=$1::uuid")
        .bind(b)
        .execute(&w.pool)
        .await
        .unwrap();
    w.refused(
        &format!("/campaign-creators/{b}/steps"),
        json!({"action": "answer", "accepted": true, "note": "Late"}),
        409,
        "offer_expired",
    )
    .await;
    assert_eq!(campaigns::expire_offers(&w.pool).await.unwrap(), 1);
    w.ok("POST", &format!("{at}/offers"), json!({})).await;
    let third = with(&w.see(&id).await, "offered")[0].clone();
    let third = &third;
    w.step(
        third,
        json!({"action": "answer", "accepted": true, "note": "Said yes"}),
    )
    .await;
    assert_eq!(w.see(&id).await["status"], "in_production");

    // A draft without the paid label never reaches a person.
    w.step(a, draft("My evening with DEMO serum")).await;
    let c = w.see(&id).await;
    assert_eq!(&with(&c, "changes_requested")[0], a);
    assert_eq!(c["requests"], json!([]));
    w.step(a, draft("#ad My evening with DEMO serum")).await;
    assert_eq!(w.see(&id).await["status"], "review_pending");
    let steps = format!("/campaign-creators/{a}/steps");
    let post = json!({"action": "published", "url": "https://www.instagram.com/reel/DEMO1/?x=1"});
    w.refused(&steps, post.clone(), 409, "illegal_transition")
        .await;
    w.approve(&id, "campaign.draft").await;
    // A changed draft takes the approval away again.
    w.step(a, draft("#ad My new evening with DEMO serum")).await;
    w.refused(&steps, post.clone(), 409, "illegal_transition")
        .await;
    w.approve(&id, "campaign.draft").await;
    w.step(third, draft("#ad DEMO serum at night")).await;
    w.approve(&id, "campaign.draft").await;
    assert_eq!(w.see(&id).await["status"], "live");
    w.step(a, post).await;
    // The same post under another address does not count for a second creator.
    w.refused(
        &format!("/campaign-creators/{third}/steps"),
        json!({"action": "published", "url": "https://instagram.com/p/DEMO1"}),
        409,
        "post_already_used",
    )
    .await;
    w.step(
        third,
        json!({"action": "published", "url": "https://instagram.com/p/DEMO2"}),
    )
    .await;
    let good =
        json!({"action": "check", "live": true, "disclosed": true, "note": "Seen on the page"});
    w.step(a, good.clone()).await;
    w.refused(&steps, good, 409, "illegal_transition").await;
    w.step(
        third,
        json!({"action": "check", "live": true, "disclosed": false, "note": "Label removed"}),
    )
    .await;
    assert_eq!(w.see(&id).await["status"], "settling");
    w.ok(
        "POST",
        &format!("{at}/state"),
        json!({"action": "close", "reason": "All done"}),
    )
    .await;

    let c = w.see(&id).await;
    assert_eq!(c["status"], "closed");
    let r = &c["report"];
    let n = |k: &str| r[k].as_i64().unwrap();
    assert_eq!(
        (
            n("offered"),
            n("accepted"),
            n("published"),
            n("verified"),
            n("failed")
        ),
        (3, 2, 2, 1, 1)
    );
    assert_eq!(
        (
            n("creator_pay_minor"),
            n("platform_fee_minor"),
            n("refund_minor")
        ),
        (69_999, 30_000, 99_999)
    );
    assert_eq!(
        n("hold_minor"),
        n("creator_pay_minor") + n("platform_fee_minor") + n("refund_minor")
    );
    // Every decision is on record, with its reason and a link to the campaign.
    let log = w.ok("GET", "/approval-log", json!({})).await;
    let decided: Vec<&Value> = log["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| ["approved", "rejected"].contains(&i["outcome"].as_str().unwrap()))
        .collect();
    assert_eq!(decided.len(), 7);
    assert!(decided.iter().all(|i| i["link"] == json!(at)));
    assert!(decided
        .iter()
        .any(|i| i["outcome"] == "rejected" && i["reason"] == "Change it"));
    let d = w.ok("GET", "/dashboards/creator_ops", json!({})).await;
    let kpi = |k: &str| {
        let x = d["kpis"].as_array().unwrap().iter().find(|x| x["key"] == k);
        x.unwrap().clone()
    };
    assert_eq!(kpi("verified_posts")["value"], 1.0);
    assert_eq!(kpi("verified_posts")["demo"], true);
    assert!((kpi("acceptance")["value"].as_f64().unwrap() - 200.0 / 3.0).abs() < 1e-9);
    // The person is forgotten; the money lines stay.
    w.ok("DELETE", "/creator-directory/demo", json!({})).await;
    let c = w.see(&id).await;
    assert_eq!(c["creators"][0]["name"], Value::Null);
    assert_eq!(c["report"]["creator_pay_minor"], 69_999);
}

#[tokio::test]
async fn only_the_right_people_pass_a_gate_and_nobody_sees_another_workspace() {
    let w = World::new().await;
    w.creator("DEMO A", 9_000, None, true).await;
    let (editor, _) = person(&w.pool, w.ws, "editor", &[]).await;
    let (brand, _) = person(&w.pool, w.ws, "viewer", &["brand"]).await;
    let (viewer, _) = person(&w.pool, w.ws, "viewer", &[]).await;
    let (ops, _) = person(&w.pool, w.ws, "editor", &["creator_ops"]).await;
    let (other, _) = person(&w.pool, Uuid::new_v4(), "owner", &[]).await;

    let id = w.campaign(1_000_000).await;
    let at = format!("/campaigns/{id}");
    for (method, path) in [("GET", at.clone()), ("POST", format!("{at}/contract"))] {
        let (s, _) = w.call(&other, method, &path, contract(1, 0)).await;
        assert_eq!(s, 404, "{path}");
    }
    assert_eq!(
        w.call(&other, "GET", "/campaigns", json!({})).await.1["items"],
        json!([])
    );
    let (s, _) = w
        .call(&brand, "POST", &format!("{at}/contract"), contract(1, 0))
        .await;
    assert_eq!(s, 403, "a viewer proposes nothing");
    let (s, _) = w
        .call(&editor, "POST", &format!("{at}/contract"), contract(1, 0))
        .await;
    assert_eq!(s, 204);
    for (who, t) in [("editor", &editor), ("viewer", &viewer), ("ops", &ops)] {
        let (s, v) = w.decide(t, &id, "campaign.contract", true).await;
        assert_eq!(
            (s, v["error"]["code"].as_str()),
            (403, Some("duty_required")),
            "{who}"
        );
    }
    assert_eq!(
        w.decide(&other, &id, "campaign.contract", true).await.0,
        404
    );
    // A rejection says why.
    let r = w.see(&id).await["requests"][0].clone();
    let path = format!("/approval-requests/{}/resolve", r["id"].as_str().unwrap());
    let no = json!({"decision": "rejected", "action_digest": r["action_digest"]});
    assert_eq!(w.call(&brand, "POST", &path, no).await.0, 422);
    assert_eq!(
        w.decide(&brand, &id, "campaign.contract", true).await.0,
        200
    );
    // The old request can not be used a second time.
    let again = json!({"decision": "approved", "action_digest": r["action_digest"]});
    assert_eq!(w.call(&brand, "POST", &path, again).await.0, 409);
    // Closing and cancelling end in payments, so they are the owner's.
    let cancel = json!({"action": "cancel", "reason": "x"});
    let (s, _) = w
        .call(&editor, "POST", &format!("{at}/state"), cancel)
        .await;
    assert_eq!(s, 403);
}

#[tokio::test]
async fn pausing_stops_the_work_and_cancelling_pays_for_checked_posts_only() {
    let w = World::new().await;
    for n in 0..4 {
        w.creator(&format!("DEMO {n}"), 5_000 + n, None, true).await;
    }
    let id = w.ready(2, 7).await;
    let at = format!("/campaigns/{id}");
    w.ok("POST", &format!("{at}/offers"), json!({})).await;
    let x = with(&w.see(&id).await, "offered");
    let state = |a: &str| json!({"action": a, "reason": "Test"});
    w.ok("POST", &format!("{at}/state"), state("pause")).await;
    let yes = json!({"action": "answer", "accepted": true, "note": "Yes"});
    let steps = format!("/campaign-creators/{}/steps", x[0]);
    w.refused(&steps, yes.clone(), 409, "illegal_transition")
        .await;
    w.ok("POST", &format!("{at}/state"), state("resume")).await;
    for c in &x {
        w.step(c, yes.clone()).await;
    }
    // One gives up, so the place is free again.
    w.step(&x[1], json!({"action": "drop", "reason": "Fell ill"}))
        .await;
    assert_eq!(w.see(&id).await["status"], "outreach");
    w.step(&x[0], draft("#ad DEMO serum")).await;
    w.approve(&id, "campaign.draft").await;
    w.step(
        &x[0],
        json!({"action": "published", "url": "https://instagram.com/p/DEMO9"}),
    )
    .await;
    let good = json!({"action": "check", "live": true, "disclosed": true, "note": "Still there"});
    w.refused(&steps, good.clone(), 409, "window_open").await;
    w.refused(
        &format!("{at}/state"),
        state("cancel"),
        409,
        "posts_unchecked",
    )
    .await;
    sqlx::query(
        "UPDATE campaign_creators SET published_at = now() - interval '7 days' WHERE id=$1::uuid",
    )
    .bind(&x[0])
    .execute(&w.pool)
    .await
    .unwrap();
    w.step(&x[0], good).await;
    w.ok("POST", &format!("{at}/state"), state("cancel")).await;
    let c = w.see(&id).await;
    assert_eq!(c["status"], "cancelled");
    assert_eq!(
        (
            &c["report"]["creator_pay_minor"],
            &c["report"]["refund_minor"]
        ),
        (&json!(69_999), &json!(99_999))
    );
    w.refused(
        &format!("{at}/state"),
        state("resume"),
        409,
        "illegal_transition",
    )
    .await;
}

#[tokio::test]
async fn a_dispute_freezes_one_post_and_the_money_still_adds_up() {
    let w = World::new().await;
    for n in 0..4 {
        w.creator(&format!("DEMO {n}"), 5_000 + n, None, true).await;
    }
    let id = w.ready(4, 0).await;
    let at = format!("/campaigns/{id}");
    w.ok("POST", &format!("{at}/offers"), json!({})).await;
    let x = with(&w.see(&id).await, "offered");
    for (n, c) in x.iter().enumerate() {
        w.step(
            c,
            json!({"action": "answer", "accepted": true, "note": "Yes"}),
        )
        .await;
        w.step(c, draft("#ad DEMO serum")).await;
        w.approve(&id, "campaign.draft").await;
        w.step(
            c,
            json!({"action": "published", "url": format!("https://instagram.com/p/D{n}")}),
        )
        .await;
        w.step(
            c,
            json!({"action": "check", "live": true, "disclosed": true, "note": "Seen"}),
        )
        .await;
    }
    let dispute = json!({"action": "dispute", "reason": "The label was removed later"});
    let decide = |counts: bool| json!({"action": "decide_dispute", "counts": counts, "reason": "Looked again"});
    let steps = |n: usize| format!("/campaign-creators/{}/steps", x[n]);
    // pay, fee, back to the brand, frozen, and whether it all agrees
    let money = || async {
        let v = w.ok("GET", "/finance", json!({})).await;
        let m = v["items"][0].clone();
        let n = |k: &str| m[k].as_i64().unwrap();
        assert_eq!(n("hold_minor"), 399_996);
        let r = w.see(&id).await["report"].clone();
        for k in [
            "hold_minor",
            "creator_pay_minor",
            "platform_fee_minor",
            "refund_minor",
            "frozen_minor",
        ] {
            assert_eq!(
                r[k], m[k],
                "the campaign page and the finance page agree on {k}"
            );
        }
        (
            n("creator_pay_minor"),
            n("platform_fee_minor"),
            n("refund_minor"),
            n("frozen_minor"),
            m["matches"] == true,
        )
    };
    let one = (69_999, 30_000);
    assert_eq!(money().await, (4 * one.0, 4 * one.1, 0, 0, true));

    // An editor may not object; a viewer with the Brand duty may, but not decide.
    let (editor, _) = person(&w.pool, w.ws, "editor", &[]).await;
    let (brand, _) = person(&w.pool, w.ws, "viewer", &["brand"]).await;
    assert_eq!(
        w.call(&editor, "POST", &steps(0), dispute.clone()).await.0,
        403
    );
    for n in 0..3 {
        assert_eq!(
            w.call(&brand, "POST", &steps(n), dispute.clone()).await.0,
            204
        );
    }
    assert_eq!(
        w.call(&brand, "POST", &steps(0), decide(false)).await.0,
        403
    );
    assert_eq!(w.call(&editor, "GET", "/finance", json!({})).await.0, 403);
    w.refused(&steps(0), dispute.clone(), 409, "illegal_transition")
        .await;
    w.refused(&steps(3), decide(false), 409, "illegal_transition")
        .await;
    assert_eq!(
        w.see(&id).await["status"],
        "settling",
        "the place stays taken"
    );
    assert_eq!(money().await, (4 * one.0, 4 * one.1, 0, 3 * 99_999, true));

    // One is lost before the end. Closing settles the rest and leaves the two others frozen.
    w.step(&x[0], decide(false)).await;
    assert_eq!(money().await, (3 * one.0, 3 * one.1, 0, 2 * 99_999, true));
    w.ok(
        "POST",
        &format!("{at}/state"),
        json!({"action": "close", "reason": "Done"}),
    )
    .await;
    let c = w.see(&id).await;
    assert_eq!((with(&c, "paid").len(), with(&c, "disputed").len()), (1, 2));
    assert_eq!(
        money().await,
        (3 * one.0, 3 * one.1, 99_999, 2 * 99_999, true)
    );

    // After the end one is lost and one counts.
    w.step(&x[1], decide(false)).await;
    w.step(&x[2], decide(true)).await;
    w.refused(&steps(2), decide(false), 409, "illegal_transition")
        .await;
    assert_eq!(money().await, (2 * one.0, 2 * one.1, 2 * 99_999, 0, true));
    let c = w.see(&id).await;
    assert_eq!(
        (c["status"].as_str(), with(&c, "paid").len()),
        (Some("closed"), 2)
    );
    let d = w.ok("GET", "/dashboards/creator_ops", json!({})).await;
    let kpis = d["kpis"].as_array().unwrap();
    let kpi = kpis.iter().find(|k| k["key"] == "verified_posts").unwrap();
    assert_eq!(
        kpi["value"], 2.0,
        "a post counts once, a lost one not at all"
    );

    // The check sees a single paisa, also when two wrong lines hide each other in the total.
    for (n, by) in [(2, 1), (3, -1)] {
        sqlx::query("UPDATE campaign_ledger SET amount_minor = amount_minor + $2 WHERE campaign_creator_id=$1::uuid AND kind='creator_pay'")
            .bind(&x[n])
            .bind(by as i64)
            .execute(&w.pool)
            .await
            .unwrap();
        assert!(!money().await.4);
    }
}

#[tokio::test]
async fn a_new_price_counts_from_its_day_and_a_contract_keeps_its_own() {
    let w = World::new().await;
    let (editor, _) = person(&w.pool, w.ws, "editor", &[]).await;
    let (other, _) = person(&w.pool, Uuid::new_v4(), "owner", &[]).await;
    let rates = || w.ok("GET", "/rate-card", json!({}));
    assert_eq!(
        rates().await,
        json!({"unit_price_minor": null, "items": []}),
        "no price until the owner sets one"
    );
    let price = |p: i64| json!({"unit_price_minor": p});
    let (s, _) = w.call(&editor, "POST", "/rate-card", price(50_000)).await;
    assert_eq!(s, 403, "only the owner sets prices");

    w.ok("POST", "/rate-card", price(50_000)).await;
    let id = w.campaign(1_000_000).await;
    w.ok(
        "POST",
        &format!("/campaigns/{id}/contract"),
        json!({"posts": 2, "unit_price_minor": 50_000, "creator_share_percent": 70, "window_days": 0}),
    )
    .await;
    w.approve(&id, "campaign.contract").await;
    w.ok("POST", "/rate-card", price(60_000)).await;
    w.ok(
        "POST",
        "/rate-card",
        json!({"unit_price_minor": 70_000, "effective_from": "2999-01-01"}),
    )
    .await;

    let r = rates().await;
    assert_eq!(
        r["unit_price_minor"], 60_000,
        "a later day does not count yet"
    );
    let set: Vec<_> = r["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["unit_price_minor"].as_i64().unwrap())
        .collect();
    assert_eq!(set, [70_000, 60_000, 50_000], "every price stays");
    assert_eq!(
        w.see(&id).await["documents"]["contract"]["body"]["unit_price_minor"],
        50_000
    );
    for bad in [
        price(0),
        json!({"unit_price_minor": 50_000, "effective_from": "2020-01-01"}),
    ] {
        assert_eq!(w.call(&w.owner, "POST", "/rate-card", bad).await.0, 422);
    }
    let (_, theirs) = w.call(&other, "GET", "/rate-card", json!({})).await;
    assert_eq!(theirs["items"], json!([]), "another workspace sees nothing");
}

#[tokio::test]
async fn a_creator_with_a_login_sees_and_does_only_their_own_work() {
    let w = World::new().await;
    let asha = w.creator("DEMO Asha", 9_000, Some(60_000), true).await;
    w.creator("DEMO Bina", 8_000, None, true).await;
    let real = w.creator("Real person", 7_000, None, false).await;
    let (editor, _) = person(&w.pool, w.ws, "editor", &[]).await;
    // Everybody has a workspace of their own; a creator only adds offers to it.
    let home = Uuid::new_v4();
    let (me, _) = person(&w.pool, home, "owner", &[]).await;
    let (stranger, _) = person(&w.pool, Uuid::new_v4(), "owner", &[]).await;
    let user_of = |t: String| {
        let pool = w.pool.clone();
        async move {
            sqlx::query_scalar::<_, Uuid>("SELECT user_id FROM api_tokens WHERE token_sha256=$1")
                .bind(core_api::auth::sha256_hex(&t))
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let (my_user, strange_user) = (user_of(me.clone()).await, user_of(stranger.clone()).await);

    // The link: only for Creator Ops, only for a DEMO creator, and a new one ends the one before.
    let login = format!("/creator-directory/{asha}/login");
    assert_eq!(w.call(&editor, "POST", &login, json!({})).await.0, 403);
    assert_eq!(w.call(&me, "POST", &login, json!({})).await.0, 404);
    w.refused(
        &format!("/creator-directory/{real}/login"),
        json!({}),
        409,
        "creator_not_ready",
    )
    .await;
    let token = |v: Value| v["token"].as_str().unwrap().to_string();
    let old = token(w.ok("POST", &login, json!({})).await);
    let new = token(w.ok("POST", &login, json!({})).await);
    assert!(team::join(&w.pool, my_user, &old).await.is_err());
    let look = team::look(&w.pool, &new).await.unwrap();
    assert_eq!(
        (&look["creator"], &look["role"]),
        (&json!("DEMO Asha"), &Value::Null)
    );
    let team_page = w.ok("GET", "/team", json!({})).await;
    assert_eq!(team_page["invitations"], json!([]));
    team::join(&w.pool, my_user, &new).await.unwrap();
    assert!(team::join(&w.pool, strange_user, &new).await.is_err());
    w.refused(&login, json!({}), 409, "already_connected").await;
    let members: i64 = sqlx::query_scalar("SELECT count(*) FROM memberships WHERE user_id=$1")
        .bind(my_user)
        .fetch_one(&w.pool)
        .await
        .unwrap();
    assert_eq!(members, 1, "only their own workspace");
    assert_eq!(
        w.call(&me, "GET", "/me", json!({})).await.1["creator"],
        true
    );

    // A place on a shortlist is not an offer yet.
    let id = w.ready(2, 0).await;
    let mine = |t: String| {
        let w = &w;
        async move {
            let (s, v) = w.call(&t, "GET", "/my-offers", json!({})).await;
            assert_eq!(s, 200, "{v}");
            v["items"].as_array().unwrap().clone()
        }
    };
    assert!(mine(me.clone()).await.is_empty());
    w.ok("POST", &format!("/campaigns/{id}/offers"), json!({}))
        .await;
    let offers = mine(me.clone()).await;
    assert_eq!(offers.len(), 1, "{offers:?}");
    let o = &offers[0];
    assert_eq!(
        (&o["status"], &o["open"]),
        (&json!("offered"), &json!(true))
    );
    assert_eq!(o["pay_minor"], 69_999);
    assert!(o["brief"]["text"].is_string());
    let seen = o.to_string();
    for secret in ["99999", "percent", "Bina", "score", "budget"] {
        assert!(!seen.contains(secret), "{secret} in {seen}");
    }
    assert!(mine(stranger.clone()).await.is_empty());

    // Their own steps, on their own offer, and no other door into that workspace.
    let x = o["id"].as_str().unwrap().to_string();
    let other = w.see(&id).await["creators"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "DEMO Bina")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let path = format!("/my-offers/{x}/steps");
    let yes = json!({"action": "answer", "accepted": true});
    let theirs = format!("/my-offers/{other}/steps");
    assert_eq!(w.call(&me, "POST", &theirs, yes.clone()).await.0, 404);
    assert_eq!(w.call(&stranger, "POST", &path, yes.clone()).await.0, 404);
    let staff = format!("/campaign-creators/{x}/steps");
    for (path, body) in [
        (
            &path,
            json!({"action": "check", "live": true, "disclosed": true, "note": "fine"}),
        ),
        (&path, json!({"action": "drop", "reason": "x"})),
    ] {
        assert_eq!(w.call(&me, "POST", path, body).await.0, 422);
    }
    let as_staff = json!({"action": "answer", "accepted": true, "note": "x"});
    assert_eq!(w.call(&me, "POST", &staff, as_staff).await.0, 404);
    assert_eq!(
        w.call(&me, "GET", &format!("/campaigns/{id}"), json!({}))
            .await
            .0,
        404
    );

    let go = |body: Value| {
        let (w, me, path) = (&w, &me, &path);
        async move {
            let (s, v) = w.call(me, "POST", path, body).await;
            assert_eq!(s, 204, "{v}");
        }
    };
    go(yes.clone()).await;
    assert_eq!(
        w.call(&me, "POST", &path, yes).await.0,
        409,
        "answered once"
    );
    go(json!({"action": "draft", "caption": "My evening", "media_url": null})).await;
    let o = mine(me.clone()).await.remove(0);
    assert_eq!(o["status"], "changes_requested");
    assert!(o["note"].as_str().unwrap().contains("#ad"), "{o}");
    let caption = format!("#ad {}", brief()["must_say"][0].as_str().unwrap_or("Hello"));
    go(json!({"action": "draft", "caption": caption, "media_url": null})).await;
    assert_eq!(mine(me.clone()).await[0]["status"], "submitted");
    w.approve(&id, "campaign.draft").await;
    let post = json!({"action": "published", "url": "https://www.instagram.com/p/DEMOasha1/"});
    go(post).await;
    w.step(
        &x,
        json!({"action": "check", "live": true, "disclosed": true, "note": "fine"}),
    )
    .await;
    assert_eq!(mine(me.clone()).await[0]["status"], "verified");

    // Pausing the campaigns module, or taking the login away, closes the page.
    w.ok(
        "PUT",
        &format!("/workspaces/{}/modules/campaigns", w.ws),
        json!({"on": false}),
    )
    .await;
    assert!(mine(me.clone()).await.is_empty());
    let again = json!({"action": "answer", "accepted": true});
    assert_eq!(w.call(&me, "POST", &path, again).await.0, 403);
    w.ok(
        "PUT",
        &format!("/workspaces/{}/modules/campaigns", w.ws),
        json!({"on": true}),
    )
    .await;
    w.ok("DELETE", &login, json!({})).await;
    assert!(mine(me.clone()).await.is_empty());
    assert_eq!(
        w.call(&me, "GET", "/me", json!({})).await.1["creator"],
        false
    );
}
