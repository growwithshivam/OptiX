use std::sync::Arc;
use std::time::Duration;

use core_api::{agents, config::Config, ops, queue, routes, seed, AppState, MIGRATOR};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cfg = Config::from_env().map_err(|e| {
        tracing::error!(error = %e, "invalid configuration");
        e
    })?;
    // On its own connection: a migration may need longer than the time limit below.
    let setup = PgPoolOptions::new()
        .max_connections(1)
        .connect(&cfg.database_url)
        .await?;
    MIGRATOR.run(&setup).await?;
    setup.close().await;
    let pool = PgPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(
            cfg.database_url
                .parse::<PgConnectOptions>()?
                .options([("statement_timeout", "60s")]),
        )
        .await?;
    tracing::info!("migrations applied");

    if let Some(token) = &cfg.dev_seed_token {
        let s = seed::seed_dev(&pool, token).await?;
        tracing::info!(workspace_id = %s.workspace_id, brand_id = %s.brand_id, "dev workspace seeded");
    } else {
        seed::keep_only_dev_token(&pool, None).await?;
    }

    agents::top_up(&pool).await?;

    // Scheduler loop: reclaim expired leases.
    let reaper_pool = pool.clone();
    let interval = Duration::from_millis(cfg.reaper_interval_ms);
    let radar_every = Duration::from_secs(
        std::env::var("RADAR_INTERVAL_SECONDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(300),
    );
    ops::keep_running("lease reaper", move || {
        let reaper_pool = reaper_pool.clone();
        async move {
            loop {
                match queue::reap_expired(&reaper_pool).await {
                    Ok(0) => {}
                    Ok(n) => tracing::warn!(count = n, "requeued tasks with expired leases"),
                    Err(e) => tracing::error!(error = %e, "lease reaper failed"),
                }
                ops::REAPER_PASS.mark();
                tokio::time::sleep(interval).await;
            }
        }
    });

    // Supervisor loop: advance agent-run DAGs (start ready nodes, block, complete).
    let sup_pool = pool.clone();
    let sup_cfg = cfg.clone();
    ops::keep_running("supervisor", move || {
        let (sup_pool, sup_cfg) = (sup_pool.clone(), sup_cfg.clone());
        async move {
            // Purge once shortly after start, then hourly.
            let mut last_ingest_purge = std::time::Instant::now() - Duration::from_secs(3600);
            let mut last_radar = std::time::Instant::now() - Duration::from_secs(300);
            loop {
                match core_api::supervisor::tick(&sup_pool, &sup_cfg).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(count = n, "supervisor started plan nodes"),
                    Err(e) => tracing::error!(error = %e.message, "supervisor tick failed"),
                }
                // Analytics: take due D1/D3/D7/D30 snapshots (ADR 0008).
                match core_api::analytics::collect(&sup_pool, chrono::Utc::now()).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(snapshots = n, "analytics snapshots taken"),
                    Err(e) => tracing::error!(error = %e.message, "analytics collect failed"),
                }
                // Publisher: due posts, and reconciliation of ambiguous results (ADR 0007).
                match core_api::publishing::tick(&sup_pool, chrono::Utc::now()).await {
                    Ok(o) if o == core_api::publishing::TickOutcome::default() => {}
                    Ok(o) => tracing::info!(?o, "publisher pass"),
                    Err(e) => tracing::error!(error = %e.message, "publisher tick failed"),
                }
                // Weekly calendar: plan next week for brands that have topics (ADR 0006).
                match core_api::calendar::auto_plan(&sup_pool, chrono::Utc::now()).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(entries = n, "calendar auto-planned next week"),
                    Err(e) => tracing::error!(error = %e.message, "calendar auto-plan failed"),
                }
                // Viral intelligence retention (ADR 0014), at most hourly.
                if last_ingest_purge.elapsed() >= Duration::from_secs(3600) {
                    last_ingest_purge = std::time::Instant::now();
                    match core_api::ingestion::purge(&sup_pool, chrono::Utc::now()).await {
                        Ok(o) if o == core_api::ingestion::PurgeOutcome::default() => {}
                        Ok(o) => tracing::info!(?o, "ingestion retention purge"),
                        Err(e) => tracing::error!(error = %e.message, "ingestion purge failed"),
                    }
                }
                // Radar (ADR 0015): queue labels for new items, then rescore, every
                // RADAR_INTERVAL_SECONDS (default 5 minutes; E2E runs set it lower).
                if last_radar.elapsed() >= radar_every {
                    last_radar = std::time::Instant::now();
                    match core_api::analysis::enqueue_labels(&sup_pool, &sup_cfg).await {
                        Ok(0) => {}
                        Ok(n) => tracing::info!(runs = n, "radar label runs queued"),
                        Err(e) => tracing::error!(error = %e.message, "radar label enqueue failed"),
                    }
                    match core_api::radar::recompute_all(&sup_pool, chrono::Utc::now()).await {
                        Ok(o) => tracing::debug!(?o, "radar recomputed"),
                        Err(e) => tracing::error!(error = %e.message, "radar recompute failed"),
                    }
                    match core_api::analysis::enqueue_content_analysis(
                        &sup_pool,
                        &sup_cfg,
                        chrono::Utc::now(),
                    )
                    .await
                    {
                        Ok(0) => {}
                        Ok(n) => tracing::info!(runs = n, "outlier analyses queued"),
                        Err(e) => {
                            tracing::error!(error = %e.message, "content analysis enqueue failed")
                        }
                    }
                    match core_api::alerts::evaluate(&sup_pool, chrono::Utc::now()).await {
                        Ok(0) => {}
                        Ok(n) => tracing::info!(alerts = n, "alerts raised"),
                        Err(e) => tracing::error!(error = %e.message, "alert evaluation failed"),
                    }
                    match core_api::weekly::notify(&sup_pool, chrono::Utc::now()).await {
                        Ok(0) => {}
                        Ok(n) => tracing::info!(reports = n, "weekly reports announced"),
                        Err(e) => tracing::error!(error = %e.message, "weekly report failed"),
                    }
                }
                match core_api::campaigns::expire_offers(&sup_pool).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(offers = n, "campaign offers expired"),
                    Err(e) => {
                        tracing::error!(error = %e.message, "expiring campaign offers failed")
                    }
                }
                // Retention for scoped agent memory (ADR 0004).
                if let Err(e) = core_api::governance::purge_expired_memory(&sup_pool).await {
                    tracing::error!(error = %e.message, "memory purge failed");
                }
                ops::SUPERVISOR_PASS.mark();
                tokio::time::sleep(interval).await;
            }
        }
    });

    // Lazy: the app still starts, and API tokens still work, when Neon cannot be reached.
    let auth_pool = cfg
        .auth_database_url
        .as_deref()
        .map(|url| {
            PgPoolOptions::new()
                .max_connections(5)
                .acquire_timeout(Duration::from_secs(10))
                .connect_lazy(url)
        })
        .transpose()?;
    if auth_pool.is_none() {
        tracing::warn!("AUTH_DATABASE_URL is not set: sign-in is off, API tokens only");
    }
    let state = AppState::new(pool, Arc::new(cfg.clone())).with_auth_pool(auth_pool);
    let app = routes::router(state);
    let listener = tokio::net::TcpListener::bind(&cfg.bind_addr).await?;
    tracing::info!(addr = %cfg.bind_addr, mock_providers = cfg.mock_providers, "core-api listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

#[cfg(unix)]
async fn shutdown_signal() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("install SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {},
        _ = term.recv() => {},
    }
}

// Native Windows dev runs have no SIGTERM; Ctrl+C is the stop signal.
#[cfg(not(unix))]
async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
