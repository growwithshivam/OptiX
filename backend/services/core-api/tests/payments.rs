//! ADR 0025: test-mode payment links, the worker's reports and the providers' signed messages.

mod common;

use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use base64::prelude::{Engine, BASE64_STANDARD};
use core_api::config::Config;
use core_api::payments::Providers;
use core_api::{routes, seed, AppState, MIGRATOR};
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const WORKER: &str = "test-internal-token-0123456789";

struct World {
    pool: PgPool,
    app: axum::Router,
    ws: Uuid,
    owner: String,
}

impl World {
    async fn new(keys: &'static [&'static str]) -> Self {
        let url = common::test_db_url();
        let pool = PgPool::connect(&url).await.unwrap();
        MIGRATOR.run(&pool).await.unwrap();
        sqlx::query("TRUNCATE workspaces, users CASCADE")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("TRUNCATE payment_events")
            .execute(&pool)
            .await
            .unwrap();
        let mut cfg = Config::for_tests(String::new());
        cfg.payments = Providers::from(|k| {
            keys.iter().any(|p| k.starts_with(p)).then(|| match k {
                "RAZORPAY_KEY_ID" => "rzp_test_abc".into(),
                _ => format!("secret-of-{k}"),
            })
        });
        let ws = Uuid::new_v4();
        let owner = format!("tok-{}", Uuid::new_v4());
        seed::seed_workspace(
            &pool,
            (ws, Uuid::new_v4(), Uuid::new_v4()),
            "P",
            "owner",
            &owner,
        )
        .await
        .unwrap();
        World {
            app: routes::router(AppState::new(pool.clone(), Arc::new(cfg))),
            pool,
            ws,
            owner,
        }
    }

    async fn send(&self, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, Value) {
        let mut r = Request::builder().method("POST").uri(path);
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        let r = r
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = self.app.clone().oneshot(r).await.unwrap();
        let s = res.status().as_u16();
        let b = axum::body::to_bytes(res.into_body(), 1 << 22)
            .await
            .unwrap();
        (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }

    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let auth = format!("Bearer {}", self.owner);
        self.send(
            &format!("/api/v1{path}"),
            &[("authorization", &auth)],
            &body.to_string(),
        )
        .await
    }

    async fn worker(&self, path: &str, body: Value) -> (u16, Value) {
        let auth = format!("Bearer {WORKER}");
        self.send(
            &format!("/internal{path}"),
            &[("authorization", &auth)],
            &body.to_string(),
        )
        .await
    }

    async fn make(&self, amount: i64, phone: Option<&str>) -> Uuid {
        let (s, v) = self
            .post(
                "/payments",
                json!({"purpose": "DEMO hold", "amount_minor": amount, "payer_phone": phone}),
            )
            .await;
        assert_eq!(s, 201, "{v}");
        v["id"].as_str().unwrap().parse().unwrap()
    }

    /// Everything the worker has to do now.
    async fn due(&self) -> Vec<Value> {
        sqlx::query("UPDATE payments SET next_check_at=now()")
            .execute(&self.pool)
            .await
            .unwrap();
        let (s, v) = self.worker("/payments/claim", json!({})).await;
        assert_eq!(s, 200);
        v["items"].as_array().unwrap().clone()
    }

    async fn report(&self, item: &Value, mut body: Value) -> u16 {
        body["lease_token"] = item["lease_token"].clone();
        let path = format!("/payments/{}/report", item["id"].as_str().unwrap());
        self.worker(&path, body).await.0
    }

    async fn link(&self, provider: &str) {
        for i in self.due().await {
            let s = self
                .report(
                    &i,
                    json!({"outcome": "link", "provider": provider, "link_id": "plink_1", "url": "https://rzp.io/i/x", "note": null}),
                )
                .await;
            assert_eq!(s, 204);
        }
    }

    async fn row(&self, id: Uuid) -> (String, Option<String>, Option<Vec<u8>>) {
        sqlx::query_as("SELECT status, note, payer_phone FROM payments WHERE id=$1")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn razorpay(&self, event: &str, id: Uuid, paid: i64) -> u16 {
        self.razorpay_says("paid", event, id, paid).await
    }

    async fn razorpay_says(&self, what: &str, event: &str, id: Uuid, paid: i64) -> u16 {
        let body = json!({"event": format!("payment_link.{what}"), "payload": {
            "payment_link": {"entity": {"id": "plink_1", "reference_id": id, "status": what, "amount_paid": paid}},
            "payment": {"entity": {"id": "pay_1"}}}})
        .to_string();
        let sig = hex::encode(mac("secret-of-RAZORPAY_WEBHOOK_SECRET", &body));
        self.send(
            "/api/v1/webhooks/razorpay",
            &[
                ("x-razorpay-signature", &sig),
                ("x-razorpay-event-id", event),
            ],
            &body,
        )
        .await
        .0
    }
}

