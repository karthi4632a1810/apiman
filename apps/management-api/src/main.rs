mod auth;
mod control_plane;
mod database;

use anyhow::bail;
use apiman_shared::RuntimeConfig;
use auth::{AuthConfig, AuthState, api_router};
use axum::{
    Json, Router,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use database::{Database, DatabaseConfig};
use serde::Serialize;
use std::net::SocketAddr;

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

fn router(state: AuthState) -> Router {
    let db = state.db.clone();
    let app = Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .with_state(db)
        .nest("/api/v1", api_router(state));
    apiman_shared::http::with_contract(app, "management-api")
}

fn main() -> std::process::ExitCode {
    apiman_shared::run("management-api", || {
        let mut args = std::env::args().skip(1);
        match args.next().as_deref() {
            None => {
                let runtime = RuntimeConfig::from_env("MANAGEMENT_HOST", "MANAGEMENT_PORT", 3008)?;
                let db_config = DatabaseConfig::from_env(&runtime.environment)?;
                let auth_config = AuthConfig::from_env(&runtime.environment)?;
                serve(runtime, db_config, auth_config)
            }
            Some("bootstrap-admin") => {
                let environment = apiman_shared::env_or_default("APIMAN_ENV", "development")?;
                auth::bootstrap::run_cli(environment, args)
            }
            Some(_) => bail!(
                "unknown subcommand; run with no arguments to serve HTTP or use bootstrap-admin"
            ),
        }
    })
}

#[tokio::main]
async fn serve(
    runtime: RuntimeConfig,
    db_config: DatabaseConfig,
    auth_config: AuthConfig,
) -> anyhow::Result<()> {
    let address = runtime.address;
    let db = Database::start(db_config).await?;
    let state = AuthState::new(db.clone(), auth_config)?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    #[cfg(unix)]
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let shutdown = async move {
        let interrupt = async {
            if tokio::signal::ctrl_c().await.is_err() {
                tracing::error!(
                    service = "management-api",
                    "could not listen for an interrupt, shutting down"
                );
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
    tracing::info!(service = "management-api", %address, "listening");
    let result = axum::serve(
        listener,
        router(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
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

    async fn test_state() -> AuthState {
        let auth_config = AuthConfig::parse(
            false,
            Some("http://localhost:1008"),
            Some("false"),
            "lax",
            "28800",
            "86400",
            "300",
            "5",
            "300",
            "60",
        )
        .unwrap();
        AuthState::new(Database::closed().await, auth_config).unwrap()
    }

    #[tokio::test]
    async fn liveness_is_independent_of_postgres() {
        let app = router(test_state().await);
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

    #[tokio::test]
    async fn api_v1_rejects_untrusted_origin_missing_session_and_oversized_bodies() {
        let app = router(test_state().await);

        let unauth = app
            .clone()
            .oneshot(Request::get("/api/v1/auth/me").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
        let unauth_body: Value =
            serde_json::from_slice(&to_bytes(unauth.into_body(), 1024).await.unwrap()).unwrap();
        assert_eq!(unauth_body["error"]["code"], "UNAUTHENTICATED");

        let bad_origin = app
            .clone()
            .oneshot(
                Request::post("/api/v1/auth/login")
                    .header(header::ORIGIN, "https://evil.example")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);
        let bad_origin_body: Value =
            serde_json::from_slice(&to_bytes(bad_origin.into_body(), 1024).await.unwrap()).unwrap();
        assert_eq!(bad_origin_body["error"]["code"], "CSRF_REJECTED");

        let bad_ct = app
            .clone()
            .oneshot(
                Request::post("/api/v1/auth/login")
                    .header(header::ORIGIN, "http://localhost:1008")
                    .header(header::CONTENT_TYPE, "text/plain")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_ct.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);

        let oversized = app
            .oneshot(
                Request::post("/api/v1/auth/login")
                    .header(header::ORIGIN, "http://localhost:1008")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(vec![b'a'; 20_000]))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(oversized.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }
}
