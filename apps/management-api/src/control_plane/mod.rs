pub mod analytics;
pub mod applications;
mod assistant_copilot;
mod assistant_memory;
pub mod audit;
mod connected_apps;
mod documents;
pub mod keys;
mod live;
pub mod organizations;
pub mod policies;
pub mod providers;
mod wati;

use crate::auth::AuthState;
use axum::{
    Router,
    routing::{get, patch, post},
};

pub fn router(state: AuthState) -> Router {
    Router::new().route("/organizations/{organization_id}/assistant/memory",post(assistant_memory::memory))
        .route("/organizations/{organization_id}/wati/documents",post(documents::documents))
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
            get(applications::get_application)
                .patch(applications::update_application)
                .delete(applications::delete_application),
        )
        .route(
            "/organizations/{organization_id}/applications/{application_id}/restore",
            post(applications::restore_application),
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
            "/organizations/{organization_id}/applications/{application_id}/services",
            get(applications::list_application_services)
                .put(applications::set_application_services),
        )
        .route(
            "/organizations/{organization_id}/services",
            get(applications::list_organization_services),
        )
        .route(
            "/organizations/{organization_id}/services/{provider_id}/applications",
            get(applications::list_service_applications),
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
        .route(
            "/organizations/{organization_id}/audit-activity",
            get(audit::get_audit_activity_summary).post(audit::record_audit_activity),
        )
        .with_state(state.clone())
        .merge(providers::router(state.clone()))
        .merge(policies::router(state.clone()))
        .merge(wati::router(state.clone()))
        .merge(live::router(state.clone()))
        .merge(analytics::router(state.clone()))
        .merge(connected_apps::router(state))
}
