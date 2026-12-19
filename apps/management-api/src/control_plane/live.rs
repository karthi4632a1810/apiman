use super::organizations::require_org_permission;
use crate::auth::{
    http::{AuthState, DB_QUERY_TIMEOUT, attach_refreshed_cookie, authenticate_session},
    rbac::{OrganizationPermission, authorize_organization},
};
use apiman_shared::http::{ApiError, RequestIds};
use axum::{
    Extension, Router,
    extract::{
        Path, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
    routing::get,
};
use sqlx::postgres::{PgListener, PgPoolOptions};
use tokio::{
    sync::{broadcast, watch},
    time::{Duration, timeout},
};
use uuid::Uuid;

type Feed = watch::Receiver<Option<broadcast::Sender<(Uuid, bool)>>>;

pub fn router(state: AuthState) -> Router {
    let (tx, feed) = watch::channel(None);
    // LISTEN needs a persistent connection, separate from the HTTP query pool.
    let options = state.db.pool().connect_options();
    tokio::spawn(async move {
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .connect_lazy_with((*options).clone());
        while !tx.is_closed() {
            if let Ok(mut listener) = PgListener::connect_with(&pool).await {
                if listener.listen("apiman_dashboard").await.is_ok() {
                    let (events, _) = broadcast::channel(2048);
                    tx.send_replace(Some(events.clone()));
                    loop {
                        let notification = tokio::select! {
                            _=tx.closed()=>return,
                            result=listener.try_recv()=>match result { Ok(Some(n))=>n,_=>break }
                        };
                        if let Some((org, kind)) = notification.payload().split_once(':') {
                            if let Ok(id) = Uuid::parse_str(org) {
                                let _ = events.send((id, kind == "catalog"));
                            }
                        }
                    }
                    // Drop this generation's sender so clients reconnect and refetch.
                    tx.send_replace(None);
                }
            }
            tracing::warn!(
                service = "management-api",
                "Dashboard notification listener disconnected; retrying"
            );
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
    Router::new()
        .route("/organizations/{organization_id}/live", get(upgrade))
        .with_state((state, feed))
}

async fn upgrade(
    State((state, feed)): State<(AuthState, Feed)>,
    Extension(ids): Extension<RequestIds>,
    Path(org): Path<Uuid>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, Response> {
    // The outer API middleware validates allowed origins. Require one here too.
    if !headers.contains_key(header::ORIGIN) {
        return Err(ApiError::CsrfRejected.response(ids));
    }
    let session = authenticate_session(&state, ids, &headers).await?;
    require_org_permission(
        &state,
        ids,
        &session,
        org,
        OrganizationPermission::UsageRead,
    )
    .await?;
    let events = feed
        .borrow()
        .as_ref()
        .map(|s| s.subscribe())
        .ok_or_else(|| ApiError::ServiceUnavailable.response(ids))?;
    let session_id = session.session_id;
    let mut response = ws
        .max_message_size(1024)
        .max_frame_size(1024)
        .on_upgrade(move |socket| stream(socket, events, state, org, session_id))
        .into_response();
    attach_refreshed_cookie(&mut response, &session);
    Ok(response)
}

// Heartbeats must not refresh idle sessions or retain raw session tokens.
async fn authorized(state: &AuthState, session: Uuid, org: Uuid) -> bool {
    let access = sqlx::query_as::<_, (String, String, String, String)>(
        "SELECT u.status, o.status, m.status, m.role
         FROM management_sessions s
         JOIN users u ON u.id = s.user_id
         JOIN organization_memberships m ON m.user_id = u.id
         JOIN organizations o ON o.id = m.organization_id
         WHERE s.id = $1 AND o.id = $2 AND s.revoked_at IS NULL
           AND s.idle_expires_at > now() AND s.absolute_expires_at > now()",
    )
    .bind(session)
    .bind(org)
    .fetch_one(state.db.pool());
    let Ok(Ok((user, organization, membership, role))) = timeout(DB_QUERY_TIMEOUT, access).await
    else {
        return false;
    };
    authorize_organization(
        &user,
        Some(&organization),
        Some(&membership),
        Some(&role),
        OrganizationPermission::UsageRead,
    )
    .is_some()
}

async fn stream(
    mut socket: WebSocket,
    mut events: broadcast::Receiver<(Uuid, bool)>,
    state: AuthState,
    org: Uuid,
    session: Uuid,
) {
    let mut heartbeat = tokio::time::interval(Duration::from_secs(15));
    let mut flush = tokio::time::interval(Duration::from_millis(750));
    heartbeat.tick().await;
    let mut pending = None;
    let mut awaiting_pong = false;
    let mut message = Message::Text("ready".into());
    loop {
        if !matches!(
            timeout(DB_QUERY_TIMEOUT, socket.send(message)).await,
            Ok(Ok(()))
        ) {
            return;
        }
        message = loop {
            tokio::select! {
                _ = heartbeat.tick() => {
                    if awaiting_pong || !authorized(&state, session, org).await {
                        return;
                    }
                    awaiting_pong = true;
                    break Message::Ping(Default::default());
                }
                item = events.recv() => match item {
                    Ok((id, catalog)) if id == org => {
                        pending = Some(catalog || pending.unwrap_or(false));
                    }
                    Ok(_) => (),
                    // Refetch all visible data if this subscription fell behind.
                    Err(broadcast::error::RecvError::Lagged(_)) => pending = Some(true),
                    Err(_) => return,
                },
                _ = flush.tick(), if pending.is_some() => {
                    let kind = if pending.take() == Some(true) { "catalog" } else { "traffic" };
                    break Message::Text(kind.into());
                }
                frame = socket.recv() => match frame {
                    Some(Ok(Message::Pong(_))) => awaiting_pong = false,
                    Some(Ok(Message::Ping(_))) => (),
                    _ => return,
                }
            }
        };
    }
}
