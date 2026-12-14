mod database;

use apiman_shared::RuntimeConfig;
use axum::{
    Json, Router,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use database::{Database, DatabaseConfig};
use serde::Serialize;
use tower_http::trace::TraceLayer;

#[derive(Serialize)]
struct HealthResponse {
    service: &'static str,
    status: &'static str,
}

async fn live() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn ready(State(db): State<Database>) -> Response {
    readiness_response(db.ready().await)
}

fn readiness_response(available: bool) -> Response {
    let (code, status) = if available {
        (StatusCode::OK, "ready")
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "not_ready")
    };
    (
        code,
        [(header::CACHE_CONTROL, "no-store")],
        Json(HealthResponse {
            service: "management-api",
            status,
        }),
    )
        .into_response()
}

fn router(db: Database) -> Router {
    Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .with_state(db)
        .layer(TraceLayer::new_for_http().make_span_with(|req: &axum::extract::Request| {
            tracing::debug_span!("http_request", method = %req.method())
        }))
}

fn main() -> anyhow::Result<()> {
    apiman_shared::load_environment()?;
    apiman_shared::init_tracing();
    let runtime = RuntimeConfig::from_env("MANAGEMENT_HOST", "MANAGEMENT_PORT", 3008)?;
    let config = DatabaseConfig::from_env(&runtime.environment)?;
    serve(runtime, config)
}

#[tokio::main]
async fn serve(runtime: RuntimeConfig, config: DatabaseConfig) -> anyhow::Result<()> {
    let address = runtime.address;
    let db = Database::start(config).await?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    #[cfg(unix)]
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let shutdown = async move {
        let interrupt = async {
            if tokio::signal::ctrl_c().await.is_err() {
                tracing::error!("could not listen for an interrupt, shutting down");
            }
        };
        #[cfg(unix)]
        tokio::select! {
            _ = interrupt => (),
            _ = term.recv() => (),
        }
        #[cfg(not(unix))]
        interrupt.await;
    };
    tracing::info!(%address, "APIMAN management API listening");
    let result = axum::serve(listener, router(db.clone()))
        .with_graceful_shutdown(shutdown)
        .await;
    db.close().await?;
    Ok(result?)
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
    async fn liveness_is_independent_of_postgres() {
        let app = router(Database::closed().await);
        let get = |uri| Request::get(uri).body(Body::empty()).unwrap();
        let live = app.clone().oneshot(get("/health/live")).await.unwrap();
        assert_eq!(live.status(), StatusCode::NO_CONTENT);

        let ready = app.oneshot(get("/health/ready")).await.unwrap();
        assert_eq!(ready.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(ready.headers()[header::CACHE_CONTROL], "no-store");
        let body = to_bytes(ready.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"service": "management-api", "status": "not_ready"})
        );
    }

    #[tokio::test]
    async fn health_routes_identify_the_management_service() {
        let ready = readiness_response(true);
        assert_eq!(ready.status(), StatusCode::OK);
        let body = to_bytes(ready.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"service": "management-api", "status": "ready"})
        );
    }
}
