use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use serde::Serialize;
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

async fn ready(State(environment): State<String>) -> Json<HealthResponse> {
    Json(HealthResponse {
        service: "gateway",
        status: "ready",
        environment,
    })
}

fn router(environment: String) -> Router {
    Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .with_state(environment)
        .layer(TraceLayer::new_for_http())
}

fn main() -> anyhow::Result<()> {
    apiman_shared::load_environment()?;
    apiman_shared::init_tracing();
    serve(apiman_shared::RuntimeConfig::from_env(
        "GATEWAY_HOST",
        "GATEWAY_PORT",
        2008,
    )?)
}

#[tokio::main]
async fn serve(config: apiman_shared::RuntimeConfig) -> anyhow::Result<()> {
    let address = config.address;
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(%address, "APIMAN gateway listening");
    axum::serve(listener, router(config.environment)).await?;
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
    async fn health_routes_report_the_configured_environment() {
        let app = router("test".into());
        let get = |uri| Request::get(uri).body(Body::empty()).unwrap();
        let live = app.clone().oneshot(get("/health/live")).await.unwrap();
        assert_eq!(live.status(), StatusCode::NO_CONTENT);

        let ready = app.oneshot(get("/health/ready")).await.unwrap();
        assert_eq!(ready.status(), StatusCode::OK);
        let body = to_bytes(ready.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"service": "gateway", "status": "ready", "environment": "test"})
        );
    }
}
