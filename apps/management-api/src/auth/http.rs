use super::{
    audit::{AuditEntry, write_audit_pool, write_audit_tx},
    bootstrap::normalize_email,
    config::AuthConfig,
    password::{MAX_PASSWORD_BYTES, PasswordHasher, PasswordVerifyError},
    rbac::{OrganizationPermission, OrganizationRole, PlatformRole, authorize_organization},
    throttle::LoginThrottle,
    tokens::{
        build_clear_cookie, build_session_cookie, derive_csrf_token, extract_session_cookie,
        generate_session_token, hash_session_token, verify_csrf_token,
    },
};
use crate::database::Database;
use apiman_shared::http::{ApiError, RequestIds};
use axum::{
    Extension, Json, Router,
    body::to_bytes,
    extract::{ConnectInfo, DefaultBodyLimit, FromRequest, Path, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use sqlx::{FromRow, Postgres, Transaction};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use time::{Duration as TimeDuration, OffsetDateTime};
use tokio::time::timeout;
use uuid::Uuid;
use zeroize::Zeroizing;

const MAX_JSON_BODY_BYTES: usize = 16_384;
pub(crate) const DB_QUERY_TIMEOUT: Duration = Duration::from_secs(5);
const CSRF_HEADER: &str = "x-csrf-token";

#[derive(Clone)]
pub struct AuthState {
    pub db: Database,
    pub config: Arc<AuthConfig>,
    pub hasher: PasswordHasher,
    pub throttle: Arc<LoginThrottle>,
}

impl AuthState {
    pub fn new(db: Database, config: AuthConfig) -> anyhow::Result<Self> {
        let throttle = LoginThrottle::new(
            config.login_max_attempts,
            config.login_window_secs,
            config.login_lockout_secs,
        );
        Ok(Self {
            db,
            config: Arc::new(config),
            hasher: PasswordHasher::new()?,
            throttle: Arc::new(throttle),
        })
    }
}

pub fn api_router(state: AuthState) -> Router {
    let security_state = state.clone();
    let control_state = state.clone();
    Router::new()
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/auth/me", get(me))
        .route("/auth/active-organization", post(set_active_organization))
        .route("/auth/sessions/revoke-all", post(revoke_all_sessions))
        .route(
            "/organizations/{organization_id}/access",
            get(get_organization_access),
        )
        .route(
            "/organizations/{organization_id}/members/{user_id}/sessions/revoke",
            post(revoke_member_sessions),
        )
        .with_state(state)
        .merge(crate::control_plane::router(control_state))
        .layer(DefaultBodyLimit::max(MAX_JSON_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            security_state,
            api_security_middleware,
        ))
}

pub(crate) struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = Response;

    async fn from_request(req: Request, _state: &S) -> Result<Self, Self::Rejection> {
        let ids = req
            .extensions()
            .get::<RequestIds>()
            .copied()
            .expect("RequestIds must be populated by shared HTTP contract");

        let is_json = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .is_some_and(|media_type| media_type.trim().eq_ignore_ascii_case("application/json"));

        if !is_json {
            return Err(ApiError::UnsupportedMediaType.response(ids));
        }

        let bytes = match to_bytes(req.into_body(), MAX_JSON_BODY_BYTES).await {
            Ok(bytes) => bytes,
            Err(_) => return Err(ApiError::PayloadTooLarge.response(ids)),
        };

        let parsed =
            serde_json::from_slice::<T>(&bytes).map_err(|_| ApiError::BadRequest.response(ids))?;
        Ok(Self(parsed))
    }
}

pub(crate) struct OptionalApiJson<T>(pub Option<T>);

impl<S, T> FromRequest<S> for OptionalApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = Response;

    async fn from_request(req: Request, _state: &S) -> Result<Self, Self::Rejection> {
        let ids = req
            .extensions()
            .get::<RequestIds>()
            .copied()
            .expect("RequestIds must be populated by shared HTTP contract");

        let content_type = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);

        let bytes = match to_bytes(req.into_body(), MAX_JSON_BODY_BYTES).await {
            Ok(bytes) => bytes,
            Err(_) => return Err(ApiError::PayloadTooLarge.response(ids)),
        };

        if bytes.is_empty() {
            if let Some(ct) = content_type.as_deref() {
                let is_json = ct
                    .split(';')
                    .next()
                    .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"));
                if !is_json {
                    return Err(ApiError::UnsupportedMediaType.response(ids));
                }
            }
            return Ok(Self(None));
        }

        let is_json = content_type
            .as_deref()
            .and_then(|value| value.split(';').next())
            .is_some_and(|media_type| media_type.trim().eq_ignore_ascii_case("application/json"));

        if !is_json {
            return Err(ApiError::UnsupportedMediaType.response(ids));
        }

        let parsed =
            serde_json::from_slice::<T>(&bytes).map_err(|_| ApiError::BadRequest.response(ids))?;
        Ok(Self(Some(parsed)))
    }
}

