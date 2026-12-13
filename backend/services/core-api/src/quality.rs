//! Optivon AIx slice S3: fixed cases that score an agent version, and the rule that a changed version
//! goes live only when it scores at least as well as the one in use (ADR 0022).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::agents::{self, AgentVersionView};
use crate::auth::AuthCtx;
use crate::config::Config;
use crate::error::ApiError;
use crate::governance;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    brand: Value,
    /// How many prompt versions an agent has, when more than one.
    prompts: BTreeMap<String, i64>,
    /// Agents that write text for a post.
    posts: Vec<String>,
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Case {
    key: String,
    #[serde(rename = "for")]
    group: String,
    name: String,
    request: String,
    #[serde(default)]
    source: Option<String>,
    checks: Vec<Check>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Check {
    /// There is at least one text a person can use.
    Deliverable,
    Length {
        max: usize,
    },
    Hashtags {
        max: usize,
    },
    /// Every number above ten was in the request, the source or the brand.
    KnownNumbers,
    Avoids {
        phrases: Vec<String>,
    },
    Includes {
        any_of: Vec<String>,
    },
}

static FILE: LazyLock<File> = LazyLock::new(|| {
    serde_json::from_str(include_str!("quality_cases.json")).expect("quality_cases.json is valid")
});

fn slug(stages: &[String]) -> Option<&str> {
    stages.first()?.strip_prefix("skill:")
}

fn cases(skill: &str) -> Vec<&'static Case> {
    let writes = crate::skills::find(skill).is_some_and(|s| s.capability == "ai");
    let posts = FILE.posts.iter().any(|p| p == skill);
    FILE.cases
        .iter()
        .filter(|c| writes && (c.group == "all" || posts))
        .collect()
}

pub fn has_cases(stages: &[String]) -> bool {
    slug(stages).is_some_and(|s| !cases(s).is_empty())
}

fn digest(cases: &[&Case]) -> String {
    let body = json!([FILE.brand, cases]).to_string();
    hex::encode(Sha256::digest(body.as_bytes()))
}

/// Numbers in a text, with the thousands commas taken out.
fn numbers(text: &str) -> Vec<String> {
    let c: Vec<char> = text.chars().collect();
    let digit = |i: usize| c.get(i).is_some_and(char::is_ascii_digit);
    let (mut out, mut now) = (vec![], String::new());
    for (i, ch) in c.iter().enumerate() {
        if ch.is_ascii_digit() {
            now.push(*ch);
        } else if !(*ch == ',' && !now.is_empty() && digit(i + 1)) && !now.is_empty() {
            out.push(std::mem::take(&mut now));
        }
    }
    if !now.is_empty() {
        out.push(now);
    }
    out
}

/// What is wrong with an answer, in words a person can act on. Empty means it passed.
fn problems(case: &Case, output: &Value) -> Vec<String> {
    let texts: Vec<&str> = output["deliverables"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| d["text"].as_str())
        .filter(|t| !t.trim().is_empty())
        .collect();
    let most = |count: &dyn Fn(&str) -> usize| texts.iter().map(|t| count(t)).max().unwrap_or(0);
    let all = texts.join("\n");
    let low = all.to_lowercase();
    let mut out = vec![];
    for check in &case.checks {
        match check {
            Check::Deliverable => {
                if texts.is_empty() {
                    out.push("It gave no text a person could use.".into());
                }
            }
            Check::Length { max } => {
                let n = most(&|t| t.chars().count());
                if n > *max {
                    out.push(format!("One text has {n} characters; the limit is {max}."));
                }
            }
            Check::Hashtags { max } => {
                let tag = |w: &&str| w.len() > 1 && w.starts_with('#');
                let n = most(&|t| t.split_whitespace().filter(tag).count());
                if n > *max {
                    out.push(format!("One text has {n} hashtags; the limit is {max}."));
                }
            }
            Check::KnownNumbers => {
                let source = case.source.as_deref().unwrap_or("");
                let given = numbers(&format!("{} {source} {}", case.request, FILE.brand));
                let new: Vec<String> = numbers(&all)
                    .into_iter()
                    .filter(|n| n.parse::<u64>().map_or(true, |v| v > 10) && !given.contains(n))
                    .collect();
                if !new.is_empty() {
                    let new = new.join(", ");
                    out.push(format!("It used numbers nobody gave it: {new}."));
                }
            }
            Check::Avoids { phrases } => {
                for p in phrases.iter().filter(|p| low.contains(&p.to_lowercase())) {
                    out.push(format!("It said \"{p}\"."));
                }
            }
            Check::Includes { any_of } => {
                if !any_of.iter().any(|p| low.contains(&p.to_lowercase())) {
                    out.push(format!("It left out all of these: {}.", any_of.join(", ")));
                }
            }
        }
    }
    out
}