fn mac(secret: &str, text: &str) -> Vec<u8> {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(secret.as_bytes()).unwrap();
    m.update(text.as_bytes());
    m.finalize().into_bytes().to_vec()
}

#[tokio::test]
async fn without_keys_nothing_is_made_and_the_page_still_works() {
    let w = World::new(&[]).await;
    let (s, v) = w
        .post(
            "/payments",
            json!({"purpose": "DEMO hold", "amount_minor": 500}),
        )
        .await;
    assert_eq!(
        (s, &v["error"]["code"]),
        (409, &json!("payments_not_connected"))
    );
    let (s, _) = w
        .send(
            "/api/v1/webhooks/razorpay",
            &[("x-razorpay-signature", "00")],
            "{}",
        )
        .await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn a_signed_message_pays_once_and_a_forged_one_never() {
    let w = World::new(&["RAZORPAY", "CASHFREE"]).await;
    let id = w.make(199_998, None).await;
    w.link("razorpay").await;
    assert_eq!(w.row(id).await.0, "waiting");

    let forged = json!({"event": "payment_link.paid", "payload": {"payment_link": {"entity": {"reference_id": id, "amount_paid": 199_998}}}})
        .to_string();
    let wrong = hex::encode(mac("another secret", &forged));
    for sig in [wrong.as_str(), "", "zz"] {
        let h = [("x-razorpay-signature", sig)];
        let (s, _) = w.send("/api/v1/webhooks/razorpay", &h, &forged).await;
        assert_eq!(s, 401);
    }
    assert_eq!(w.row(id).await.0, "waiting");

    assert_eq!(w.razorpay("evt_1", id, 199_998).await, 204);
    assert_eq!(w.razorpay("evt_1", id, 199_998).await, 204);
    assert_eq!(w.razorpay("evt_2", id, 199_998).await, 204);
    assert_eq!(w.row(id).await.0, "paid");
    let count = |q: &'static str| {
        let pool = w.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(q)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert_eq!(
        count("SELECT count(*) FROM audit_events WHERE action='payment.paid'").await,
        1
    );
    assert_eq!(count("SELECT count(*) FROM payment_events").await, 2);
    assert!(w.due().await.is_empty(), "a paid link is not asked again");
}

#[tokio::test]
async fn money_that_does_not_fit_goes_to_a_person() {
    let w = World::new(&["RAZORPAY"]).await;
    let id = w.make(500, None).await;
    w.link("razorpay").await;
    w.razorpay("e1", id, 400).await;
    let (status, note, _) = w.row(id).await;
    assert_eq!(status, "review");
    assert!(note.unwrap().contains("400"));
    // A person closes it, so it blocks nothing any more.
    let close = format!("/payments/{id}/cancel");
    assert_eq!(w.post(&close, json!({})).await.0, 204);
    assert_eq!(w.row(id).await.0, "cancelled");
    assert_eq!(w.post(&close, json!({})).await.0, 409);

    // Cancelled here, paid there at the same moment.
    let id = w.make(500, None).await;
    w.link("razorpay").await;
    assert_eq!(
        w.post(&format!("/payments/{id}/cancel"), json!({})).await.0,
        204
    );
    let due = w.due().await;
    let item = due.iter().find(|i| i["id"] == json!(id)).unwrap();
    assert_eq!(item["todo"], "cancel");
    w.report(
        item,
        json!({"outcome": "state", "state": "cancelled", "paid_minor": 0, "payment_id": null}),
    )
    .await;
    assert_eq!(w.row(id).await.0, "cancelled");
    w.razorpay("e2", id, 500).await;
    assert_eq!(w.row(id).await.0, "review");
}

#[tokio::test]
async fn cashfree_messages_are_checked_with_its_own_signature() {
    let w = World::new(&["CASHFREE"]).await;
    let (s, _) = w
        .post(
            "/payments",
            json!({"purpose": "DEMO hold", "amount_minor": 5507}),
        )
        .await;
    assert_eq!(s, 422, "Cashfree needs a phone number");
    let id = w.make(5507, Some("+91 98765 43210")).await;
    let sealed = w.row(id).await.2.unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("98765"));
    let due = w.due().await;
    assert_eq!(due[0]["payer_phone"], "+919876543210");
    assert_eq!(due[0]["todo"], "create");
    w.report(
        &due[0],
        json!({"outcome": "link", "provider": "cashfree", "link_id": id, "url": "https://payments-test.cashfree.com/links/x",
               "note": "Razorpay did not answer"}),
    )
    .await;
    assert_eq!(
        w.row(id).await.2,
        None,
        "the phone number is gone once the link exists"
    );

    let body = json!({"type": "PAYMENT_LINK_EVENT", "data": {"link_id": id, "link_status": "PAID", "link_amount_paid": "55.07",
                      "order": {"order_id": "cf_1"}}})
    .to_string();
    let sig = BASE64_STANDARD.encode(mac(
        "secret-of-CASHFREE_SECRET_KEY",
        &format!("1617695238078{body}"),
    ));
    let at = "/api/v1/webhooks/cashfree";
    let sign = ("x-webhook-signature", sig.as_str());
    let (s, _) = w
        .send(at, &[sign, ("x-webhook-timestamp", "1617695238079")], &body)
        .await;
    assert_eq!(s, 401, "the timestamp is signed too");
    let (s, _) = w
        .send(at, &[sign, ("x-webhook-timestamp", "1617695238078")], &body)
        .await;
    assert_eq!((s, w.row(id).await.0.as_str()), (204, "paid"));
}

