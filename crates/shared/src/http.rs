//! Common HTTP behavior for the management API and gateway.
use axum::{
    Extension, Json, Router,
    extract::{MatchedPath, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use std::time::Instant;
use tracing::Instrument;
use uuid::{Uuid, Variant};

const REQUEST_ID: &str = "x-request-id";
const CORRELATION_ID: &str = "x-correlation-id";

#[derive(Clone, Copy, Serialize)]
pub struct RequestIds {
    pub request_id: Uuid,
    pub correlation_id: Uuid,
}

impl RequestIds {
    fn new(headers: &HeaderMap) -> Self {
        let request_id = Uuid::new_v4();
        let mut values = headers.get_all(CORRELATION_ID).iter();
        let correlation_id = values
            .next()
            .filter(|_| values.next().is_none())
            .and_then(|value| value.to_str().ok())
            .and_then(|value| {
                if value.len() != 36 {
                    return None;
                }
                let id = Uuid::try_parse(value).ok()?;
                (id.get_version_num() == 4
                    && id.get_variant() == Variant::RFC4122
                    && id.to_string() == value)
                    .then_some(id)
            })
            .unwrap_or(request_id);
        Self {
            request_id,
            correlation_id,
        }
    }

    fn write_headers(&self, headers: &mut HeaderMap) {
        for (name, id) in [
            (REQUEST_ID, self.request_id),
            (CORRELATION_ID, self.correlation_id),
        ] {
            let mut buf = Uuid::encode_buffer();
            let value = id.hyphenated().encode_lower(&mut buf);
            headers.insert(name, HeaderValue::from_str(value).expect("ASCII UUID"));
        }
    }
}

#[derive(Serialize)]
struct ErrorBody {
    code: &'static str,
    message: &'static str,
    #[serde(flatten)]
    ids: RequestIds,
}

#[derive(Serialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

/// Only reviewed, constant messages belong in client-visible errors.
#[derive(Debug)]
pub enum ApiError {
    NotFound,
    MethodNotAllowed,
    BadRequest,
    Unauthorized,
    InvalidCredentials,
    InvalidApiKey,
    KeyRevoked,
    Forbidden,
    ScopeDenied,
    ProviderDisabled,
    RouteDenied,
    ModelDenied,
    Conflict,
    CsrfRejected,
    PayloadTooLarge,
    UnsupportedMediaType,
    UnsupportedCapability,
    TooManyRequests { retry_after_secs: u64 },
    QuotaExceeded { retry_after_secs: u64 },
    ConcurrencyLimited { retry_after_secs: u64 },
    SpendLimitExceeded,
    MediaUrlInvalid,
    MediaUrlNotFound,
    MediaUrlForbidden,
    MediaUrlInvalidContent,
    MediaUrlUnavailable,
    UpstreamUnavailable,
    UpstreamTimeout,
    ServiceUnavailable,
    Internal,
}

impl ApiError {
    pub fn status_and_code(&self) -> (StatusCode, &'static str) {
        let (status, code, _) = self.spec();
        (status, code)
    }

    fn spec(&self) -> (StatusCode, &'static str, &'static str) {
        match self {
            Self::NotFound => (StatusCode::NOT_FOUND, "NOT_FOUND", "Route not found."),
            Self::MethodNotAllowed => (
                StatusCode::METHOD_NOT_ALLOWED,
                "METHOD_NOT_ALLOWED",
                "Method not allowed for this route.",
            ),
            Self::BadRequest => (
                StatusCode::BAD_REQUEST,
                "INVALID_REQUEST",
                "The request payload is invalid.",
            ),
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "UNAUTHENTICATED",
                "Authentication is required.",
            ),
            Self::InvalidCredentials => (
                StatusCode::UNAUTHORIZED,
                "INVALID_CREDENTIALS",
                "Invalid email or password.",
            ),
            Self::InvalidApiKey => (
                StatusCode::UNAUTHORIZED,
                "INVALID_API_KEY",
                "The API key is missing or invalid.",
            ),
            Self::KeyRevoked => (
                StatusCode::UNAUTHORIZED,
                "KEY_REVOKED",
                "The API key has been revoked or expired.",
            ),
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "You do not have permission to perform this action.",
            ),
            Self::ScopeDenied => (
                StatusCode::FORBIDDEN,
                "SCOPE_DENIED",
                "The API key does not have permission for this provider or route.",
            ),
            Self::ProviderDisabled => (
                StatusCode::FORBIDDEN,
                "PROVIDER_DISABLED",
                "The requested provider or connection is disabled or unavailable.",
            ),
            Self::RouteDenied => (
                StatusCode::FORBIDDEN,
                "ROUTE_DENIED",
                "Access to this provider route is denied by policy.",
            ),
            Self::ModelDenied => (
                StatusCode::FORBIDDEN,
                "MODEL_DENIED",
                "Access to this model is denied by policy.",
            ),
            Self::Conflict => (
                StatusCode::CONFLICT,
                "CONFLICT",
                "The requested change conflicts with the current resource state.",
            ),
            Self::CsrfRejected => (
                StatusCode::FORBIDDEN,
                "CSRF_REJECTED",
                "Cross-site request validation failed.",
            ),
            Self::PayloadTooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "PAYLOAD_TOO_LARGE",
                "The request body exceeds the maximum allowed size.",
            ),
            Self::UnsupportedMediaType => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "UNSUPPORTED_MEDIA_TYPE",
                "Expected application/json content type.",
            ),
            Self::UnsupportedCapability => (
                StatusCode::BAD_REQUEST,
                "UNSUPPORTED_CAPABILITY",
                "The requested provider does not support this operation.",
            ),
            Self::TooManyRequests { .. } => (
                StatusCode::TOO_MANY_REQUESTS,
                "RATE_LIMITED",
                "Too many attempts. Please try again later.",
            ),
            Self::QuotaExceeded { .. } => (
                StatusCode::TOO_MANY_REQUESTS,
                "QUOTA_EXCEEDED",
                "The request quota has been exceeded.",
            ),
            Self::ConcurrencyLimited { .. } => (
                StatusCode::TOO_MANY_REQUESTS,
                "CONCURRENCY_LIMIT_EXCEEDED",
                "Too many concurrent requests. Please try again later.",
            ),
            Self::SpendLimitExceeded => (
                StatusCode::PAYMENT_REQUIRED,
                "SPEND_LIMIT_EXCEEDED",
                "The configured spend budget limit has been exceeded.",
            ),
            Self::MediaUrlInvalid => (
                StatusCode::BAD_REQUEST,
                "INVALID_FILE_URL",
                "The supplied file or media URL is invalid or disallowed.",
            ),
            Self::MediaUrlNotFound => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "FILE_URL_NOT_FOUND",
                "The supplied file URL was not found online before calling the provider.",
            ),
            Self::MediaUrlForbidden => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "FILE_URL_FORBIDDEN",
                "The supplied file URL denied access (HTTP 401/403) before calling the provider.",
            ),
            Self::MediaUrlInvalidContent => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "FILE_URL_INVALID_CONTENT",
                "The supplied file URL returned empty or invalid non-file content before calling the provider.",
            ),
            Self::MediaUrlUnavailable => (
                StatusCode::FAILED_DEPENDENCY,
                "FILE_URL_UNAVAILABLE",
                "The supplied file URL could not be reached online or timed out before calling the provider.",
            ),
            Self::UpstreamUnavailable => (
                StatusCode::BAD_GATEWAY,
                "UPSTREAM_UNAVAILABLE",
                "The upstream provider could not be reached.",
            ),
            Self::UpstreamTimeout => (
                StatusCode::GATEWAY_TIMEOUT,
                "UPSTREAM_TIMEOUT",
                "The upstream provider timed out.",
            ),
            Self::ServiceUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "SERVICE_UNAVAILABLE",
                "The service is temporarily unable to process this request.",
            ),
            Self::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                "An internal error occurred.",
            ),
        }
    }

    pub fn response(self, ids: RequestIds) -> Response {
        let retry_after = match self {
            Self::TooManyRequests { retry_after_secs }
            | Self::QuotaExceeded { retry_after_secs }
            | Self::ConcurrencyLimited { retry_after_secs } => Some(retry_after_secs.max(1)),
            _ => None,
        };
        let (status, code, message) = self.spec();
        let error = ErrorBody { code, message, ids };
        let mut response = (status, Json(ErrorEnvelope { error })).into_response();
        if let Some(secs) = retry_after {
            if let Ok(value) = HeaderValue::from_str(&secs.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
        }
        response.extensions_mut().insert(ErrorCode(code));
        response
    }
}