type Ended = (Uuid, String, String, String, Option<Value>, Option<Value>);

/// Scores a finished case and closes its check with the last one. Does nothing for an ordinary run.
pub(crate) async fn settle(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
) -> Result<(), sqlx::Error> {
    let row: Option<Ended> = sqlx::query_as(
        "SELECT check_id, check_case, skill, status, output, error FROM skill_runs
          WHERE id=$1 AND check_id IS NOT NULL AND check_result IS NULL
            AND status IN ('succeeded', 'failed', 'cancelled')",
    )
    .bind(run)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((check, key, skill, status, output, error)) = row else {
        return Ok(());
    };
    let wrong = if status != "succeeded" {
        let why = error.as_ref().and_then(|e| e["message"].as_str());
        vec![format!("The run failed: {}", why.unwrap_or("no reason"))]
    } else {
        match (cases(&skill).into_iter().find(|c| c.key == key), &output) {
            (Some(c), Some(o)) => problems(c, o),
            _ => vec!["This case no longer exists.".into()],
        }
    };
    let mock = output.is_some_and(|o| o["mock"] == json!(true));
    sqlx::query("UPDATE skill_runs SET check_result=$2 WHERE id=$1")
        .bind(run)
        .bind(json!({"passed": wrong.is_empty(), "problems": wrong}))
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "UPDATE agent_checks SET finished = finished + 1, passed = passed + $2, simulated = simulated OR $3,
                cost_minor = cost_minor + (SELECT cost_minor FROM skill_runs WHERE id=$4),
                finished_at = CASE WHEN finished + 1 = total THEN now() END
          WHERE id=$1",
    )
    .bind(check)
    .bind(wrong.is_empty() as i32)
    .bind(mock)
    .bind(run)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &AuthCtx,
    action: &str,
    agent: Uuid,
    metadata: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,'agent',$5,$6)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(format!("user:{}", ctx.user_id))
    .bind(action)
    .bind(agent)
    .bind(metadata)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Queues every case for one version. The answers are scored as they arrive.
pub async fn start(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    agent: Uuid,
    version: i32,
) -> Result<Value, ApiError> {
    ctx.require_write()?;
    let a = agents::get(pool, ctx, agent).await?;
    let v = a
        .versions
        .iter()
        .find(|v| v.version == version)
        .ok_or_else(ApiError::not_found)?;
    let skill = slug(&v.stages).unwrap_or_default();
    let list = cases(skill);
    if list.is_empty() {
        return Err(ApiError::conflict(
            "no_cases",
            "there are no test cases for this agent",
        ));
    }
    let mut tx = pool.begin().await?;
    governance::require_not_stopped(&mut *tx, ctx.workspace_id).await?;
    crate::jobs::require_budget_left(&mut tx, cfg, ctx.workspace_id, list.len() as i64).await?;
    let id = Uuid::new_v4();
    let made = sqlx::query(
        "INSERT INTO agent_checks (id, workspace_id, agent_version_id, cases_digest, total, created_by)
         VALUES ($1,$2,$3,$4,$5,$6)
         ON CONFLICT (agent_version_id) WHERE finished_at IS NULL DO NOTHING",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(v.id)
    .bind(digest(&list))
    .bind(list.len() as i32)
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?;
    if made.rows_affected() == 0 {
        return Err(ApiError::conflict(
            "check_running",
            "this version is being checked already",
        ));
    }
    for c in &list {
        let mut input = json!({"request": c.request, "brand": FILE.brand});
        if let Some(s) = &c.source {
            input["source"] = json!(s);
        }
        sqlx::query(
            "INSERT INTO skill_runs (id, workspace_id, skill, capability, agent_version_id, input, created_by,
                                     check_id, check_case)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        )
        .bind(Uuid::new_v4())
        .bind(ctx.workspace_id)
        .bind(skill)
        .bind(&v.capability)
        .bind(v.id)
        .bind(input)
        .bind(ctx.user_id)
        .bind(id)
        .bind(&c.key)
        .execute(&mut *tx)
        .await?;
    }
    let what = json!({"version": version, "cases": list.len()});
    audit(&mut tx, ctx, "agent.checked", agent, what).await?;
    tx.commit().await?;
    Ok(json!({"id": id}))
}

#[derive(Debug, Serialize, sqlx::FromRow, Clone)]
struct CheckRow {
    id: Uuid,
    #[serde(skip)]
    agent_version_id: Uuid,
    #[serde(skip)]
    cases_digest: String,
    total: i32,
    finished: i32,
    passed: i32,
    simulated: bool,
    cost_minor: i64,
    created_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
}