async fn api_security_middleware(
    State(state): State<AuthState>,
    request: Request,
    next: Next,
) -> Response {
    let ids = request
        .extensions()
        .get::<RequestIds>()
        .copied()
        .expect("RequestIds must be populated by shared HTTP contract");

    let method = request.method().clone();
    let origin = match request.headers().get(header::ORIGIN) {
        Some(value) => match value.to_str() {
            Ok(text) => Some(text.to_owned()),
            Err(_) => return ApiError::CsrfRejected.response(ids),
        },
        None => None,
    };

    if let Some(ref origin_value) = origin {
        if !state.config.is_origin_allowed(origin_value) {
            return ApiError::CsrfRejected.response(ids);
        }
    }

    if matches!(
        method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    ) {
        if let Some(sec_fetch_site) = request
            .headers()
            .get("sec-fetch-site")
            .and_then(|v| v.to_str().ok())
        {
            if sec_fetch_site.eq_ignore_ascii_case("cross-site") {
                return ApiError::CsrfRejected.response(ids);
            }
        }
    }

    let mut response = if method == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(request).await
    };

    let headers = response.headers_mut();
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::VARY, HeaderValue::from_static("Origin"));

    if let Some(origin_value) = origin {
        if let Ok(header_val) = HeaderValue::from_str(&origin_value) {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, header_val);
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                HeaderValue::from_static("true"),
            );
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, POST, PATCH, DELETE, OPTIONS"),
            );
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("Content-Type, X-CSRF-Token, X-Correlation-ID"),
            );
        }
    }

    response
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginRequest {
    email: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActiveOrganizationRequest {
    organization_id: Uuid,
}

#[derive(Serialize)]
struct AuthUserResponse {
    id: Uuid,
    email: String,
    display_name: String,
    platform_role: PlatformRole,
    platform_permissions: &'static [&'static str],
}

#[derive(Serialize)]
struct OrganizationMembershipResponse {
    organization_id: Uuid,
    organization_name: String,
    organization_slug: String,
    role: OrganizationRole,
    role_label: &'static str,
    permissions: Vec<&'static str>,
}

#[derive(Serialize)]
struct AuthSessionResponse {
    user: AuthUserResponse,
    active_organization_id: Option<Uuid>,
    organizations: Vec<OrganizationMembershipResponse>,
    csrf_token: String,
    #[serde(with = "time::serde::rfc3339")]
    idle_expires_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    absolute_expires_at: OffsetDateTime,
}

#[derive(Serialize)]
struct RevokeResponse {
    revoked_count: u64,
}

#[derive(Serialize)]
struct OrganizationSummary {
    id: Uuid,
    name: String,
    slug: String,
    status: String,
}

#[derive(Serialize)]
struct OrganizationAccessResponse {
    organization: OrganizationSummary,
    role: OrganizationRole,
    role_label: &'static str,
    permissions: Vec<&'static str>,
}

#[derive(FromRow)]
struct UserAuthRow {
    id: Uuid,
    email: String,
    display_name: String,
    password_hash: Option<String>,
    status: String,
    platform_role: String,
}

#[derive(FromRow)]
struct MembershipRow {
    organization_id: Uuid,
    organization_name: String,
    organization_slug: String,
    role: String,
}