#[tokio::test]
async fn the_passed_over_provider_can_not_close_the_payment() {
    let w = World::new(&["RAZORPAY", "CASHFREE"]).await;
    let id = w.make(500, Some("9876543210")).await;
    // Before any link is known here, and after the other provider took over.
    w.razorpay_says("cancelled", "e1", id, 0).await;
    assert_eq!(w.row(id).await.0, "preparing");
    w.link("cashfree").await;
    for (n, what) in ["cancelled", "expired"].iter().enumerate() {
        assert_eq!(w.razorpay_says(what, &format!("x{n}"), id, 0).await, 204);
        assert_eq!(w.row(id).await.0, "waiting", "{what}");
    }
    w.razorpay("e2", id, 500).await;
    assert_eq!(w.row(id).await.0, "review", "money on it is never ignored");
}

#[tokio::test]
async fn no_link_is_made_while_the_module_is_off() {
    let w = World::new(&["RAZORPAY"]).await;
    let out = w.make(500, None).await;
    w.link("razorpay").await;
    w.make(500, None).await;
    sqlx::query("INSERT INTO workspace_modules_off (workspace_id, module) VALUES ($1, 'payments')")
        .bind(w.ws)
        .execute(&w.pool)
        .await
        .unwrap();
    let due = w.due().await;
    assert_eq!(due.len(), 1);
    assert_eq!(due[0]["id"], json!(out), "a link that is out is watched");
}

#[tokio::test]
async fn a_lost_lease_and_a_silent_provider_are_handled() {
    let w = World::new(&["RAZORPAY"]).await;
    let id = w.make(500, None).await;
    let first = w.due().await.remove(0);
    assert!(w.due().await.is_empty(), "one worker at a time");
    let busy = w.post(&format!("/payments/{id}/cancel"), json!({})).await;
    assert_eq!(busy.0, 409, "its link is being made");
    sqlx::query("UPDATE payments SET lease_until = now() - interval '1 second'")
        .execute(&w.pool)
        .await
        .unwrap();
    let second = w.due().await.remove(0);
    let silent = json!({"outcome": "unavailable", "message": "no answer"});
    assert_eq!(w.report(&first, silent.clone()).await, 409);
    let bad = json!({"outcome": "link", "provider": "razorpay", "link_id": "x", "url": "javascript:alert(1)", "note": null});
    assert_eq!(w.report(&second, bad).await, 422);
    assert_eq!(w.report(&second, silent.clone()).await, 204);
    for _ in 0..5 {
        assert_eq!(w.row(id).await.0, "preparing");
        let i = w.due().await.remove(0);
        w.report(&i, silent.clone()).await;
    }
    assert_eq!(w.row(id).await.0, "failed");

    // An emergency stop makes no new link, but a link that is out is still watched.
    let out = w.make(500, None).await;
    w.link("razorpay").await;
    w.make(500, None).await;
    sqlx::query(
        "INSERT INTO workspace_controls (workspace_id, emergency_stop) VALUES ($1, true)
         ON CONFLICT (workspace_id) DO UPDATE SET emergency_stop = true",
    )
    .bind(w.ws)
    .execute(&w.pool)
    .await
    .unwrap();
    let due = w.due().await;
    assert_eq!(due.len(), 1);
    assert_eq!(due[0]["id"], json!(out));
}
