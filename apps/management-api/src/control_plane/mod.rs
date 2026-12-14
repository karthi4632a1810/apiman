pub mod applications;
pub mod audit;
pub mod keys;
pub mod organizations;
pub mod policies;
pub mod providers;

use crate::auth::AuthState;
use axum::{
    Router,
    routing::{get, patch, post},
};

pub fn router(state: AuthState) -> Router {
    Router::new()
        .route(
            "/organizations",
            get(organizations::list_organizations).post(organizations::create_organization),
        )
        .route(
            "/organizations/{organization_id}",
            patch(organizations::update_organization),
        )
        .route(
            "/platform/organizations/{organization_id}/status",
            patch(organizations::update_organization_status_platform),
        )
        .route(
            "/organizations/{organization_id}/members",
            get(organizations::list_members).post(organizations::add_member),
        )
        .route(
            "/organizations/{organization_id}/members/{user_id}",
            patch(organizations::update_member),
        )
        .route(
            "/organizations/{organization_id}/applications",
            get(applications::list_applications).post(applications::create_application),
        )
        .route(
            "/organizations/{organization_id}/applications/{application_id}",
            get(applications::get_application).patch(applications::update_application),
        )
        .route(
            "/organizations/{organization_id}/applications/{application_id}/environments",
            get(applications::list_environments).post(applications::create_environment),
        )
        .route(
            "/organizations/{organization_id}/applications/{application_id}/environments/{environment_id}",
            patch(applications::update_environment),
        )
        .route(
            "/organizations/{organization_id}/applications/{application_id}/keys",
            get(applications::list_keys).post(applications::issue_key),
        )
        .route(
            "/organizations/{organization_id}/keys/{key_id}/rotate",
            post(applications::rotate_key),
        )
        .route(
            "/organizations/{organization_id}/keys/{key_id}/revoke",
            post(applications::revoke_key),
        )
        .route(
            "/organizations/{organization_id}/audit-logs",
            get(audit::list_audit_logs),
        )
        .with_state(state.clone())
        .merge(providers::router(state.clone()))
        .merge(policies::router(state))
}