#[derive(FromRow)]
struct SessionRow {
    session_id: Uuid,
    user_id: Uuid,
    active_organization_id: Option<Uuid>,
    last_seen_at: OffsetDateTime,
    idle_expires_at: OffsetDateTime,
    absolute_expires_at: OffsetDateTime,
    revoked_at: Option<OffsetDateTime>,
    email: String,
    display_name: String,
    user_status: String,
    platform_role: String,
}

pub(crate) struct AuthenticatedSession {
    pub session_id: Uuid,
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub platform_role: PlatformRole,
    pub active_organization_id: Option<Uuid>,
    pub idle_expires_at: OffsetDateTime,
    pub absolute_expires_at: OffsetDateTime,
    pub raw_token: Zeroizing<String>,
    pub refreshed_cookie: Option<String>,
}

#[derive(FromRow)]
pub(crate) struct OrgAccessRow {
    pub org_name: String,
    pub org_slug: String,
    pub org_status: String,
    pub membership_role: Option<String>,
    pub membership_status: Option<String>,
}

async fn login(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    ApiJson(mut payload): ApiJson<LoginRequest>,
) -> Response {
    let password = Zeroizing::new(std::mem::take(&mut payload.password));
    if password.is_empty()
        || password.len() > MAX_PASSWORD_BYTES
        || password.chars().any(char::is_control)
    {
        return ApiError::BadRequest.response(ids);
    }

    let Ok(email) = normalize_email(&payload.email) else {
        return ApiError::BadRequest.response(ids);
    };

    let email_hash = LoginThrottle::hash_email(&email);
    let ip_hash = peer.map(|Extension(ConnectInfo(addr))| LoginThrottle::hash_ip(addr.ip()));

    if let Err(retry_after_secs) = state.throttle.check(&email_hash, ip_hash) {
        let audit = AuditEntry::with_ids(
            ids,
            None,
            None,
            "auth.login_failed",
            "management_session",
            None,
            json!({ "reason": "throttled" }),
        );
        let _ = timeout(DB_QUERY_TIMEOUT, write_audit_pool(state.db.pool(), &audit)).await;
        return ApiError::TooManyRequests { retry_after_secs }.response(ids);
    }

    let user = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, UserAuthRow>(
            "SELECT id, email, display_name, password_hash, status, platform_role
             FROM users
             WHERE lower(email) = $1",
        )
        .bind(&email)
        .fetch_optional(state.db.pool()),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let candidate_hash = user.as_ref().and_then(|row| {
        (row.status == "active")
            .then_some(row.password_hash.as_ref())
            .flatten()
            .cloned()
    });

    let verified = match state.hasher.verify_password(password, candidate_hash).await {
        Ok(matched) => matched,
        Err(PasswordVerifyError::Busy | PasswordVerifyError::Internal) => {
            return ApiError::ServiceUnavailable.response(ids);
        }
    };

    if !verified {
        state.throttle.record_failure(email_hash, ip_hash);
        let audit = AuditEntry::with_ids(
            ids,
            None,
            None,
            "auth.login_failed",
            "management_session",
            None,
            json!({ "reason": "invalid_credentials" }),
        );
        let _ = timeout(DB_QUERY_TIMEOUT, write_audit_pool(state.db.pool(), &audit)).await;
        return ApiError::InvalidCredentials.response(ids);
    }

    let user = user.expect("verified login must have an active user record");
    let Some(platform_role) = PlatformRole::parse(&user.platform_role) else {
        return ApiError::Internal.response(ids);
    };
    state.throttle.clear_email(&email_hash);

    let memberships = match load_active_memberships(state.db.pool(), user.id).await {
        Ok(rows) => rows,
        Err(()) => return ApiError::ServiceUnavailable.response(ids),
    };
    let active_organization_id = memberships.first().map(|m| m.organization_id);

    let now = OffsetDateTime::now_utc();
    let idle_expires_at = now + TimeDuration::seconds(state.config.session_idle_secs);
    let absolute_expires_at = now + TimeDuration::seconds(state.config.session_absolute_secs);
    let (raw_token, token_hash) = generate_session_token();

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let rotated = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query(
            "UPDATE management_sessions
             SET revoked_at = $1, revocation_reason = 'rotated_on_login'
             WHERE user_id = $2 AND revoked_at IS NULL",
        )
        .bind(now)
        .bind(user.id)
        .execute(&mut *tx),
    )
    .await
    {
        Ok(Ok(res)) => res.rows_affected(),
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let session_id: Uuid = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "INSERT INTO management_sessions
                (user_id, active_organization_id, token_hash, created_at, last_seen_at, idle_expires_at, absolute_expires_at)
             VALUES ($1, $2, $3, $4, $4, $5, $6)
             RETURNING id",
        )
        .bind(user.id)
        .bind(active_organization_id)
        .bind(&token_hash[..])
        .bind(now)
        .bind(idle_expires_at)
        .bind(absolute_expires_at)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(id)) => id,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let audit = AuditEntry::with_ids(
        ids,
        active_organization_id,
        Some(user.id),
        "auth.login_succeeded",
        "management_session",
        Some(session_id.to_string()),
        json!({ "rotated_sessions": rotated }),
    );
    if !matches!(
        timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, &audit)).await,
        Ok(Ok(()))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let cookie = build_session_cookie(&raw_token, state.config.session_idle_secs, &state.config);
    let body = AuthSessionResponse {
        user: AuthUserResponse {
            id: user.id,
            email: user.email,
            display_name: user.display_name,
            platform_role,
            platform_permissions: platform_role.permissions(),
        },
        active_organization_id,
        organizations: memberships,
        csrf_token: derive_csrf_token(&raw_token, session_id),
        idle_expires_at,
        absolute_expires_at,
    };

    let mut response = (StatusCode::OK, Json(body)).into_response();
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
}