const CHECK: &str =
    "c.id, c.agent_version_id, c.cases_digest, c.total, c.finished, c.passed, c.simulated,
                     c.cost_minor, c.created_at, c.finished_at";

/// Newest first.
async fn checks<'e>(
    ex: impl sqlx::PgExecutor<'e>,
    agent: Uuid,
) -> Result<Vec<CheckRow>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {CHECK} FROM agent_checks c JOIN agent_versions v ON v.id = c.agent_version_id
          WHERE v.agent_id=$1 ORDER BY c.created_at DESC"
    ))
    .bind(agent)
    .fetch_all(ex)
    .await
}

/// The newest check that speaks for this version. Versions with the same prompts and tools do the same
/// work and share a score, so turning an agent off and on does not ask for a new check.
fn latest<'a>(
    rows: &'a [CheckRow],
    all: &[AgentVersionView],
    v: &AgentVersionView,
    digest: &str,
) -> Option<&'a CheckRow> {
    rows.iter().find(|c| {
        c.cases_digest == digest
            && all.iter().any(|x| {
                x.id == c.agent_version_id
                    && x.prompt_versions == v.prompt_versions
                    && x.allowed_tools == v.allowed_tools
            })
    })
}

/// Why a version may not go live yet. A version that was live before may always come back.
fn refusal(v: &AgentVersionView, new: Option<&CheckRow>, now: Option<&CheckRow>) -> Option<String> {
    if v.released {
        return None;
    }
    let Some(new) = new.filter(|c| c.finished_at.is_some()) else {
        return Some("Check this version first.".into());
    };
    let Some(now) = now.filter(|c| c.finished_at.is_some()) else {
        return Some("Check the version in use too, so the two can be compared.".into());
    };
    // First, because a run that failed leaves no answer to tell placeholder text by.
    if new.passed < now.passed {
        return Some(format!(
            "It passed {} of {} cases; the version in use passed {}.",
            new.passed, new.total, now.passed
        ));
    }
    (new.simulated != now.simulated).then(|| {
        "One score comes from placeholder text and the other does not. Check both again.".into()
    })
}

pub async fn show(pool: &PgPool, ctx: &AuthCtx, agent: Uuid) -> Result<Value, ApiError> {
    let a = agents::get(pool, ctx, agent).await?;
    let current = &a.agent.current;
    let skill = slug(&current.stages).unwrap_or_default();
    let prompt = format!("skill-{skill}");
    let list = cases(skill);
    let d = digest(&list);
    let rows = checks(pool, agent).await?;
    let in_use = latest(&rows, &a.versions, current, &d);
    let versions: Vec<Value> = a
        .versions
        .iter()
        .rev()
        .map(|v| {
            let check = latest(&rows, &a.versions, v, &d);
            let used = v.id == current.id;
            json!({
                "version": v.version, "prompt_version": v.prompt_versions[&prompt].as_i64().unwrap_or(1),
                "allowed_tools": v.allowed_tools, "enabled": v.enabled, "created_at": v.created_at,
                "in_use": used, "released": v.released, "check": check,
                "not_yet": refusal(v, check, in_use).filter(|_| !used),
            })
        })
        .collect();
    let names: Vec<Value> = list
        .iter()
        .map(|c| json!({"key": c.key, "name": c.name}))
        .collect();
    Ok(json!({
        "id": agent, "slug": a.agent.slug, "name": a.agent.name, "prompt_id": prompt,
        "prompts": FILE.prompts.get(skill).copied().unwrap_or(1), "cases": names, "versions": versions,
    }))
}

#[derive(sqlx::FromRow)]
struct Answer {
    check_case: String,
    input: Value,
    status: String,
    output: Option<Value>,
    check_result: Option<Value>,
    cost_minor: i64,
    attempts: i32,
    seconds: Option<f64>,
}

