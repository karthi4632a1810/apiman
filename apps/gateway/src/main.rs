use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use serde::Serialize;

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
    let app = Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .with_state(environment);
    apiman_shared::http::with_contract(app, "gateway")
}

fn main() -> std::process::ExitCode {
    apiman_shared::run("gateway", || {
        serve(apiman_shared::RuntimeConfig::from_env(
            "GATEWAY_HOST",
            "GATEWAY_PORT",
            2008,
        )?)
    })
}

#[tokio::main]
async fn serve(config: apiman_shared::RuntimeConfig) -> anyhow::Result<()> {
    let address = config.address;
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(service = "gateway", %address, "listening");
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