async fn me(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    build_session_response(&state, ids, &session).await
}

async fn logout(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }

    let now = OffsetDateTime::now_utc();
    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "UPDATE management_sessions
                 SET revoked_at = $1, revocation_reason = 'logout'
                 WHERE id = $2 AND revoked_at IS NULL",
            )
            .bind(now)
            .bind(session.session_id)
            .execute(&mut *tx),
        )
        .await,
        Ok(Ok(_))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let audit = AuditEntry::with_ids(
        ids,
        session.active_organization_id,
        Some(session.user_id),
        "auth.logout",
        "management_session",
        Some(session.session_id.to_string()),
        json!({}),
    );
    if !matches!(
        timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, &audit)).await,
        Ok(Ok(()))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let mut response = StatusCode::NO_CONTENT.into_response();
    attach_clear_cookie(&mut response, &state.config);
    response
}

async fn set_active_organization(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<ActiveOrganizationRequest>,
) -> Response {
    let mut session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }

    let authorized =
        match load_org_access(state.db.pool(), payload.organization_id, session.user_id).await {
            Ok(Some(row)) => authorize_organization(
                "active",
                Some(row.org_status.as_str()),
                row.membership_status.as_deref(),
                row.membership_role.as_deref(),
                OrganizationPermission::OrganizationRead,
            )
            .is_some(),
            Ok(None) => false,
            Err(()) => return ApiError::ServiceUnavailable.response(ids),
        };

    if !authorized {
        return ApiError::Forbidden.response(ids);
    }

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "UPDATE management_sessions
                 SET active_organization_id = $1
                 WHERE id = $2 AND revoked_at IS NULL",
            )
            .bind(payload.organization_id)
            .bind(session.session_id)
            .execute(&mut *tx),
        )
        .await,
        Ok(Ok(_))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let audit = AuditEntry::with_ids(
        ids,
        Some(payload.organization_id),
        Some(session.user_id),
        "auth.active_organization_changed",
        "management_session",
        Some(session.session_id.to_string()),
        json!({}),
    );
    if !matches!(
        timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, &audit)).await,
        Ok(Ok(()))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    session.active_organization_id = Some(payload.organization_id);
    build_session_response(&state, ids, &session).await
}