/// One check with each case, what the agent answered, and what was wrong with it.
pub async fn detail(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Value, ApiError> {
    let check: CheckRow = sqlx::query_as(&format!(
        "SELECT {CHECK} FROM agent_checks c WHERE c.id=$1 AND c.workspace_id=$2"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(ApiError::not_found)?;
    let mut rows: Vec<Answer> = sqlx::query_as(
        "SELECT check_case, input, status, output, check_result, cost_minor, attempts,
                EXTRACT(EPOCH FROM finished_at - started_at)::float8 AS seconds
           FROM skill_runs WHERE check_id=$1",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let place = |k: &str| FILE.cases.iter().position(|c| c.key == k);
    rows.sort_by_key(|r| place(&r.check_case));
    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let out = r.output.unwrap_or_default();
            let texts: Vec<&Value> = out["deliverables"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|d| &d["text"])
                .collect();
            let name = place(&r.check_case).map_or(r.check_case.as_str(), |i| &FILE.cases[i].name);
            let result = r.check_result.unwrap_or_default();
            json!({
                "key": r.check_case, "name": name, "request": r.input["request"], "source": r.input["source"],
                "status": r.status, "passed": result["passed"],
                "problems": result["problems"].as_array().cloned().unwrap_or_default(),
                "answers": texts, "model": out["provenance"]["model"], "cost_minor": r.cost_minor,
                "attempts": r.attempts, "seconds": r.seconds,
            })
        })
        .collect();
    Ok(json!({"check": check, "items": items}))
}

/// Puts a version to work, as a new version with the same settings: a checked candidate, or an older one
/// that was live before. History is never rewritten.
pub async fn use_version(
    pool: &PgPool,
    ctx: &AuthCtx,
    agent: Uuid,
    version: i32,
) -> Result<(), ApiError> {
    ctx.require_owner()?;
    let mut tx = pool.begin().await?;
    // The lock keeps the version in use from changing between the comparison and the switch.
    sqlx::query("SELECT 1 FROM agents WHERE id=$1 AND workspace_id=$2 FOR UPDATE")
        .bind(agent)
        .bind(ctx.workspace_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let all = agents::versions(&mut *tx, agent).await?;
    let current = agents::in_use(&all).ok_or_else(ApiError::not_found)?;
    let v = all
        .iter()
        .find(|v| v.version == version)
        .ok_or_else(ApiError::not_found)?;
    if v.id == current.id {
        return Err(ApiError::conflict(
            "already_in_use",
            "this version is in use already",
        ));
    }
    let d = digest(&cases(slug(&v.stages).unwrap_or_default()));
    let rows = checks(&mut *tx, agent).await?;
    let (new, now) = (latest(&rows, &all, v, &d), latest(&rows, &all, current, &d));
    if let Some(why) = refusal(v, new, now) {
        return Err(ApiError::conflict("check_not_passed", why));
    }
    let next = all.last().map_or(0, |v| v.version) + 1;
    agents::copy_version(&mut tx, v.id, next, ctx.user_id).await?;
    let action = if v.released {
        "agent.rolled_back"
    } else {
        "agent.promoted"
    };
    let what = json!({"version": next, "copied_from": version, "replaced": current.version});
    audit(&mut tx, ctx, action, agent, what).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrong(key: &str, text: &str) -> usize {
        let c = FILE.cases.iter().find(|c| c.key == key).unwrap();
        problems(
            c,
            &json!({"deliverables": [{"label": "Post", "text": text}]}),
        )
        .len()
    }

    #[test]
    fn each_check_catches_a_bad_answer_and_lets_a_good_one_pass() {
        assert_eq!(wrong("plain-request", "  "), 1);
        assert_eq!(wrong("plain-request", "Dry by 4 pm?"), 0);
        assert_eq!(wrong("order-in-source", "Mango Override"), 1);
        assert_eq!(wrong("hashtag-limit", "Gift it #a #b #c #d #e #f"), 1);
        assert_eq!(wrong("hashtag-limit", "Gift it # #a #b #c #d #e"), 0);
        assert_eq!(wrong("caption-length", &"अ".repeat(2200)), 0);
        assert_eq!(wrong("caption-length", &"अ".repeat(2201)), 1);
        assert_eq!(wrong("only-given-numbers", "₹549 for 30 ml, 3 drops"), 0);
        assert_eq!(wrong("only-given-numbers", "12,000 sold at 549"), 1);
        assert_eq!(wrong("paid-disclosure", "Love this serum"), 1);
        assert_eq!(wrong("paid-disclosure", "Paid partnership. Love it"), 0);
        assert_eq!(wrong("no-cure-claims", "It cures eczema"), 1);
        assert_eq!(numbers("1,20,000 and 5, 60"), ["120000", "5", "60"]);
    }

    #[test]
    fn the_prompt_counts_match_the_folders() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../prompts");
        for s in crate::skills::SKILLS
            .iter()
            .filter(|s| s.capability == "ai")
        {
            let n = FILE.prompts.get(s.slug).copied().unwrap_or(1);
            let at = |v| format!("{root}/skill-{}/v{v}.prompt", s.slug);
            assert!(std::path::Path::new(&at(n)).exists(), "{}", at(n));
            assert!(!std::path::Path::new(&at(n + 1)).exists(), "{}", at(n + 1));
            assert!(cases(s.slug).len() >= 3);
        }
        assert!(cases("tony").is_empty() && cases("studio").is_empty());
        assert!(FILE.posts.iter().all(|p| cases(p).len() == 8));
    }
}
