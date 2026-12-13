//! Plan step B3: the provider console. Read-only: it reports which provider keys
//! this server was started with and what each provider cost this month. A key is
//! never returned, only a hint of its last four characters.
//! shortcut: keys still come from the environment, add an encrypted store and
//! rotation before more than one person administers a host.

use serde::Serialize;
use sqlx::PgPool;

use crate::auth::AuthCtx;
use crate::error::ApiError;

/// (id, name, what it is for, environment variable, ledger provider name)
const PROVIDERS: [(&str, &str, &str, &str, &str); 5] = [
    (
        "openrouter",
        "OpenRouter",
        "Research, scripts and agent text",
        "OPENROUTER_API_KEY",
        "openrouter",
    ),
    (
        "elevenlabs",
        "ElevenLabs",
        "Voice",
        "ELEVENLABS_API_KEY",
        "elevenlabs",
    ),
    (
        "huggingface",
        "Hugging Face",
        "Images",
        "HF_TOKEN",
        "huggingface",
    ),
    (
        "vidiq",
        "vidIQ",
        "Topic and keyword research",
        "VIDIQ_API_KEY",
        "vidiq",
    ),
    (
        "gemini",
        "Google Gemini",
        "Voice-overs in Creator Studios",
        "GEMINI_API_KEY",
        crate::studio_voice::LEDGER_NAME,
    ),
];

#[derive(Debug, Serialize)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub purpose: &'static str,
    pub env_var: &'static str,
    pub configured: bool,
    /// "ends in 1234" for a key of 12 or more characters, "set" for a shorter one.
    pub key_hint: Option<String>,
    /// A key is set and live calls happen: not in mock mode, or a provider that ignores it.
    pub in_use: bool,
    pub spent_minor: i64,
}

/// What the environment says about each provider. `env` is injected so tests need no real keys.
pub fn status(env: impl Fn(&str) -> Option<String>, mock: bool) -> Vec<Provider> {
    PROVIDERS
        .iter()
        .map(|&(id, name, purpose, env_var, _)| {
            let key = env(env_var)
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty());
            let key_hint = key.as_ref().map(|k| {
                let n = k.chars().count();
                if n >= 12 {
                    format!("ends in {}", k.chars().skip(n - 4).collect::<String>())
                } else {
                    "set".to_string()
                }
            });
            Provider {
                id,
                name,
                purpose,
                env_var,
                configured: key.is_some(),
                key_hint,
                // vidIQ is switched by its key alone and Gemini by its price, not by MOCK_PROVIDERS.
                in_use: key.is_some()
                    && match id {
                        "vidiq" => true,
                        "gemini" => env("GEMINI_TTS_PAISE_PER_MINUTE")
                            .is_some_and(|p| p.trim().parse::<i64>().is_ok_and(|p| p > 0)),
                        _ => !mock,
                    },
                spent_minor: 0,
            }
        })
        .collect()
}

/// `status` plus this month's actual spend per provider. Owner only.
pub async fn console(
    pool: &PgPool,
    ctx: &AuthCtx,
    env: impl Fn(&str) -> Option<String>,
    mock: bool,
) -> Result<Vec<Provider>, ApiError> {
    ctx.require_owner()?;
    let spent: Vec<(String, i64)> = sqlx::query_as(
        "SELECT provider, COALESCE(sum(amount_minor), 0)::bigint FROM usage_ledger
          WHERE workspace_id=$1 AND kind='actual' AND created_at >= date_trunc('month', now())
          GROUP BY provider",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let mut all = status(env, mock);
    for p in &mut all {
        let ledger_name = PROVIDERS.iter().find(|x| x.0 == p.id).map(|x| x.4);
        p.spent_minor = spent
            .iter()
            .filter(|(name, _)| Some(name.as_str()) == ledger_name)
            .map(|(_, n)| n)
            .sum();
    }
    Ok(all)
}