async fn revoke_all_sessions(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }

    let now = OffsetDateTime::now_utc();
    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let revoked_count =
        match revoke_user_sessions_tx(&mut tx, session.user_id, now, "user_revoke_all").await {
            Ok(count) => count,
            Err(()) => return ApiError::ServiceUnavailable.response(ids),
        };

    let audit = AuditEntry::with_ids(
        ids,
        session.active_organization_id,
        Some(session.user_id),
        "auth.sessions_revoked",
        "user",
        Some(session.user_id.to_string()),
        json!({ "revoked_count": revoked_count }),
    );
    if !matches!(
        timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, &audit)).await,
        Ok(Ok(()))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let mut response = (StatusCode::OK, Json(RevokeResponse { revoked_count })).into_response();
    attach_clear_cookie(&mut response, &state.config);
    response
}

async fn get_organization_access(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };

    let row = match load_org_access(state.db.pool(), organization_id, session.user_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return ApiError::Forbidden.response(ids),
        Err(()) => return ApiError::ServiceUnavailable.response(ids),
    };

    let Some(role) = authorize_organization(
        "active",
        Some(row.org_status.as_str()),
        row.membership_status.as_deref(),
        row.membership_role.as_deref(),
        OrganizationPermission::OrganizationRead,
    ) else {
        return ApiError::Forbidden.response(ids);
    };

    let body = OrganizationAccessResponse {
        organization: OrganizationSummary {
            id: organization_id,
            name: row.org_name,
            slug: row.org_slug,
            status: row.org_status,
        },
        role,
        role_label: role.display_name(),
        permissions: role.permissions(),
    };

    let mut response = (StatusCode::OK, Json(body)).into_response();
    if let Some(cookie) = session.refreshed_cookie.as_deref() {
        if let Ok(val) = HeaderValue::from_str(cookie) {
            response.headers_mut().insert(header::SET_COOKIE, val);
        }
    }
    response
}

async fn revoke_member_sessions(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, target_user_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }

    let actor_row = match load_org_access(state.db.pool(), organization_id, session.user_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return ApiError::Forbidden.response(ids),
        Err(()) => return ApiError::ServiceUnavailable.response(ids),
    };

    let Some(actor_role) = authorize_organization(
        "active",
        Some(actor_row.org_status.as_str()),
        actor_row.membership_status.as_deref(),
        actor_row.membership_role.as_deref(),
        OrganizationPermission::MembersManage,
    ) else {
        return ApiError::Forbidden.response(ids);
    };

    let target_membership_role: Option<String> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT role
             FROM organization_memberships
             WHERE organization_id = $1 AND user_id = $2",
        )
        .bind(organization_id)
        .bind(target_user_id)
        .fetch_optional(state.db.pool()),
    )
    .await
    {
        Ok(Ok(role)) => role,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let Some(target_role) = target_membership_role
        .as_deref()
        .and_then(OrganizationRole::parse)
    else {
        return ApiError::Forbidden.response(ids);
    };

    if !actor_role.can_manage_target_role(target_role) {
        return ApiError::Forbidden.response(ids);
    }

    let now = OffsetDateTime::now_utc();
    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let revoked_count =
        match revoke_user_sessions_tx(&mut tx, target_user_id, now, "admin_revoked").await {
            Ok(count) => count,
            Err(()) => return ApiError::ServiceUnavailable.response(ids),
        };

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "auth.member_sessions_revoked",
        "user",
        Some(target_user_id.to_string()),
        json!({ "revoked_count": revoked_count }),
    );
    if !matches!(
        timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, &audit)).await,
        Ok(Ok(()))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let mut response = (StatusCode::OK, Json(RevokeResponse { revoked_count })).into_response();
    if target_user_id == session.user_id {
        attach_clear_cookie(&mut response, &state.config);
    } else if let Some(cookie) = session.refreshed_cookie.as_deref() {
        if let Ok(val) = HeaderValue::from_str(cookie) {
            response.headers_mut().insert(header::SET_COOKIE, val);
        }
    }
    response
}

