use std::env;

#[derive(Clone)] // not Debug: it holds every key
pub struct Config {
    pub database_url: String,
    pub bind_addr: String,
    pub internal_worker_token: String,
    pub monthly_budget_minor: i64,
    /// The month's limit for every workspace together.
    pub server_monthly_budget_minor: i64,
    pub default_job_budget_minor: i64,
    pub lease_seconds: i64,
    pub reaper_interval_ms: u64,
    pub mock_providers: bool,
    pub dev_seed_token: Option<String>,
    /// Ops credential for the global emergency stop (ADR 0004). None disables the ops endpoint.
    pub ops_token: Option<String>,
    /// Present only when S3_PUBLIC_ENDPOINT and credentials are configured.
    pub s3: Option<crate::presign::S3Presigner>,
    /// Private bucket for Creator Studios media (Neon object storage). None: uploads are off.
    pub studio_s3: Option<crate::presign::S3Presigner>,
    /// Encrypts creators' phone numbers and emails. None: those cannot be stored.
    pub vault: Option<crate::vault::Vault>,
    pub preview_ttl_secs: u32,
    /// Queued tasks across all tenants above which new jobs are refused (backpressure).
    pub max_queue_depth: i64,
    /// Neon database that holds the neon_auth schema (ADR 0018). None: API tokens only.
    pub auth_database_url: Option<String>,
    /// Page origins allowed to make changes with a session cookie.
    pub trusted_origins: Vec<String>,
    /// The only workspace that may use the local Editor folder and its creator memory.
    /// None means every workspace (tests).
    pub editor_workspace: Option<uuid::Uuid>,
    /// Test-mode payment providers (ADR 0025). None connected: everything else still works.
    pub payments: crate::payments::Providers,
    /// What a minute of Gemini speech costs, in paise. None: Creator Studios does not use Gemini.
    pub gemini_tts_paise: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("missing required environment variable {0}")]
    Missing(&'static str),
    #[error("invalid value for {0}: {1}")]
    Invalid(&'static str, String),
}

fn req(name: &'static str) -> Result<String, ConfigError> {
    env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .ok_or(ConfigError::Missing(name))
}

fn parse_or<T: std::str::FromStr>(name: &'static str, default: T) -> Result<T, ConfigError> {
    match env::var(name) {
        Ok(v) if !v.is_empty() => v
            .parse()
            .map_err(|_| ConfigError::Invalid(name, "not parseable".into())),
        _ => Ok(default),
    }
}

/// An S3 bucket from `<names>`, only when every part is set.
fn bucket(names: [&str; 4], region: &str) -> Option<crate::presign::S3Presigner> {
    let get = |n: &str| env::var(n).ok().filter(|v| !v.is_empty());
    Some(crate::presign::S3Presigner {
        endpoint: get(names[0])?,
        bucket: get(names[1])?,
        access_key: get(names[2])?,
        secret_key: get(names[3])?,
        region: get(region).unwrap_or_else(|| "us-east-1".into()),
    })
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        // The example values are public: a server that still has one would let anybody in.
        for name in [
            "INTERNAL_WORKER_TOKEN",
            "OPS_TOKEN",
            "DEV_API_TOKEN",
            "APP_ENCRYPTION_KEY",
        ] {
            if env::var(name).is_ok_and(|v| v.starts_with("change-me")) {
                return Err(ConfigError::Invalid(
                    name,
                    "this is the example value; set a random one".into(),
                ));
            }
        }
        let internal_worker_token = req("INTERNAL_WORKER_TOKEN")?;
        if internal_worker_token.len() < 24 {
            return Err(ConfigError::Invalid(
                "INTERNAL_WORKER_TOKEN",
                "must be at least 24 characters".into(),
            ));
        }
        let monthly_inr: i64 = parse_or("MONTHLY_BUDGET_INR", 5000)?;
        if monthly_inr < 0 {
            return Err(ConfigError::Invalid(
                "MONTHLY_BUDGET_INR",
                "negative".into(),
            ));
        }
        let server_inr: i64 = parse_or("SERVER_MONTHLY_BUDGET_INR", monthly_inr)?;
        if server_inr < 0 {
            return Err(ConfigError::Invalid(
                "SERVER_MONTHLY_BUDGET_INR",
                "negative".into(),
            ));
        }
        let lease_seconds: i64 = parse_or("LEASE_SECONDS", 30)?;
        if !(5..=3600).contains(&lease_seconds) {
            return Err(ConfigError::Invalid(
                "LEASE_SECONDS",
                "must be 5..=3600".into(),
            ));
        }
        let ops_token = env::var("OPS_TOKEN").ok().filter(|v| !v.is_empty());
        if ops_token.as_ref().is_some_and(|t| t.len() < 24) {
            return Err(ConfigError::Invalid(
                "OPS_TOKEN",
                "must be at least 24 characters".into(),
            ));
        }
        let vault = match env::var("APP_ENCRYPTION_KEY") {
            Ok(k) if !k.is_empty() => {
                Some(crate::vault::Vault::new(&k).ok_or(ConfigError::Invalid(
                    "APP_ENCRYPTION_KEY",
                    "must be at least 32 characters".into(),
                ))?)
            }
            _ => None,
        };
        // Zero stands for "not set", so an empty line in .env leaves the feature off.
        let gemini_tts_paise: i64 = parse_or("GEMINI_TTS_PAISE_PER_MINUTE", 0)?;
        if !(0..=100_000).contains(&gemini_tts_paise) {
            return Err(ConfigError::Invalid(
                "GEMINI_TTS_PAISE_PER_MINUTE",
                "must be 0..=100000".into(),
            ));
        }
        let dev_seed_token = env::var("DEV_API_TOKEN").ok().filter(|v| !v.is_empty());
        if let Some(t) = &dev_seed_token {
            if t.len() < 24 {
                return Err(ConfigError::Invalid(
                    "DEV_API_TOKEN",
                    "must be at least 24 characters".into(),
                ));
            }
        }
        Ok(Self {
            database_url: req("DATABASE_URL")?,
            bind_addr: env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into()),
            internal_worker_token,
            monthly_budget_minor: monthly_inr * 100,
            server_monthly_budget_minor: server_inr * 100,
            default_job_budget_minor: parse_or("DEFAULT_JOB_BUDGET_MINOR", 50_000)?,
            lease_seconds,
            reaper_interval_ms: parse_or("REAPER_INTERVAL_MS", 2000)?,
            mock_providers: parse_or("MOCK_PROVIDERS", true)?,
            dev_seed_token,
            ops_token,
            s3: bucket(
                [
                    "S3_PUBLIC_ENDPOINT",
                    "S3_BUCKET",
                    "S3_ACCESS_KEY",
                    "S3_SECRET_KEY",
                ],
                "S3_REGION",
            ),
            studio_s3: bucket(
                [
                    "STUDIO_S3_ENDPOINT",
                    "STUDIO_S3_BUCKET",
                    "STUDIO_S3_ACCESS_KEY",
                    "STUDIO_S3_SECRET_KEY",
                ],
                "STUDIO_S3_REGION",
            ),
            vault,
            preview_ttl_secs: parse_or("PREVIEW_URL_TTL_SECONDS", 300)?,
            max_queue_depth: parse_or("MAX_QUEUE_DEPTH", 1000)?,
            auth_database_url: env::var("AUTH_DATABASE_URL").ok().filter(|v| !v.is_empty()),
            trusted_origins: env::var("TRUSTED_ORIGINS")
                .ok()
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "http://localhost:8088,http://127.0.0.1:8088".into())
                .split(',')
                .map(|o| o.trim().trim_end_matches('/').to_string())
                .collect(),
            editor_workspace: Some(parse_or(
                "EDITOR_WORKSPACE_ID",
                crate::seed::DEV_WORKSPACE_ID,
            )?),
            payments: crate::payments::Providers::from(|k| env::var(k).ok()),
            gemini_tts_paise: Some(gemini_tts_paise).filter(|p| *p > 0),
        })
    }

    /// The workspace that runs this installation; requests from the public page go to it.
    pub fn home_workspace(&self) -> uuid::Uuid {
        self.editor_workspace
            .unwrap_or(crate::seed::DEV_WORKSPACE_ID)
    }

    /// What one workspace may commit in a month. Anybody can sign up and get a workspace, so only the home
    /// one may use the whole server limit; every other gets at most a quarter of it.
    pub fn workspace_budget_minor(&self, ws: uuid::Uuid) -> i64 {
        match self.editor_workspace {
            Some(home) if home != ws => self
                .monthly_budget_minor
                .min(self.server_monthly_budget_minor / 4),
            _ => self.monthly_budget_minor,
        }
    }

    /// The local Editor folder is one person's work on one disk, so other workspaces cannot reach it.
    pub fn require_editor_workspace(&self, ws: uuid::Uuid) -> Result<(), crate::error::ApiError> {
        match self.editor_workspace {
            Some(owner) if owner != ws => Err(crate::error::ApiError::new(
                axum::http::StatusCode::FORBIDDEN,
                "editor_not_yours",
                "the local editing folder belongs to another workspace",
            )),
            _ => Ok(()),
        }
    }

    /// Config for tests; never reads the environment except DATABASE_URL.
    pub fn for_tests(database_url: String) -> Self {
        Self {
            database_url,
            bind_addr: "127.0.0.1:0".into(),
            internal_worker_token: "test-internal-token-0123456789".into(),
            monthly_budget_minor: 5000 * 100,
            server_monthly_budget_minor: 50_000 * 100,
            default_job_budget_minor: 50_000,
            lease_seconds: 30,
            reaper_interval_ms: 1000,
            mock_providers: true,
            dev_seed_token: None,
            ops_token: Some("test-ops-token-0123456789abcd".into()),
            s3: Some(crate::presign::S3Presigner {
                endpoint: "http://s3.test:8333".into(),
                bucket: "bucket".into(),
                access_key: "ak".into(),
                secret_key: "sk".into(),
                region: "us-east-1".into(),
            }),
            studio_s3: Some(crate::presign::S3Presigner {
                endpoint: "http://studio.test".into(),
                bucket: "uploads".into(),
                access_key: "ak".into(),
                secret_key: "sk".into(),
                region: "us-east-1".into(),
            }),
            vault: crate::vault::Vault::new("test-encryption-key-0123456789abcdef"),
            preview_ttl_secs: 300,
            max_queue_depth: 1000,
            auth_database_url: None,
            trusted_origins: vec!["http://app.test".into()],
            editor_workspace: None,
            payments: crate::payments::Providers::from(|_| None),
            gemini_tts_paise: None,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_published_example_values_do_not_start_a_server() {
        std::env::set_var("DEV_API_TOKEN", "change-me-at-least-24-characters");
        let e = super::Config::from_env().err().expect("refused");
        std::env::remove_var("DEV_API_TOKEN");
        assert!(e.to_string().contains("example value"), "{e}");
    }
}
