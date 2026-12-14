use axum::{Json, Router, http::StatusCode, routing::get};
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
    Json(HealthResponse {
        service: "management-api",
        status: "ready",
    })
}

fn router() -> Router {
    Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .layer(TraceLayer::new_for_http())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    apiman_shared::init_tracing();
    let config = apiman_shared::RuntimeConfig::from_env("MANAGEMENT_HOST", "MANAGEMENT_PORT")?;
    let address: SocketAddr = config.socket_addr().parse()?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(%address, "APIMAN management API listening");
    axum::serve(listener, router()).await?;
    Ok(())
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
    async fn health_routes_identify_the_management_service() {
        let app = router();
        let get = |uri| Request::get(uri).body(Body::empty()).unwrap();
        let live = app.clone().oneshot(get("/health/live")).await.unwrap();
        assert_eq!(live.status(), StatusCode::NO_CONTENT);

        let ready = app.oneshot(get("/health/ready")).await.unwrap();
        assert_eq!(ready.status(), StatusCode::OK);
        let body = to_bytes(ready.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"service": "management-api", "status": "ready"})
        );
    }
}