pub(crate) async fn authenticate_session(
    state: &AuthState,
    ids: RequestIds,
    headers: &HeaderMap,
) -> Result<AuthenticatedSession, Response> {
    let Some(raw_token) = extract_session_cookie(headers) else {
        return Err(ApiError::Unauthorized.response(ids));
    };
    let Some(token_hash) = hash_session_token(&raw_token) else {
        return Err(unauthorized_with_clear_cookie(ids, &state.config));
    };

    let row = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, SessionRow>(
            "SELECT
                s.id AS session_id,
                s.user_id,
                s.active_organization_id,
                s.last_seen_at,
                s.idle_expires_at,
                s.absolute_expires_at,
                s.revoked_at,
                u.email,
                u.display_name,
                u.status AS user_status,
                u.platform_role
             FROM management_sessions AS s
             JOIN users AS u ON u.id = s.user_id
             WHERE s.token_hash = $1",
        )
        .bind(&token_hash[..])
        .fetch_optional(state.db.pool()),
    )
    .await
    {
        Ok(Ok(Some(row))) => row,
        Ok(Ok(None)) => return Err(unauthorized_with_clear_cookie(ids, &state.config)),
        Ok(Err(_)) | Err(_) => return Err(ApiError::ServiceUnavailable.response(ids)),
    };

    let now = OffsetDateTime::now_utc();
    let active = row.revoked_at.is_none()
        && row.user_status == "active"
        && row.idle_expires_at > now
        && row.absolute_expires_at > now;

    if !active {
        return Err(unauthorized_with_clear_cookie(ids, &state.config));
    }

    let Some(platform_role) = PlatformRole::parse(&row.platform_role) else {
        return Err(ApiError::Internal.response(ids));
    };

    let mut idle_expires_at = row.idle_expires_at;
    let mut refreshed_cookie = None;
    let renew_threshold = TimeDuration::seconds(state.config.session_renew_interval_secs);

    if now - row.last_seen_at >= renew_threshold && row.idle_expires_at < row.absolute_expires_at {
        let candidate_idle = (now + TimeDuration::seconds(state.config.session_idle_secs))
            .min(row.absolute_expires_at);
        if candidate_idle > row.idle_expires_at {
            match timeout(
                DB_QUERY_TIMEOUT,
                sqlx::query(
                    "UPDATE management_sessions
                     SET last_seen_at = $1, idle_expires_at = $2
                     WHERE id = $3 AND revoked_at IS NULL",
                )
                .bind(now)
                .bind(candidate_idle)
                .bind(row.session_id)
                .execute(state.db.pool()),
            )
            .await
            {
                Ok(Ok(res)) if res.rows_affected() == 1 => {
                    idle_expires_at = candidate_idle;
                    let remaining = (idle_expires_at - now).whole_seconds().max(1);
                    refreshed_cookie =
                        Some(build_session_cookie(&raw_token, remaining, &state.config));
                }
                Ok(Ok(_)) => return Err(unauthorized_with_clear_cookie(ids, &state.config)),
                Ok(Err(_)) | Err(_) => return Err(ApiError::ServiceUnavailable.response(ids)),
            }
        }
    }

    Ok(AuthenticatedSession {
        session_id: row.session_id,
        user_id: row.user_id,
        email: row.email,
        display_name: row.display_name,
        platform_role,
        active_organization_id: row.active_organization_id,
        idle_expires_at,
        absolute_expires_at: row.absolute_expires_at,
        raw_token,
        refreshed_cookie,
    })
}

async fn build_session_response(
    state: &AuthState,
    ids: RequestIds,
    session: &AuthenticatedSession,
) -> Response {
    let memberships = match load_active_memberships(state.db.pool(), session.user_id).await {
        Ok(rows) => rows,
        Err(()) => return ApiError::ServiceUnavailable.response(ids),
    };

    let active_organization_id = session
        .active_organization_id
        .filter(|id| memberships.iter().any(|m| m.organization_id == *id))
        .or_else(|| memberships.first().map(|m| m.organization_id));

    let body = AuthSessionResponse {
        user: AuthUserResponse {
            id: session.user_id,
            email: session.email.clone(),
            display_name: session.display_name.clone(),
            platform_role: session.platform_role,
            platform_permissions: session.platform_role.permissions(),
        },
        active_organization_id,
        organizations: memberships,
        csrf_token: derive_csrf_token(&session.raw_token, session.session_id),
        idle_expires_at: session.idle_expires_at,
        absolute_expires_at: session.absolute_expires_at,
    };

    let mut response = (StatusCode::OK, Json(body)).into_response();
    if let Some(cookie) = session.refreshed_cookie.as_deref() {
        if let Ok(value) = HeaderValue::from_str(cookie) {
            response.headers_mut().insert(header::SET_COOKIE, value);
        }
    }
    response
}

