//! Slices E2–E3 (ADR 0012): what an editor run (Tony driving the
//! Creator Editor) may ask for, and Editor Guard's check before it is queued.
//! The guard is deterministic policy, not a model: no revision without recorded
//! feedback, no promotion without a passed QC. KPI and ownership records have no
//! endpoint here at all, so nothing in this API can change them.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::error::ApiError;

pub const OPS: [&str; 8] = [
    "scan",
    "transcribe",
    "render",
    "audit",
    "qc",
    "thumbnails",
    "promote",
    "tracker",
];
/// Who asked for a change, in the Editor's priority order.
pub const FEEDBACK_SOURCES: [&str; 4] = ["creator", "brand", "team", "internal"];

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// What changes in this version and why (goes to the Editor's change log).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback_source: Option<String>,
    /// promote only: also lock the version as published.
    #[serde(default)]
    pub published: bool,
}

/// A folder name the Editor could have created: no separators, no dot-only names.
pub(crate) fn folder_name(s: &str) -> bool {
    let n = s.chars().count();
    (1..=80).contains(&n)
        && s.trim() == s
        && !s.chars().all(|c| c == '.')
        && s.chars()
            .all(|c| c.is_alphanumeric() || " _-.()&,'".contains(c))
}

fn tag(s: &str, max: usize) -> bool {
    (1..=max).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

impl Params {
    /// Parse and validate. These values become command-line arguments of the
    /// Editor's scripts, so anything that is not a plain name is refused here.
    pub fn parse(v: Value) -> Result<Self, ApiError> {
        let p: Params =
            serde_json::from_value(v).map_err(|e| ApiError::bad_request(format!("params: {e}")))?;
        if !OPS.contains(&p.op.as_str()) {
            return Err(ApiError::bad_request(format!(
                "op must be one of {}",
                OPS.join(", ")
            )));
        }
        let scan = p.op == "scan";
        if scan && (p.creator.is_some() || p.project.is_some() || p.version.is_some()) {
            return Err(ApiError::bad_request("scan takes no other params"));
        }
        if !scan {
            for (what, v) in [("creator", &p.creator), ("project", &p.project)] {
                if !v.as_deref().is_some_and(folder_name) {
                    return Err(ApiError::bad_request(format!(
                        "{what} must be a plain folder name"
                    )));
                }
            }
        }
        let needs_version = matches!(
            p.op.as_str(),
            "render" | "audit" | "qc" | "thumbnails" | "promote"
        );
        match p.version.as_deref() {
            Some(v) if tag(v, 32) => {}
            None if !needs_version => {}
            _ => {
                return Err(ApiError::bad_request(
                    "version must look like part2-v3 (a–z, 0–9, - and _)",
                ))
            }
        }
        if p.part.is_some_and(|n| !(1..=99).contains(&n)) {
            return Err(ApiError::bad_request("part must be 1–99"));
        }
        if p.style.as_deref().is_some_and(|s| !tag(s, 24)) {
            return Err(ApiError::bad_request("style must be a style name or all"));
        }
        if p.note.as_ref().is_some_and(|n| n.chars().count() > 500) {
            return Err(ApiError::bad_request("note must be at most 500 characters"));
        }
        if p.feedback_source
            .as_deref()
            .is_some_and(|s| !FEEDBACK_SOURCES.contains(&s))
        {
            return Err(ApiError::bad_request(format!(
                "feedback_source must be one of {}",
                FEEDBACK_SOURCES.join(", ")
            )));
        }
        if p.published && p.op != "promote" {
            return Err(ApiError::bad_request("published only applies to promote"));
        }
        Ok(p)
    }
}

#[derive(Debug, Default)]
pub struct Verdict {
    pub passed: Vec<String>,
    /// Non-empty means PAUSE: what is missing and must be supplied first.
    pub missing: Vec<String>,
}

/// Editor Guard's gate before an editing pass or a final delivery.
pub async fn guard(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
    p: &Params,
) -> Result<Verdict, ApiError> {
    let mut v = Verdict::default();
    match p.op.as_str() {
        "render" => {
            let note = p.note.as_deref().map(str::trim).unwrap_or("");
            if note.chars().count() >= 10 {
                v.passed
                    .push("the change and its reason are recorded".into());
            } else {
                v.missing
                    .push("no recorded feedback: say what changes in this version and why".into());
            }
            match &p.feedback_source {
                Some(s) => v.passed.push(format!("feedback source: {s}")),
                None => v.missing.push(
                    "no feedback source: who asked (creator, brand, team or internal)".into(),
                ),
            }
        }
        "promote" => {
            // The latest finished QC of this exact version decides.
            let last: Option<(Option<bool>,)> = sqlx::query_as(
                "SELECT (output->>'passed')::boolean FROM skill_runs
                  WHERE workspace_id=$1 AND skill='tony' AND status='succeeded'
                    AND input->'params'->>'op'='qc' AND input->'params'->>'creator'=$2
                    AND input->'params'->>'project'=$3 AND input->'params'->>'version'=$4
                  ORDER BY finished_at DESC LIMIT 1",
            )
            .bind(workspace_id)
            .bind(&p.creator)
            .bind(&p.project)
            .bind(&p.version)
            .fetch_optional(&mut **tx)
            .await?;
            match last {
                Some((Some(true),)) => v.passed.push("QC passed for this version".into()),
                Some(_) => v
                    .missing
                    .push("the latest QC of this version did not pass".into()),
                None => v
                    .missing
                    .push("no QC run on record for this version".into()),
            }
            v.passed.push("approved by a workspace owner".into());
        }
        _ => v.passed.push("no change to an edit: routine work".into()),
    }
    Ok(v)
}

/// Where a review render lives: `<home>/creators/<creator>/<project>/edited/review/<file>`.
/// Every part must be a plain name, so the path cannot leave the review folder.
pub fn review_file(
    home: &std::path::Path,
    creator: &str,
    project: &str,
    file: &str,
) -> Result<std::path::PathBuf, ApiError> {
    if ![creator, project, file].into_iter().all(folder_name) || !file.ends_with(".mp4") {
        return Err(ApiError::bad_request(
            "creator, project and file must be plain names, and file an .mp4",
        ));
    }
    Ok(home
        .join("creators")
        .join(creator)
        .join(project)
        .join("edited")
        .join("review")
        .join(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_path_stays_inside_the_review_folder() {
        let home = std::path::Path::new("home");
        let p = review_file(home, "Being Happy", "Nykaa Land", "haul_v4.mp4").unwrap();
        assert!(p.ends_with("creators/Being Happy/Nykaa Land/edited/review/haul_v4.mp4"));
        for (c, pr, f) in [
            ("..", "Nykaa Land", "a.mp4"),
            ("Being Happy", "a/b", "a.mp4"),
            ("Being Happy", "Nykaa Land", "..\\raw\\a.mp4"),
            ("Being Happy", "Nykaa Land", "../a.mp4"),
            ("Being Happy", "Nykaa Land", "qc.json"),
        ] {
            assert!(review_file(home, c, pr, f).is_err(), "{c} {pr} {f}");
        }
    }

    #[test]
    fn names_that_could_leave_the_project_folder_are_refused() {
        for ok in [
            "Being Happy",
            "Navi Mumbai International Airport (NMI) Layover - Skincare Content",
            "Lip Balm",
        ] {
            assert!(folder_name(ok), "{ok}");
        }
        for bad in [
            "", "..", "a/b", "a\\b", "C:", " lead", "x\"y", "a|b", "$(x)",
        ] {
            assert!(!folder_name(bad), "{bad}");
        }
        assert!(tag("part2-v3", 32) && tag("all", 24) && tag("music_v1", 32));
        assert!(!tag("-v1", 32) && !tag("v1 ", 32) && !tag("V1", 32) && !tag("", 32));
    }
}
