use axum::{http::StatusCode, routing::get, Json, Router};
use serde::Serialize;
use std::net::SocketAddr;
use tower_http::trace::TraceLayer;

#[derive(Serialize)]
struct HealthResponse {
    service: &'static str,
    status: &'static str,
}

async fn live() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn ready() -> Json<HealthResponse> {
    Json(HealthResponse { service: "management-api", status: "ready" })
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    apiman_shared::init_tracing();
    let config =
        apiman_shared::RuntimeConfig::from_env("MANAGEMENT_HOST", "MANAGEMENT_PORT")?;
    let app = Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .layer(TraceLayer::new_for_http());

    let address: SocketAddr = config.socket_addr().parse()?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(%address, "APIMAN management API listening");
    axum::serve(listener, app).await?;
    Ok(())
}
