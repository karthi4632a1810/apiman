use crate::auth::{
    audit::{AuditEntry, write_audit_tx},
    bootstrap::{clean_name, normalize_email, normalize_slug},
    http::{
        ApiJson, AuthState, AuthenticatedSession, DB_QUERY_TIMEOUT, attach_refreshed_cookie,
        authenticate_session, has_valid_csrf, load_org_access,
    },
    password::validate_new_password,
    rbac::{OrganizationPermission, OrganizationRole, PlatformRole, authorize_organization},
};
use apiman_shared::http::{ApiError, RequestIds};
use axum::{
    Extension, Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::FromRow;
use time::OffsetDateTime;
use tokio::time::timeout;
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListOrganizationsQuery {
    scope: Option<String>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateOrganizationRequest {
    name: String,
    slug: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateOrganizationRequest {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateOrganizationStatusRequest {
    status: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListMembersQuery {
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddMemberRequest {
    email: String,
    display_name: String,
    role: String,
    password: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateMemberRequest {
    role: Option<String>,
    status: Option<String>,
}

#[derive(Serialize)]
struct OrganizationItem {
    id: Uuid,
    name: String,
    slug: String,
    status: String,
    role: Option<OrganizationRole>,
    role_label: Option<&'static str>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

#[derive(Serialize)]
struct OrganizationListResponse {
    items: Vec<OrganizationItem>,
}

#[derive(Serialize)]
struct MemberItem {
    user_id: Uuid,
    email: String,
    display_name: String,
    user_status: String,
    platform_role: PlatformRole,
    role: OrganizationRole,
    role_label: &'static str,
    membership_status: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

#[derive(Serialize)]
struct MemberListResponse {
    items: Vec<MemberItem>,
}

#[derive(FromRow)]
struct OrgRow {
    id: Uuid,
    name: String,
    slug: String,
    status: String,
    role: Option<String>,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

#[derive(FromRow)]
struct MemberRow {
    user_id: Uuid,
    email: String,
    display_name: String,
    user_status: String,
    platform_role: String,
    role: String,
    membership_status: String,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

#[derive(FromRow)]
struct ExistingUserRow {
    id: Uuid,
    email: String,
    display_name: String,
    status: String,
    platform_role: String,
}

#[derive(FromRow)]
struct ExistingMemberLockRow {
    role: String,
    status: String,
}

pub(crate) fn clamp_limit(limit: Option<i64>) -> Result<i64, ()> {
    match limit {
        None => Ok(50),
        Some(val) if (1..=100).contains(&val) => Ok(val),
        Some(_) => Err(()),
    }
}

pub(crate) async fn require_org_permission(
    state: &AuthState,
    ids: RequestIds,
    session: &AuthenticatedSession,
    organization_id: Uuid,
    required: OrganizationPermission,
) -> Result<OrganizationRole, Response> {
    let row = match load_org_access(state.db.pool(), organization_id, session.user_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return Err(ApiError::Forbidden.response(ids)),
        Err(()) => return Err(ApiError::ServiceUnavailable.response(ids)),
    };
    authorize_organization(
        "active",
        Some(row.org_status.as_str()),
        row.membership_status.as_deref(),
        row.membership_role.as_deref(),
        required,
    )
    .ok_or_else(|| ApiError::Forbidden.response(ids))
}

pub(crate) async fn list_organizations(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    headers: HeaderMap,
    Query(query): Query<ListOrganizationsQuery>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    let Ok(limit) = clamp_limit(query.limit) else {
        return ApiError::BadRequest.response(ids);
    };
    let scope = query.scope.as_deref().unwrap_or("mine");

    let rows = match scope {
        "mine" => {
            timeout(
                DB_QUERY_TIMEOUT,
                sqlx::query_as::<_, OrgRow>(
                    "SELECT o.id, o.name, o.slug, o.status, m.role, o.created_at, o.updated_at
                     FROM organization_memberships AS m
                     JOIN organizations AS o ON o.id = m.organization_id
                     WHERE m.user_id = $1 AND m.status = 'active'
                     ORDER BY o.created_at ASC, o.id ASC
                     LIMIT $2",
                )
                .bind(session.user_id)
                .bind(limit)
                .fetch_all(state.db.pool()),
            )
            .await
        }
        "platform" => {
            if session.platform_role != PlatformRole::SuperAdmin {
                return ApiError::Forbidden.response(ids);
            }
            timeout(
                DB_QUERY_TIMEOUT,
                sqlx::query_as::<_, OrgRow>(
                    "SELECT o.id, o.name, o.slug, o.status, m.role, o.created_at, o.updated_at
                     FROM organizations AS o
                     LEFT JOIN organization_memberships AS m
                       ON m.organization_id = o.id AND m.user_id = $1 AND m.status = 'active'
                     ORDER BY o.created_at ASC, o.id ASC
                     LIMIT $2",
                )
                .bind(session.user_id)
                .bind(limit)
                .fetch_all(state.db.pool()),
            )
            .await
        }
        _ => return ApiError::BadRequest.response(ids),
    };

    let rows = match rows {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let items = rows
        .into_iter()
        .map(|row| {
            let parsed_role = row.role.as_deref().and_then(OrganizationRole::parse);
            OrganizationItem {
                id: row.id,
                name: row.name,
                slug: row.slug,
                status: row.status,
                role: parsed_role,
                role_label: parsed_role.map(OrganizationRole::display_name),
                created_at: row.created_at,
                updated_at: row.updated_at,
            }
        })
        .collect();

    let mut response = (StatusCode::OK, Json(OrganizationListResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn create_organization(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<CreateOrganizationRequest>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    if session.platform_role != PlatformRole::SuperAdmin {
        return ApiError::Forbidden.response(ids);
    }

    let Ok(name) = clean_name(&payload.name, "organization name") else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(slug) = normalize_slug(&payload.slug) else {
        return ApiError::BadRequest.response(ids);
    };

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let org: OrgRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, OrgRow>(
            "INSERT INTO organizations (name, slug, status)
             VALUES ($1, $2, 'active')
             RETURNING id, name, slug, status, 'owner'::text AS role, created_at, updated_at",
        )
        .bind(&name)
        .bind(&slug)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(err))
            if err.as_database_error().and_then(|e| e.code()).as_deref() == Some("23505") =>
        {
            return ApiError::Conflict.response(ids);
        }
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "INSERT INTO organization_memberships (organization_id, user_id, role, status)
                 VALUES ($1, $2, 'owner', 'active')",
            )
            .bind(org.id)
            .bind(session.user_id)
            .execute(&mut *tx),
        )
        .await,
        Ok(Ok(_))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let audit = AuditEntry::with_ids(
        ids,
        Some(org.id),
        Some(session.user_id),
        "organization.created",
        "organization",
        Some(org.id.to_string()),
        json!({ "slug": org.slug }),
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

    let item = OrganizationItem {
        id: org.id,
        name: org.name,
        slug: org.slug,
        status: org.status,
        role: Some(OrganizationRole::Owner),
        role_label: Some(OrganizationRole::Owner.display_name()),
        created_at: org.created_at,
        updated_at: org.updated_at,
    };
    let mut response = (StatusCode::CREATED, Json(item)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn update_organization(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<UpdateOrganizationRequest>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    let role = match require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::OrganizationManage,
    )
    .await
    {
        Ok(role) => role,
        Err(response) => return response,
    };
    let Ok(name) = clean_name(&payload.name, "organization name") else {
        return ApiError::BadRequest.response(ids);
    };

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let org: Option<OrgRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, OrgRow>(
            "UPDATE organizations
             SET name = $1, updated_at = now()
             WHERE id = $2
             RETURNING id, name, slug, status, NULL::text AS role, created_at, updated_at",
        )
        .bind(&name)
        .bind(organization_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(org) = org else {
        return ApiError::NotFound.response(ids);
    };

    let audit = AuditEntry::with_ids(
        ids,
        Some(org.id),
        Some(session.user_id),
        "organization.updated",
        "organization",
        Some(org.id.to_string()),
        json!({ "slug": org.slug }),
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

    let item = OrganizationItem {
        id: org.id,
        name: org.name,
        slug: org.slug,
        status: org.status,
        role: Some(role),
        role_label: Some(role.display_name()),
        created_at: org.created_at,
        updated_at: org.updated_at,
    };
    let mut response = (StatusCode::OK, Json(item)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn update_organization_status_platform(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<UpdateOrganizationStatusRequest>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    if session.platform_role != PlatformRole::SuperAdmin {
        return ApiError::Forbidden.response(ids);
    }
    if !matches!(payload.status.as_str(), "active" | "suspended") {
        return ApiError::BadRequest.response(ids);
    }

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let org: Option<OrgRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, OrgRow>(
            "UPDATE organizations
             SET status = $1, updated_at = now()
             WHERE id = $2
             RETURNING id, name, slug, status, NULL::text AS role, created_at, updated_at",
        )
        .bind(&payload.status)
        .bind(organization_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(org) = org else {
        return ApiError::NotFound.response(ids);
    };

    let audit = AuditEntry::with_ids(
        ids,
        Some(org.id),
        Some(session.user_id),
        "organization.status_changed",
        "organization",
        Some(org.id.to_string()),
        json!({ "status": org.status }),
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

    let item = OrganizationItem {
        id: org.id,
        name: org.name,
        slug: org.slug,
        status: org.status,
        role: None,
        role_label: None,
        created_at: org.created_at,
        updated_at: org.updated_at,
    };
    let mut response = (StatusCode::OK, Json(item)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn list_members(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
    Query(query): Query<ListMembersQuery>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    let Ok(limit) = clamp_limit(query.limit) else {
        return ApiError::BadRequest.response(ids);
    };
    if let Err(response) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::MembersRead,
    )
    .await
    {
        return response;
    }

    let rows = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, MemberRow>(
            "SELECT
                u.id AS user_id,
                u.email,
                u.display_name,
                u.status AS user_status,
                u.platform_role,
                m.role,
                m.status AS membership_status,
                m.created_at,
                m.updated_at
             FROM organization_memberships AS m
             JOIN users AS u ON u.id = m.user_id
             WHERE m.organization_id = $1
             ORDER BY m.created_at ASC, u.id ASC
             LIMIT $2",
        )
        .bind(organization_id)
        .bind(limit)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let items = rows
        .into_iter()
        .filter_map(|row| {
            let platform_role = PlatformRole::parse(&row.platform_role)?;
            let role = OrganizationRole::parse(&row.role)?;
            Some(MemberItem {
                user_id: row.user_id,
                email: row.email,
                display_name: row.display_name,
                user_status: row.user_status,
                platform_role,
                role,
                role_label: role.display_name(),
                membership_status: row.membership_status,
                created_at: row.created_at,
                updated_at: row.updated_at,
            })
        })
        .collect();

    let mut response = (StatusCode::OK, Json(MemberListResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn add_member(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
    ApiJson(mut payload): ApiJson<AddMemberRequest>,
) -> Response {
    let password = payload.password.take().map(Zeroizing::new);
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    let actor_role = match require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::MembersManage,
    )
    .await
    {
        Ok(role) => role,
        Err(response) => return response,
    };

    let Ok(email) = normalize_email(&payload.email) else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(display_name) = clean_name(&payload.display_name, "display name") else {
        return ApiError::BadRequest.response(ids);
    };
    let Some(requested_role) = OrganizationRole::parse(&payload.role) else {
        return ApiError::BadRequest.response(ids);
    };
    if !actor_role.can_manage_target_role(requested_role) {
        return ApiError::Forbidden.response(ids);
    }

    if let Some(ref pw) = password {
        if validate_new_password(pw).is_err() {
            return ApiError::BadRequest.response(ids);
        }
    }

    let existing_user: Option<ExistingUserRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ExistingUserRow>(
            "SELECT id, email, display_name, status, platform_role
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

    if existing_user.is_some() && password.is_some() {
        // Never allow an organization manager to set/overwrite a password on an existing account.
        return ApiError::Conflict.response(ids);
    }

    let new_password_hash = if existing_user.is_none() {
        match password {
            Some(pw) => match state.hasher.hash_password(pw).await {
                Ok(hash) => Some(hash),
                Err(_) => return ApiError::ServiceUnavailable.response(ids),
            },
            None => None,
        }
    } else {
        None
    };

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let target_user: ExistingUserRow = match existing_user {
        Some(user) => user,
        None => {
            let user_status = if new_password_hash.is_some() {
                "active"
            } else {
                "invited"
            };
            match timeout(
                DB_QUERY_TIMEOUT,
                sqlx::query_as::<_, ExistingUserRow>(
                    "INSERT INTO users (email, display_name, password_hash, status, platform_role, password_updated_at)
                     VALUES ($1, $2, $3, $4, 'user', CASE WHEN $3 IS NOT NULL THEN now() ELSE NULL END)
                     RETURNING id, email, display_name, status, platform_role",
                )
                .bind(&email)
                .bind(&display_name)
                .bind(new_password_hash.as_deref())
                .bind(user_status)
                .fetch_one(&mut *tx),
            )
            .await
            {
                Ok(Ok(row)) => row,
                Ok(Err(err))
                    if err.as_database_error().and_then(|e| e.code()).as_deref() == Some("23505") =>
                {
                    return ApiError::Conflict.response(ids);
                }
                Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
            }
        }
    };

    let membership_times: (OffsetDateTime, OffsetDateTime) = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as(
            "INSERT INTO organization_memberships (organization_id, user_id, role, status)
             VALUES ($1, $2, $3, 'active')
             RETURNING created_at, updated_at",
        )
        .bind(organization_id)
        .bind(target_user.id)
        .bind(&payload.role)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(times)) => times,
        Ok(Err(err))
            if err.as_database_error().and_then(|e| e.code()).as_deref() == Some("23505") =>
        {
            return ApiError::Conflict.response(ids);
        }
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "member.added",
        "organization_membership",
        Some(target_user.id.to_string()),
        json!({ "role": payload.role, "user_status": target_user.status }),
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

    let Some(platform_role) = PlatformRole::parse(&target_user.platform_role) else {
        return ApiError::Internal.response(ids);
    };

    let item = MemberItem {
        user_id: target_user.id,
        email: target_user.email,
        display_name: target_user.display_name,
        user_status: target_user.status,
        platform_role,
        role: requested_role,
        role_label: requested_role.display_name(),
        membership_status: "active".to_owned(),
        created_at: membership_times.0,
        updated_at: membership_times.1,
    };
    let mut response = (StatusCode::CREATED, Json(item)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn update_member(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, target_user_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<UpdateMemberRequest>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    let actor_role = match require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::MembersManage,
    )
    .await
    {
        Ok(role) => role,
        Err(response) => return response,
    };

    if payload.role.is_none() && payload.status.is_none() {
        return ApiError::BadRequest.response(ids);
    }

    let parsed_new_role = match payload.role.as_deref() {
        Some(raw) => match OrganizationRole::parse(raw) {
            Some(role) => Some(role),
            None => return ApiError::BadRequest.response(ids),
        },
        None => None,
    };
    if let Some(status) = payload.status.as_deref() {
        if !matches!(status, "active" | "disabled") {
            return ApiError::BadRequest.response(ids);
        }
    }

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    // Lock active owners first to keep concurrent last-owner checks linearizable.
    let active_owner_ids: Vec<Uuid> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT user_id
             FROM organization_memberships
             WHERE organization_id = $1 AND role = 'owner' AND status = 'active'
             ORDER BY user_id
             FOR UPDATE",
        )
        .bind(organization_id)
        .fetch_all(&mut *tx),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let current: Option<ExistingMemberLockRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ExistingMemberLockRow>(
            "SELECT role, status
             FROM organization_memberships
             WHERE organization_id = $1 AND user_id = $2
             FOR UPDATE",
        )
        .bind(organization_id)
        .bind(target_user_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let Some(current) = current else {
        return ApiError::NotFound.response(ids);
    };
    let Some(current_role) = OrganizationRole::parse(&current.role) else {
        return ApiError::Internal.response(ids);
    };

    if !actor_role.can_manage_target_role(current_role) {
        return ApiError::Forbidden.response(ids);
    }
    if let Some(new_role) = parsed_new_role {
        if !actor_role.can_manage_target_role(new_role) {
            return ApiError::Forbidden.response(ids);
        }
    }

    let next_role_str = payload.role.as_deref().unwrap_or(current.role.as_str());
    let next_status_str = payload.status.as_deref().unwrap_or(current.status.as_str());

    let was_active_owner = current.role == "owner" && current.status == "active";
    let stays_active_owner = next_role_str == "owner" && next_status_str == "active";
    if was_active_owner && !stays_active_owner && active_owner_ids.len() <= 1 {
        return ApiError::Conflict.response(ids);
    }

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "UPDATE organization_memberships
                 SET role = $1, status = $2, updated_at = now()
                 WHERE organization_id = $3 AND user_id = $4",
            )
            .bind(next_role_str)
            .bind(next_status_str)
            .bind(organization_id)
            .bind(target_user_id)
            .execute(&mut *tx),
        )
        .await,
        Ok(Ok(_))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let updated: MemberRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, MemberRow>(
            "SELECT
                u.id AS user_id,
                u.email,
                u.display_name,
                u.status AS user_status,
                u.platform_role,
                m.role,
                m.status AS membership_status,
                m.created_at,
                m.updated_at
             FROM organization_memberships AS m
             JOIN users AS u ON u.id = m.user_id
             WHERE m.organization_id = $1 AND m.user_id = $2",
        )
        .bind(organization_id)
        .bind(target_user_id)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "member.updated",
        "organization_membership",
        Some(target_user_id.to_string()),
        json!({ "role": next_role_str, "status": next_status_str }),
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

    let Some(platform_role) = PlatformRole::parse(&updated.platform_role) else {
        return ApiError::Internal.response(ids);
    };
    let Some(role) = OrganizationRole::parse(&updated.role) else {
        return ApiError::Internal.response(ids);
    };

    let item = MemberItem {
        user_id: updated.user_id,
        email: updated.email,
        display_name: updated.display_name,
        user_status: updated.user_status,
        platform_role,
        role,
        role_label: role.display_name(),
        membership_status: updated.membership_status,
        created_at: updated.created_at,
        updated_at: updated.updated_at,
    };
    let mut response = (StatusCode::OK, Json(item)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}
