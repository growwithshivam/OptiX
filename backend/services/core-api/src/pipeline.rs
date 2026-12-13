//! Pure job state machine and stage definitions. No I/O.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum JobStatus {
    Draft,
    Research,
    Script,
    Storyboard,
    Assets,
    Render,
    Qc,
    AwaitingApproval,
    Approved,
    Scheduled,
    Published,
    Failed,
    Cancelled,
    RevisionRequired,
    PublishUnknown,
}

impl JobStatus {
    pub const ALL: [JobStatus; 15] = [
        JobStatus::Draft,
        JobStatus::Research,
        JobStatus::Script,
        JobStatus::Storyboard,
        JobStatus::Assets,
        JobStatus::Render,
        JobStatus::Qc,
        JobStatus::AwaitingApproval,
        JobStatus::Approved,
        JobStatus::Scheduled,
        JobStatus::Published,
        JobStatus::Failed,
        JobStatus::Cancelled,
        JobStatus::RevisionRequired,
        JobStatus::PublishUnknown,
    ];

    pub fn as_str(self) -> &'static str {
        use JobStatus::*;
        match self {
            Draft => "DRAFT",
            Research => "RESEARCH",
            Script => "SCRIPT",
            Storyboard => "STORYBOARD",
            Assets => "ASSETS",
            Render => "RENDER",
            Qc => "QC",
            AwaitingApproval => "AWAITING_APPROVAL",
            Approved => "APPROVED",
            Scheduled => "SCHEDULED",
            Published => "PUBLISHED",
            Failed => "FAILED",
            Cancelled => "CANCELLED",
            RevisionRequired => "REVISION_REQUIRED",
            PublishUnknown => "PUBLISH_UNKNOWN",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }

    /// Statuses in which pipeline work is in flight.
    pub fn is_processing(self) -> bool {
        STAGES.iter().any(|st| st.job_status == self)
    }

    pub fn is_cancellable(self) -> bool {
        use JobStatus::*;
        self == Draft
            || self.is_processing()
            || matches!(
                self,
                AwaitingApproval | Approved | Scheduled | RevisionRequired | Failed
            )
    }
}

/// Legal transitions. Rust core is the only writer of job status.
pub fn can_transition(from: JobStatus, to: JobStatus) -> bool {
    use JobStatus::*;
    if from == to {
        return false;
    }
    if to == Cancelled {
        return from.is_cancellable();
    }
    if to == Failed {
        return from.is_processing();
    }
    // Forward through pipeline stages.
    if let Some(i) = STAGES.iter().position(|s| s.job_status == from) {
        return match STAGES.get(i + 1) {
            Some(next) => to == next.job_status,
            None => to == AwaitingApproval,
        };
    }
    match (from, to) {
        (Draft, Research) => true,
        // Retry resumes the stage that failed.
        (Failed, s) if s.is_processing() => true,
        (AwaitingApproval, Approved) | (AwaitingApproval, RevisionRequired) => true,
        (RevisionRequired, s) if s.is_processing() => true,
        (Approved, Scheduled) | (Approved, RevisionRequired) => true,
        (Scheduled, Published) | (Scheduled, PublishUnknown) => true,
        (PublishUnknown, Published) | (PublishUnknown, Scheduled) => true,
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Capability {
    Ai,
    Media,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::Ai => "ai",
            Capability::Media => "media",
        }
    }
}

#[derive(Debug)]
pub struct Stage {
    pub name: &'static str,
    pub capability: Capability,
    pub job_status: JobStatus,
}

pub const STAGES: [Stage; 6] = [
    Stage {
        name: "research",
        capability: Capability::Ai,
        job_status: JobStatus::Research,
    },
    Stage {
        name: "script",
        capability: Capability::Ai,
        job_status: JobStatus::Script,
    },
    Stage {
        name: "storyboard",
        capability: Capability::Ai,
        job_status: JobStatus::Storyboard,
    },
    Stage {
        name: "assets",
        capability: Capability::Media,
        job_status: JobStatus::Assets,
    },
    Stage {
        name: "render",
        capability: Capability::Media,
        job_status: JobStatus::Render,
    },
    Stage {
        name: "qc",
        capability: Capability::Media,
        job_status: JobStatus::Qc,
    },
];

pub fn stage(name: &str) -> Option<&'static Stage> {
    STAGES.iter().find(|s| s.name == name)
}

pub fn next_stage(name: &str) -> Option<&'static Stage> {
    let i = STAGES.iter().position(|s| s.name == name)?;
    STAGES.get(i + 1)
}

pub fn stage_index(name: &str) -> Option<usize> {
    STAGES.iter().position(|s| s.name == name)
}

/// Exponential backoff with full jitter, capped. `attempt` is 1-based.
pub fn backoff_seconds(attempt: i32, jitter: f64) -> f64 {
    let base = 2.0_f64;
    let cap = 300.0_f64;
    let exp = (base.powi(attempt.clamp(1, 16) - 1)).min(cap);
    let j = jitter.clamp(0.0, 1.0);
    // Never zero so a hot loop is impossible.
    (exp * (0.5 + 0.5 * j)).max(0.5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use JobStatus::*;

    #[test]
    fn status_strings_roundtrip() {
        for s in JobStatus::ALL {
            assert_eq!(JobStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(JobStatus::parse("nope"), None);
    }

    #[test]
    fn happy_path_is_legal() {
        let path = [
            Draft,
            Research,
            Script,
            Storyboard,
            Assets,
            Render,
            Qc,
            AwaitingApproval,
            Approved,
            Scheduled,
            Published,
        ];
        for w in path.windows(2) {
            assert!(can_transition(w[0], w[1]), "{:?} -> {:?}", w[0], w[1]);
        }
    }

    #[test]
    fn skipping_stages_is_illegal() {
        assert!(!can_transition(Research, Storyboard));
        assert!(!can_transition(Draft, AwaitingApproval));
        assert!(!can_transition(Qc, Approved));
        assert!(!can_transition(AwaitingApproval, Published));
        assert!(!can_transition(Research, Research));
    }

    #[test]
    fn terminal_rules() {
        assert!(can_transition(Script, Failed));
        assert!(!can_transition(Approved, Failed));
        assert!(can_transition(Render, Cancelled));
        assert!(!can_transition(Published, Cancelled));
        assert!(!can_transition(Cancelled, Research));
        assert!(can_transition(Failed, Script));
        assert!(!can_transition(Failed, Approved));
    }

    #[test]
    fn publish_unknown_must_reconcile() {
        assert!(can_transition(Scheduled, PublishUnknown));
        assert!(can_transition(PublishUnknown, Published));
        assert!(!can_transition(PublishUnknown, Cancelled));
    }

    #[test]
    fn stage_order() {
        assert_eq!(next_stage("research").unwrap().name, "script");
        assert_eq!(next_stage("render").unwrap().capability, Capability::Media);
        assert_eq!(stage("assets").unwrap().capability, Capability::Media);
        assert!(next_stage("qc").is_none());
        assert!(stage("bogus").is_none());
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert!(backoff_seconds(1, 1.0) <= 1.0);
        assert!(backoff_seconds(3, 1.0) > backoff_seconds(2, 1.0));
        assert!(backoff_seconds(40, 1.0) <= 300.0);
        assert!(backoff_seconds(1, 0.0) >= 0.5);
    }
}