#[derive(Clone)]
struct ErrorCode(&'static str);

/// Install after registering the service's routes so 404 and 405 responses
/// receive the same request context and telemetry as matched handlers.
pub fn with_contract(router: Router, service: &'static str) -> Router {
    router
        .fallback(|Extension(ids): Extension<RequestIds>| async move {
            ApiError::NotFound.response(ids)
        })
        .method_not_allowed_fallback(|Extension(ids): Extension<RequestIds>| async move {
            ApiError::MethodNotAllowed.response(ids)
        })
        .layer(middleware::from_fn_with_state(service, request_context))
}

async fn request_context(
    State(service): State<&'static str>,
    mut request: Request,
    next: Next,
) -> Response {
    let started = Instant::now();
    let ids = RequestIds::new(request.headers());
    ids.write_headers(request.headers_mut());
    request.extensions_mut().insert(ids);

    // Never record raw URLs, user-defined methods, headers or payloads.
    let route = request.extensions().get::<MatchedPath>().cloned();
    let method = match *request.method() {
        Method::GET => "GET",
        Method::HEAD => "HEAD",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::DELETE => "DELETE",
        Method::PATCH => "PATCH",
        Method::OPTIONS => "OPTIONS",
        Method::CONNECT => "CONNECT",
        Method::TRACE => "TRACE",
        _ => "OTHER",
    };
    let span = tracing::info_span!("http_request", service,
        request_id = %ids.request_id, correlation_id = %ids.correlation_id);
    let mut response = next.run(request).instrument(span).await;
    ids.write_headers(response.headers_mut());
    response
        .headers_mut()
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    let status = response.status();
    let error_code = response
        .extensions()
        .get::<ErrorCode>()
        .map(|code| code.0)
        .or_else(|| {
            (status == StatusCode::SERVICE_UNAVAILABLE
                && route.as_ref().map(MatchedPath::as_str) == Some("/health/ready"))
            .then_some("NOT_READY")
        });
    tracing::info!(
        service, request_id = %ids.request_id, correlation_id = %ids.correlation_id,
        method = %method, route = route.as_ref().map_or("unmatched", MatchedPath::as_str),
        status = status.as_u16(), latency_ms = started.elapsed().as_secs_f64() * 1000.0,
        error_code, "http_response"
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        routing::get,
    };
    use serde_json::Value;
    use tower::ServiceExt;

    fn app() -> Router {
        with_contract(
            Router::new().route(
                "/test",
                get(
                    |Extension(ids): Extension<RequestIds>, headers: HeaderMap| async move {
                        assert_eq!(headers[REQUEST_ID], ids.request_id.to_string());
                        assert_eq!(headers[CORRELATION_ID], ids.correlation_id.to_string());
                        StatusCode::NO_CONTENT
                    },
                ),
            ),
            "test",
        )
    }

    #[tokio::test]
    async fn assigns_unique_ids_and_normalizes_context_before_dispatch() {
        let shared = Uuid::new_v4().to_string();
        let mut requests = tokio::task::JoinSet::new();
        for _ in 0..32 {
            let req = Request::get("/test")
                .header(REQUEST_ID, "spoof")
                .header(CORRELATION_ID, &shared)
                .body(Body::empty())
                .unwrap();
            requests.spawn(app().oneshot(req));
        }
        let mut seen = std::collections::HashSet::new();
        while let Some(result) = requests.join_next().await {
            let response = result.unwrap().unwrap();
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
            let headers = response.headers();
            assert_eq!(headers[CORRELATION_ID], shared);
            let id = Uuid::try_parse(headers[REQUEST_ID].to_str().unwrap()).unwrap();
            assert_eq!(id.get_version_num(), 4);
            assert!(seen.insert(id));
        }
    }

    #[tokio::test]
    async fn untrusted_ids_are_replaced_without_reflection() {
        let valid = Uuid::new_v4().to_string();
        for values in [
            vec![],
            vec!["secret"],
            vec!["00000000-0000-0000-0000-000000000000"],
            vec![&valid, &valid],
            vec!["ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"],
        ] {
            let mut req = Request::get("/test");
            for value in values {
                req = req.header(CORRELATION_ID, value);
            }
            let response = app()
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(
                response.headers()[CORRELATION_ID],
                response.headers()[REQUEST_ID]
            );
        }
    }

    #[tokio::test]
    async fn route_errors_match_response_ids_and_preserve_allow() {
        for (path, status, code) in [
            ("/secret?key=secret", StatusCode::NOT_FOUND, "NOT_FOUND"),
            (
                "/test",
                StatusCode::METHOD_NOT_ALLOWED,
                "METHOD_NOT_ALLOWED",
            ),
        ] {
            let req = Request::post(path)
                .header(CORRELATION_ID, Uuid::new_v4().to_string())
                .body(Body::from("secret"))
                .unwrap();
            let response = app().oneshot(req).await.unwrap();
            assert_eq!(response.status(), status);
            let (parts, body) = response.into_parts();
            if status == StatusCode::METHOD_NOT_ALLOWED {
                assert_eq!(parts.headers[header::ALLOW], "GET,HEAD");
            }
            assert_eq!(parts.headers[header::CONTENT_TYPE], "application/json");
            let bytes = to_bytes(body, 1024).await.unwrap();
            let value: Value = serde_json::from_slice(&bytes).unwrap();
            assert!(!value.to_string().contains("secret"));
            let error = &value["error"];
            assert_eq!(error["code"], code);
            assert_eq!(
                error["request_id"],
                parts.headers[REQUEST_ID].to_str().unwrap()
            );
            assert_eq!(
                error["correlation_id"],
                parts.headers[CORRELATION_ID].to_str().unwrap()
            );
        }
    }

    #[tokio::test]
    async fn api_error_variants_set_expected_status_headers_and_codes() {
        let app = with_contract(
            Router::new()
                .route(
                    "/rate-limit",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::TooManyRequests {
                            retry_after_secs: 45,
                        }
                        .response(ids)
                    }),
                )
                .route(
                    "/csrf",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::CsrfRejected.response(ids)
                    }),
                )
                .route(
                    "/creds",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::InvalidCredentials.response(ids)
                    }),
                )
                .route(
                    "/conflict",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::Conflict.response(ids)
                    }),
                ),
            "test",
        );

        let rate = app
            .clone()
            .oneshot(Request::get("/rate-limit").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(rate.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(rate.headers()[header::RETRY_AFTER], "45");
        assert_eq!(rate.headers()[header::CACHE_CONTROL], "no-store");
        let rate_body: Value =
            serde_json::from_slice(&to_bytes(rate.into_body(), 1024).await.unwrap()).unwrap();
        assert_eq!(rate_body["error"]["code"], "RATE_LIMITED");

        let csrf = app
            .clone()
            .oneshot(Request::get("/csrf").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(csrf.status(), StatusCode::FORBIDDEN);
        let csrf_body: Value =
            serde_json::from_slice(&to_bytes(csrf.into_body(), 1024).await.unwrap()).unwrap();
        assert_eq!(csrf_body["error"]["code"], "CSRF_REJECTED");

        let creds = app
            .clone()
            .oneshot(Request::get("/creds").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(creds.status(), StatusCode::UNAUTHORIZED);
        let creds_body: Value =
            serde_json::from_slice(&to_bytes(creds.into_body(), 1024).await.unwrap()).unwrap();
        assert_eq!(creds_body["error"]["code"], "INVALID_CREDENTIALS");

        let conflict = app
            .clone()
            .oneshot(Request::get("/conflict").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(conflict.status(), StatusCode::CONFLICT);
        let conflict_body: Value =
            serde_json::from_slice(&to_bytes(conflict.into_body(), 1024).await.unwrap()).unwrap();
        assert_eq!(conflict_body["error"]["code"], "CONFLICT");

        let gw = with_contract(
            Router::new()
                .route(
                    "/gw-key",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::InvalidApiKey.response(ids)
                    }),
                )
                .route(
                    "/gw-revoked",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::KeyRevoked.response(ids)
                    }),
                )
                .route(
                    "/gw-scope",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::ScopeDenied.response(ids)
                    }),
                )
                .route(
                    "/gw-provider",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::ProviderDisabled.response(ids)
                    }),
                )
                .route(
                    "/gw-cap",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::UnsupportedCapability.response(ids)
                    }),
                )
                .route(
                    "/gw-conc",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::ConcurrencyLimited {
                            retry_after_secs: 2,
                        }
                        .response(ids)
                    }),
                )
                .route(
                    "/gw-up-err",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::UpstreamUnavailable.response(ids)
                    }),
                )
                .route(
                    "/gw-up-to",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::UpstreamTimeout.response(ids)
                    }),
                )
                .route(
                    "/gw-route",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::RouteDenied.response(ids)
                    }),
                )
                .route(
                    "/gw-model",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::ModelDenied.response(ids)
                    }),
                )
                .route(
                    "/gw-spend",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::SpendLimitExceeded.response(ids)
                    }),
                )
                .route(
                    "/gw-file-bad",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::MediaUrlInvalid.response(ids)
                    }),
                )
                .route(
                    "/gw-file-404",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::MediaUrlNotFound.response(ids)
                    }),
                )
                .route(
                    "/gw-file-403",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::MediaUrlForbidden.response(ids)
                    }),
                )
                .route(
                    "/gw-file-content",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::MediaUrlInvalidContent.response(ids)
                    }),
                )
                .route(
                    "/gw-file-unavail",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::MediaUrlUnavailable.response(ids)
                    }),
                )
                .route(
                    "/gw-quota",
                    get(|Extension(ids): Extension<RequestIds>| async move {
                        ApiError::QuotaExceeded {
                            retry_after_secs: 60,
                        }
                        .response(ids)
                    }),
                ),
            "test",
        );

        for (path, expected_status, expected_code) in [
            ("/gw-key", StatusCode::UNAUTHORIZED, "INVALID_API_KEY"),
            ("/gw-revoked", StatusCode::UNAUTHORIZED, "KEY_REVOKED"),
            ("/gw-scope", StatusCode::FORBIDDEN, "SCOPE_DENIED"),
            ("/gw-provider", StatusCode::FORBIDDEN, "PROVIDER_DISABLED"),
            ("/gw-route", StatusCode::FORBIDDEN, "ROUTE_DENIED"),
            ("/gw-model", StatusCode::FORBIDDEN, "MODEL_DENIED"),
            ("/gw-cap", StatusCode::BAD_REQUEST, "UNSUPPORTED_CAPABILITY"),
            (
                "/gw-spend",
                StatusCode::PAYMENT_REQUIRED,
                "SPEND_LIMIT_EXCEEDED",
            ),
            ("/gw-file-bad", StatusCode::BAD_REQUEST, "INVALID_FILE_URL"),
            (
                "/gw-file-404",
                StatusCode::UNPROCESSABLE_ENTITY,
                "FILE_URL_NOT_FOUND",
            ),
            (
                "/gw-file-403",
                StatusCode::UNPROCESSABLE_ENTITY,
                "FILE_URL_FORBIDDEN",
            ),
            (
                "/gw-file-content",
                StatusCode::UNPROCESSABLE_ENTITY,
                "FILE_URL_INVALID_CONTENT",
            ),
            (
                "/gw-file-unavail",
                StatusCode::FAILED_DEPENDENCY,
                "FILE_URL_UNAVAILABLE",
            ),
            (
                "/gw-up-err",
                StatusCode::BAD_GATEWAY,
                "UPSTREAM_UNAVAILABLE",
            ),
            ("/gw-up-to", StatusCode::GATEWAY_TIMEOUT, "UPSTREAM_TIMEOUT"),
        ] {
            let resp = gw
                .clone()
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), expected_status, "{path}");
            let body: Value =
                serde_json::from_slice(&to_bytes(resp.into_body(), 1024).await.unwrap()).unwrap();
            assert_eq!(body["error"]["code"], expected_code, "{path}");
        }

        let quota = gw
            .clone()
            .oneshot(Request::get("/gw-quota").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(quota.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(quota.headers()[header::RETRY_AFTER], "60");
        let quota_body: Value =
            serde_json::from_slice(&to_bytes(quota.into_body(), 1024).await.unwrap()).unwrap();
        assert_eq!(quota_body["error"]["code"], "QUOTA_EXCEEDED");

        let conc = gw
            .oneshot(Request::get("/gw-conc").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(conc.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(conc.headers()[header::RETRY_AFTER], "2");
        let conc_body: Value =
            serde_json::from_slice(&to_bytes(conc.into_body(), 1024).await.unwrap()).unwrap();
        assert_eq!(conc_body["error"]["code"], "CONCURRENCY_LIMIT_EXCEEDED");
    }
}
