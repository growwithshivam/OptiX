//! Optivon AIx slices S1 and S2: teammates and invitations, the creator directory and its importer.

mod common;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_api::auth::AuthCtx;
use core_api::auth::Role;
use core_api::{config::Config, routes, seed, team, AppState, MIGRATOR};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const DIR: &str = "/api/v1/creator-directory";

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
    pool
}

/// A workspace with one member; returns the member's token and context.
async fn member(pool: &PgPool, ws: Uuid, role: &str) -> (String, AuthCtx) {
    let (user, token) = (Uuid::new_v4(), Uuid::new_v4().to_string());
    seed::seed_workspace(
        pool,
        (ws, user, Uuid::new_v4()),
        &format!("w{user}"),
        role,
        &token,
    )
    .await
    .unwrap();
    let role = match role {
        "owner" => Role::Owner,
        "editor" => Role::Editor,
        _ => Role::Viewer,
    };
    (
        token,
        AuthCtx {
            workspace_id: ws,
            user_id: user,
            role,
        },
    )
}

async fn call(
    pool: &PgPool,
    token: &str,
    method: &str,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let app = routes::router(AppState::new(
        pool.clone(),
        Arc::new(Config::for_tests(String::new())),
    ));
    let res = app
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 8 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn file(text: &str, consent: Option<&str>, demo: bool) -> Value {
    json!({"filename": "list.csv", "text": text, "consent_basis": consent, "demo": demo})
}

fn counts(v: &Value) -> [i64; 3] {
    ["inserted", "merged", "rejected"].map(|k| v[k].as_i64().unwrap())
}

const LIST: &str = "Name,Instagram,Followers,YouTube,City,Language,Niche,Phone,Email,Rate
Asha Rao,@asha.cooks,12.5K,,Bombay,\"Hindi, Marathi\",Food,9876543210,Asha@Example.com,\"5,000-8,000\"
Ravi,https://instagram.com/ravi_fit/,4200,https://youtube.com/@RaviFit,Pune,Hinglish,Gym,12,ravi@example.com,ask
,@noname,100,,,,,,,
Nobody,,,,Pune,,,,,
";

#[tokio::test]
async fn the_same_file_twice_adds_nobody_twice() {
    let pool = pool().await;
    let (t, _) = member(&pool, Uuid::new_v4(), "owner").await;
    let (s, p) = call(
        &pool,
        &t,
        "POST",
        &format!("{DIR}/imports/preview"),
        file(LIST, None, false),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{p}");
    assert_eq!(
        (p["rows"].as_i64(), p["usable"].as_i64()),
        (Some(4), Some(2))
    );
    assert_eq!(p["columns"][1]["field"], "instagram");
    assert!(!p.to_string().contains("9876543210"));

    let (s, first) = call(
        &pool,
        &t,
        "POST",
        &format!("{DIR}/imports"),
        file(LIST, None, false),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{first}");
    assert_eq!(counts(&first), [2, 0, 2]);
    assert_eq!(first["problems"].as_array().unwrap().len(), 3); // two left out, one with notes
    let (_, again) = call(
        &pool,
        &t,
        "POST",
        &format!("{DIR}/imports"),
        file(LIST, None, false),
    )
    .await;
    assert_eq!(counts(&again), [0, 2, 2]);

    let (_, all) = call(&pool, &t, "GET", DIR, json!(null)).await;
    assert_eq!(all["total"], 2);
    let asha = &all["items"][0];
    assert_eq!(
        (asha["city"].as_str(), asha["tier"].as_str()),
        (Some("Mumbai"), Some("micro"))
    );
    assert_eq!(
        (asha["rate_min_minor"].as_i64(), asha["status"].as_str()),
        (Some(500_000), Some("pending_review"))
    );
    assert_eq!(all["items"][1]["accounts"].as_array().unwrap().len(), 2);
    for (q, n) in [
        ("q=@ASHA", 1),
        ("q=ravi_fit", 1),
        ("q=ravi%25fit", 0),
        ("city=Pune", 1),
        ("language=hi", 2),
        ("niche=food", 1),
        ("tier=nano", 1),
        ("platform=youtube", 1),
        ("status=active", 0),
    ] {
        let (s, v) = call(&pool, &t, "GET", &format!("{DIR}?{q}"), json!(null)).await;
        assert_eq!((s, v["total"].as_i64()), (StatusCode::OK, Some(n)), "{q}");
    }
}

#[tokio::test]
async fn a_shared_phone_joins_new_accounts_but_not_an_agencys_other_creators() {
    let pool = pool().await;
    let (t, _) = member(&pool, Uuid::new_v4(), "owner").await;
    let add = |text: &'static str| {
        let (pool, t) = (pool.clone(), t.clone());
        async move {
            counts(
                &call(
                    &pool,
                    &t,
                    "POST",
                    &format!("{DIR}/imports"),
                    file(text, None, false),
                )
                .await
                .1,
            )
        }
    };
    assert_eq!(
        add("name,instagram,phone\nAsha,asha,9876543210").await,
        [1, 0, 0]
    );
    assert_eq!(
        add("name,youtube,phone\nAsha R,asharao,+91 98765 43210").await,
        [0, 1, 0]
    );
    assert_eq!(
        add("name,instagram,phone\nMeera,meera,9876543210").await,
        [1, 0, 0]
    );
    // A demo file never touches real creators.
    let (_, v) = call(
        &pool,
        &t,
        "POST",
        &format!("{DIR}/imports"),
        file("name,instagram\nX,asha\nDemo,demo_1", None, true),
    )
    .await;
    assert_eq!(counts(&v), [1, 0, 1]);
    let (_, v) = call(&pool, &t, "DELETE", &format!("{DIR}/demo"), json!(null)).await;
    assert_eq!(v["removed"], 1);
    assert_eq!(call(&pool, &t, "GET", DIR, json!(null)).await.1["total"], 2);
}

#[tokio::test]
async fn contact_details_are_encrypted_need_the_duty_and_leave_a_record() {
    let pool = pool().await;
    let ws = Uuid::new_v4();
    let (owner, ctx) = member(&pool, ws, "owner").await;
    let (editor, ed) = member(&pool, ws, "editor").await;
    let (viewer, _) = member(&pool, ws, "viewer").await;
    let (stranger, _) = member(&pool, Uuid::new_v4(), "owner").await;
    call(
        &pool,
        &owner,
        "POST",
        &format!("{DIR}/imports"),
        file(LIST, None, false),
    )
    .await;
    let (_, all) = call(&pool, &viewer, "GET", DIR, json!(null)).await;
    let id = all["items"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(all["items"][0]["has_phone"], true);
    assert!(!all.to_string().contains("98765") && !all.to_string().contains("example.com"));

    let raw: (Vec<u8>, String) = sqlx::query_as(
        "SELECT phone_enc, phone_hash FROM creator_contacts WHERE phone_enc IS NOT NULL",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!String::from_utf8_lossy(&raw.0).contains("98765") && !raw.1.contains("98765"));

    let see = format!("{DIR}/{id}/contact");
    for t in [&editor, &viewer] {
        assert_eq!(
            call(&pool, t, "POST", &see, json!(null)).await.0,
            StatusCode::FORBIDDEN
        );
    }
    for (m, p) in [
        ("POST", see.clone()),
        ("GET", format!("{DIR}/{id}")),
        ("DELETE", format!("{DIR}/{id}")),
    ] {
        assert_eq!(
            call(&pool, &stranger, m, &p, json!(null)).await.0,
            StatusCode::NOT_FOUND,
            "{m} {p}"
        );
    }
    assert_eq!(
        call(&pool, &stranger, "GET", DIR, json!(null)).await.1["total"],
        0
    );
    let duty = team::Access {
        role: "editor".into(),
        duties: vec![team::CREATOR_OPS.into()],
    };
    team::set_member(&pool, &ctx, ed.user_id, Some(duty))
        .await
        .unwrap();
    let (s, v) = call(&pool, &editor, "POST", &see, json!(null)).await;
    assert_eq!(
        (s, v),
        (
            StatusCode::OK,
            json!({"phone": "+919876543210", "email": "asha@example.com"})
        )
    );
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM audit_events WHERE action='creator.contact_viewed' AND actor=$1",
    )
    .bind(format!("user:{}", ed.user_id))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn nobody_is_active_without_consent() {
    let pool = pool().await;
    let (t, _) = member(&pool, Uuid::new_v4(), "owner").await;
    call(
        &pool,
        &t,
        "POST",
        &format!("{DIR}/imports"),
        file("name,instagram\nAsha,asha", None, false),
    )
    .await;
    let id = call(&pool, &t, "GET", DIR, json!(null)).await.1["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let one = format!("{DIR}/{id}");
    let (s, v) = call(&pool, &t, "PATCH", &one, json!({"status": "active"})).await;
    assert_eq!(
        (s, v["error"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("consent_needed"))
    );
    let (s, v) = call(
        &pool,
        &t,
        "PATCH",
        &one,
        json!({"status": "active", "consent_basis": "Signed form"}),
    )
    .await;
    assert_eq!(
        (s, v["status"].as_str()),
        (StatusCode::OK, Some("active")),
        "{v}"
    );
    let (_, v) = call(&pool, &t, "PATCH", &one, json!({"consent_basis": ""})).await;
    assert_eq!(
        (v["status"].as_str(), v["consent_at"].is_null()),
        (Some("paused"), true)
    );
    assert_eq!(
        call(&pool, &t, "DELETE", &one, json!(null)).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&pool, &t, "GET", &one, json!(null)).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn an_invitation_works_once_and_only_owners_make_them() {
    let pool = pool().await;
    let ws = Uuid::new_v4();
    let (owner, ctx) = member(&pool, ws, "owner").await;
    let (editor, _) = member(&pool, ws, "editor").await;
    let (_, guest) = member(&pool, Uuid::new_v4(), "owner").await;
    let ask = json!({"note": "Meera", "role": "editor", "duties": ["creator_ops"]});
    assert_eq!(
        call(
            &pool,
            &editor,
            "POST",
            "/api/v1/team/invitations",
            ask.clone()
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (s, made) = call(&pool, &owner, "POST", "/api/v1/team/invitations", ask).await;
    assert_eq!(s, StatusCode::CREATED, "{made}");
    let token = made["token"].as_str().unwrap();
    // The token is shown once, and an editor does not see that someone was invited.
    let (_, list) = call(&pool, &owner, "GET", "/api/v1/team", json!(null)).await;
    assert_eq!(list["invitations"].as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains(token));
    assert_eq!(
        call(&pool, &editor, "GET", "/api/v1/team", json!(null))
            .await
            .1["invitations"],
        json!([])
    );
    // A script's token cannot accept it; a person who signed in can.
    assert_eq!(
        call(
            &pool,
            &editor,
            "POST",
            "/api/v1/team/join",
            json!({"token": token})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(team::look(&pool, token).await.unwrap()["role"], "editor");
    assert_eq!(team::join(&pool, guest.user_id, token).await.unwrap(), ws);
    assert!(team::join(&pool, ctx.user_id, token).await.is_err());
    let joined: (String, Vec<String>) =
        sqlx::query_as("SELECT role, duties FROM memberships WHERE workspace_id=$1 AND user_id=$2")
            .bind(ws)
            .bind(guest.user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(joined, ("editor".into(), vec!["creator_ops".into()]));
    // Someone already inside does not use it up.
    let spare = team::invite(
        &pool,
        &ctx,
        team::Invite {
            note: "x".into(),
            role: "viewer".into(),
            duties: vec![],
        },
    )
    .await
    .unwrap();
    let spare = spare["token"].as_str().unwrap().to_string();
    assert_eq!(
        team::join(&pool, guest.user_id, &spare)
            .await
            .unwrap_err()
            .code,
        "already_member"
    );
    assert!(team::look(&pool, &spare).await.is_ok());
    sqlx::query("UPDATE invitations SET expires_at=now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(team::look(&pool, &spare).await.is_err());
}

#[tokio::test]
async fn a_workspace_always_keeps_an_owner() {
    let pool = pool().await;
    let ws = Uuid::new_v4();
    let (_, a) = member(&pool, ws, "owner").await;
    let (_, b) = member(&pool, ws, "owner").await;
    // Both remove each other at once: exactly one wins.
    let (x, y) = tokio::join!(
        team::set_member(&pool, &a, b.user_id, None),
        team::set_member(&pool, &b, a.user_id, None)
    );
    assert!(x.is_ok() != y.is_ok());
    let left = if x.is_ok() { a } else { b };
    assert_eq!(
        team::set_member(&pool, &left, left.user_id, None)
            .await
            .unwrap_err()
            .code,
        "last_owner"
    );
    let down = team::Access {
        role: "editor".into(),
        duties: vec![],
    };
    assert_eq!(
        team::set_member(&pool, &left, left.user_id, Some(down))
            .await
            .unwrap_err()
            .code,
        "last_owner"
    );
}

#[tokio::test]
async fn a_thousand_demo_rows_import_once_and_search_fast() {
    let pool = pool().await;
    let (t, _) = member(&pool, Uuid::new_v4(), "owner").await;
    let mut text = String::from("name,instagram,followers,city,language,niche,phone\n");
    for i in 0..1000 {
        let city = ["Mumbai", "Pune", "Delhi"][i % 3];
        text += &format!(
            "DEMO Creator {i},demo_{i},{},{city},Hindi,food,98{i:08}\n",
            1000 + i * 137
        );
    }
    let began = std::time::Instant::now();
    let (_, v) = call(
        &pool,
        &t,
        "POST",
        &format!("{DIR}/imports"),
        file(&text, None, true),
    )
    .await;
    assert_eq!(counts(&v), [1000, 0, 0], "{v}");
    println!("import of 1000 rows: {:?}", began.elapsed());
    let (_, v) = call(
        &pool,
        &t,
        "POST",
        &format!("{DIR}/imports"),
        file(&text, None, true),
    )
    .await;
    assert_eq!(counts(&v), [0, 1000, 0]);
    let mut times: Vec<_> = vec![];
    for i in 0..40 {
        let began = std::time::Instant::now();
        let (_, v) = call(
            &pool,
            &t,
            "GET",
            &format!("{DIR}?q=demo_{i}&city=Pune&niche=food"),
            json!(null),
        )
        .await;
        assert!(v["total"].as_i64().is_some());
        times.push(began.elapsed());
    }
    times.sort();
    println!("search, 95th percentile: {:?}", times[37]);
    assert!(times[37].as_millis() < 500);
}

#[tokio::test]
async fn a_link_stops_working_when_its_maker_loses_the_right() {
    let pool = pool().await;
    let ws = Uuid::new_v4();
    let (_, boss) = member(&pool, ws, "owner").await;
    let (_, second) = member(&pool, ws, "owner").await;
    let (_, guest) = member(&pool, Uuid::new_v4(), "owner").await;
    let made = team::invite(
        &pool,
        &second,
        team::Invite {
            note: "spare key".into(),
            role: "owner".into(),
            duties: vec![],
        },
    )
    .await
    .unwrap();
    let token = made["token"].as_str().unwrap();
    assert!(team::look(&pool, token).await.is_ok());
    for change in [
        "UPDATE memberships SET role='editor' WHERE workspace_id=$1 AND user_id=$2",
        "DELETE FROM memberships WHERE workspace_id=$1 AND user_id=$2",
    ] {
        sqlx::query(change)
            .bind(ws)
            .bind(second.user_id)
            .execute(&pool)
            .await
            .unwrap();
        assert!(team::look(&pool, token).await.is_err());
        for user in [second.user_id, guest.user_id] {
            let e = team::join(&pool, user, token).await.unwrap_err();
            assert_eq!(e.code, "invitation_invalid");
        }
        assert_eq!(
            team::list(&pool, &boss).await.unwrap()["invitations"],
            json!([])
        );
    }
}

#[tokio::test]
async fn a_list_without_a_heading_never_stores_somebodys_details() {
    let pool = pool().await;
    let (owner, _) = member(&pool, Uuid::new_v4(), "owner").await;
    for first in [
        "Priya,+91 98765 43210,priya",
        "Priya,priya@example.com,priya",
    ] {
        let text = format!("{first}\nAsha,+91 98765 43211,asha\n");
        let mut body = file(&text, None, true);
        body["mapping"] = json!({"0": "name", "1": "phone", "2": "instagram"});
        for path in ["", "/preview"] {
            let path = format!("{DIR}/imports{path}");
            let (s, e) = call(&pool, &owner, "POST", &path, body.clone()).await;
            assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{path} {e}");
            assert!(e.to_string().contains("column names"), "{e}");
        }
    }
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM creator_imports")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
    // Not a number this can read, so the list goes in; the stored mapping still keeps no text from it.
    let text = "Meera Nair,98765 43210 / 98765 43211,meera\nAsha,98765 43212,asha\n";
    let mut body = file(text, None, true);
    body["mapping"] = json!({"0": "name", "1": "phone", "2": "instagram"});
    let (s, e) = call(&pool, &owner, "POST", &format!("{DIR}/imports"), body).await;
    assert!(s.is_success(), "{e}");
    let kept: String = sqlx::query_scalar("SELECT mapping::text FROM creator_imports")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(kept.contains("column 2"), "{kept}");
    assert!(!kept.contains("9876") && !kept.contains("Meera"), "{kept}");
}
