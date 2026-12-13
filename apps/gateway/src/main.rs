use axum::{http::StatusCode, routing::get, Json, Router};
use serde::Serialize;
use std::net::SocketAddr;
use tower_http::trace::TraceLayer;

#[derive(Serialize)]
struct HealthResponse {
    service: &'static str,
    status: &'static str,
    environment: String,
}

async fn live() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn ready() -> (StatusCode, Json<HealthResponse>) {
    let environment =
        std::env::var("APIMAN_ENV").unwrap_or_else(|_| "development".to_owned());
    (
        StatusCode::OK,
        Json(HealthResponse {
            service: "gateway",
            status: "ready",
            environment,
        }),
    )
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    apiman_shared::init_tracing();
    let config = apiman_shared::RuntimeConfig::from_env("GATEWAY_HOST", "GATEWAY_PORT")?;
    let app = Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .layer(TraceLayer::new_for_http());

    let address: SocketAddr = config.socket_addr().parse()?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(%address, "APIMAN gateway listening");
    axum::serve(listener, app).await?;
    Ok(())
}
