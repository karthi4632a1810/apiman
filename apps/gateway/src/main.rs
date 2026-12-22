mod adapters;
mod analytics;
mod archive;
mod config;
mod database;
mod dragonfly;
mod policy;
mod proxy;
mod unified;
mod wati_media;
mod wati_webhook;

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{any, get, post},
};
use config::GatewayConfig;
use database::{Database, DatabaseConfig};
use dragonfly::DragonflyClient;
use proxy::{
    ConcurrencyLimiter, GatewayState, UpstreamClientPool, transparent_proxy_app_path,
    transparent_proxy_app_root, transparent_proxy_path, transparent_proxy_root,
};
use serde::Serialize;
use std::sync::Arc;
use wati_media::WatiTemplateCache;

#[derive(Serialize)]
struct HealthResponse {
    service: &'static str,
    status: &'static str,
    environment: String,
}

async fn live() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn ready(State(state): State<GatewayState>) -> (StatusCode, Json<HealthResponse>) {
    let df_fut = async {
        match state.dragonfly.as_ref() {
            Some(df) => df.ping().await,
            None => true,
        }
    };
    let (db_ok, df_ok) = tokio::join!(state.db.ready(), df_fut);
    let ok = db_ok && df_ok;
    let status = if ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(HealthResponse {
            service: "gateway",
            status: if ok { "ready" } else { "not_ready" },
            environment: state.environment,
        }),
    )
}

fn router(state: GatewayState) -> Router {
    let app = Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .route(
            "/webhook",
            get(wati_webhook::webhook_ping).post(wati_webhook::receive_wati_webhook),
        )
        .route(
            "/api/webhooks/wati",
            get(wati_webhook::webhook_ping).post(wati_webhook::receive_wati_webhook),
        )
        .route(
            "/api/ai/v1/chat/completions",
            post(unified::chat_completions),
        )
        .route("/api/{provider}", any(transparent_proxy_root))
        .route("/api/{provider}/{*path}", any(transparent_proxy_path))
        .route("/{provider}/{app_slug}", any(transparent_proxy_app_root))
        .route(
            "/{provider}/{app_slug}/{*path}",
            any(transparent_proxy_app_path),
        )
        .with_state(state);
    apiman_shared::http::with_contract(app, "gateway")
}

fn main() -> std::process::ExitCode {
    apiman_shared::run("gateway", || {
        let runtime = apiman_shared::RuntimeConfig::from_env("GATEWAY_HOST", "GATEWAY_PORT", 2008)?;
        let db_config = DatabaseConfig::from_env(&runtime.environment)?;
        let config = GatewayConfig::from_env(&runtime.environment)?;
        serve(runtime, db_config, config)
    })
}

#[tokio::main]
async fn serve(
    runtime: apiman_shared::RuntimeConfig,
    db_config: DatabaseConfig,
    config: GatewayConfig,
) -> anyhow::Result<()> {
    let db = Database::start(db_config).await?;
    let dragonfly = config
        .dragonfly
        .clone()
        .map(|cfg| Arc::new(DragonflyClient::new(cfg)));
    let limiter = Arc::new(ConcurrencyLimiter::new(
        config.max_concurrent_requests,
        config.max_concurrent_per_org,
    ));
    let capacity = config.max_concurrent_requests;
    let state = GatewayState {
        environment: runtime.environment,
        db: db.clone(),
        config: Arc::new(config),
        limiter: limiter.clone(),
        dragonfly,
        upstream_clients: UpstreamClientPool::default(),
        wati_template_cache: WatiTemplateCache::default(),
    };

    archive::start(&state);
    let address = runtime.address;
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(service = "gateway", %address, "listening");
    let server = axum::serve(listener, router(state)).with_graceful_shutdown(shutdown_signal());
    let serve_result = server.await;
    if tokio::time::timeout(std::time::Duration::from_secs(5), async {
        limiter.drain(capacity).await;
        analytics::drain().await;
    })
    .await
    .is_err()
    {
        tracing::error!(
            service = "gateway",
            "timed out draining streams and analytics writes"
        );
    }
    let close_result = db.close().await;
    serve_result?;
    close_result?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    #[tokio::test]
    async fn health_routes_report_readiness_against_database_state() {
        let config = GatewayConfig::parse_full(
            false, None, "v1", None, "5000", "30000", "30000", "300000", "10485760", "256", "64",
        )
        .unwrap();
        let state = GatewayState {
            environment: "test".into(),
            db: Database::closed().await,
            config: Arc::new(config.clone()),
            limiter: Arc::new(ConcurrencyLimiter::new(
                config.max_concurrent_requests,
                config.max_concurrent_per_org,
            )),
            dragonfly: None,
            upstream_clients: UpstreamClientPool::default(),
            wati_template_cache: WatiTemplateCache::default(),
        };
        let app = router(state);
        let get = |uri| Request::get(uri).body(Body::empty()).unwrap();
        let live = app.clone().oneshot(get("/health/live")).await.unwrap();
        assert_eq!(live.status(), StatusCode::NO_CONTENT);

        let ready = app.oneshot(get("/health/ready")).await.unwrap();
        assert_eq!(ready.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(ready.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"service": "gateway", "status": "not_ready", "environment": "test"})
        );
    }
}
