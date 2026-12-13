//! AI Content OS core API: owns tenancy, auth, job state transitions,
//! the PostgreSQL task lease queue and budget reservations.

pub mod accounts;
pub mod activity;
pub mod agents;
pub mod alerts;
pub mod analysis;
pub mod analytics;
pub mod auth;
pub mod backtest;
pub mod calendar;
pub mod campaigns;
pub mod collections;
pub mod comments;
pub mod config;
pub mod contracts;
pub mod creator_file;
pub mod creators;
pub mod dashboards;
pub mod demo_requests;
pub mod directory;
pub mod discovery;
pub mod editor;
pub mod error;
pub mod governance;
pub mod guidelines;
pub mod ideas;
pub mod ingestion;
pub mod jobs;
pub mod modules;
pub mod my_offers;
pub mod ops;
pub mod optimization;
pub mod payments;
pub mod pipeline;
pub mod presign;
pub mod providers;
pub mod publishing;
pub mod quality;
pub mod queue;
pub mod radar;
pub mod references;
pub mod retrieval;
pub mod routes;
pub mod scoring;
pub mod seed;
pub mod skills;
pub mod sources;
pub mod studio;
pub mod studio_voice;
pub mod style_kits;
pub mod supervisor;
pub mod team;
pub mod vault;
pub mod vi_routes;
pub mod weekly;

use std::sync::Arc;

/// Accepts migrations it does not know: after going back to an older release, the database still holds
/// the newer release's. Safe because migrations only add things (ADR 0011).
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate::Migrator {
    ignore_missing: true,
    ..sqlx::migrate!("../../database/migrations")
};

#[derive(Clone)]
pub struct AppState {
    pub pool: sqlx::PgPool,
    pub cfg: Arc<config::Config>,
    pub limiter: Arc<auth::RateLimiter>,
    /// Neon, for checking sign-in sessions. None: only API tokens work.
    pub auth_pool: Option<sqlx::PgPool>,
    pub sessions: Arc<accounts::SessionCache>,
    pub streams: routes::Streams,
}

impl AppState {
    pub fn new(pool: sqlx::PgPool, cfg: Arc<config::Config>) -> Self {
        Self {
            pool,
            cfg,
            limiter: Arc::default(),
            auth_pool: None,
            sessions: Arc::default(),
            streams: Arc::default(),
        }
    }

    pub fn with_auth_pool(mut self, pool: Option<sqlx::PgPool>) -> Self {
        self.auth_pool = pool;
        self
    }
}