pub(crate) fn has_valid_csrf(headers: &HeaderMap, session: &AuthenticatedSession) -> bool {
    let mut values = headers.get_all(CSRF_HEADER).iter();
    let Some(first) = values.next() else {
        return false;
    };
    if values.next().is_some() {
        return false;
    }
    let Ok(provided) = first.to_str() else {
        return false;
    };
    verify_csrf_token(&session.raw_token, session.session_id, provided)
}

fn unauthorized_with_clear_cookie(ids: RequestIds, config: &AuthConfig) -> Response {
    let mut response = ApiError::Unauthorized.response(ids);
    attach_clear_cookie(&mut response, config);
    response
}

fn attach_clear_cookie(response: &mut Response, config: &AuthConfig) {
    let clear = build_clear_cookie(config);
    if let Ok(value) = HeaderValue::from_str(&clear) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
}

async fn load_active_memberships(
    pool: &sqlx::PgPool,
    user_id: Uuid,
) -> Result<Vec<OrganizationMembershipResponse>, ()> {
    let rows = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, MembershipRow>(
            "SELECT
                o.id AS organization_id,
                o.name AS organization_name,
                o.slug AS organization_slug,
                m.role
             FROM organization_memberships AS m
             JOIN organizations AS o ON o.id = m.organization_id
             WHERE m.user_id = $1
               AND m.status = 'active'
               AND o.status = 'active'
             ORDER BY m.created_at ASC, o.id ASC",
        )
        .bind(user_id)
        .fetch_all(pool),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return Err(()),
    };

    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let role = OrganizationRole::parse(&row.role)?;
            Some(OrganizationMembershipResponse {
                organization_id: row.organization_id,
                organization_name: row.organization_name,
                organization_slug: row.organization_slug,
                role,
                role_label: role.display_name(),
                permissions: role.permissions(),
            })
        })
        .collect())
}

pub(crate) fn attach_refreshed_cookie(response: &mut Response, session: &AuthenticatedSession) {
    if let Some(cookie) = session.refreshed_cookie.as_deref() {
        if let Ok(value) = HeaderValue::from_str(cookie) {
            response.headers_mut().insert(header::SET_COOKIE, value);
        }
    }
}

pub(crate) async fn load_org_access(
    pool: &sqlx::PgPool,
    organization_id: Uuid,
    user_id: Uuid,
) -> Result<Option<OrgAccessRow>, ()> {
    match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, OrgAccessRow>(
            "SELECT
                o.name AS org_name,
                o.slug AS org_slug,
                o.status AS org_status,
                m.role AS membership_role,
                m.status AS membership_status
             FROM organizations AS o
             LEFT JOIN organization_memberships AS m
               ON m.organization_id = o.id AND m.user_id = $2
             WHERE o.id = $1",
        )
        .bind(organization_id)
        .bind(user_id)
        .fetch_optional(pool),
    )
    .await
    {
        Ok(Ok(row)) => Ok(row),
        Ok(Err(_)) | Err(_) => Err(()),
    }
}

async fn revoke_user_sessions_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    now: OffsetDateTime,
    reason: &'static str,
) -> Result<u64, ()> {
    match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query(
            "UPDATE management_sessions
             SET revoked_at = $1, revocation_reason = $2
             WHERE user_id = $3 AND revoked_at IS NULL",
        )
        .bind(now)
        .bind(reason)
        .bind(user_id)
        .execute(&mut **tx),
    )
    .await
    {
        Ok(Ok(res)) => Ok(res.rows_affected()),
        Ok(Err(_)) | Err(_) => Err(()),
    }
}
