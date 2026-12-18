use crate::{
    dragonfly::{DragonflyClient, LimitDecision, LimitKind, RateQuotaCheck},
    proxy::DB_QUERY_TIMEOUT,
};
use apiman_shared::http::ApiError;
use axum::http::Method;
use serde_json::Value;
use sqlx::{FromRow, PgPool};
use time::OffsetDateTime;
use tokio::time::timeout;
use uuid::Uuid;

const RESERVATION_TTL_SECS: i64 = 300;

#[derive(FromRow)]
struct AccessPolicyRow {
    allowed_modes: Vec<String>,
    allowed_methods: Vec<String>,
    allowed_routes: Value,
    denied_routes: Value,
    allowed_models: Value,
    denied_models: Value,
}

#[derive(Clone, Debug, FromRow)]
pub struct UsagePolicyRecord {
    pub id: Uuid,
    pub requests_per_second: Option<i32>,
    pub requests_per_minute: Option<i32>,
    pub requests_per_hour: Option<i32>,
    pub daily_request_limit: Option<i64>,
    pub monthly_request_limit: Option<i64>,
    pub monthly_budget_microusd: Option<i64>,
    pub estimated_request_cost_microusd: i64,
    pub input_token_cost_microusd_per_1k: i64,
    pub output_token_cost_microusd_per_1k: i64,
}

#[derive(Clone, Debug)]
pub struct BudgetReservationHandle {
    pub reservation_id: Uuid,
    pub usage_policy_id: Uuid,
    pub period_month: String,
    pub reserved_microusd: i64,
    pub input_token_cost_microusd_per_1k: i64,
    pub output_token_cost_microusd_per_1k: i64,
}

#[derive(Clone, Copy, Debug)]
pub enum BudgetOutcome {
    SettledExact {
        prompt_tokens: u64,
        completion_tokens: u64,
    },
    SettledEstimated,
    Released,
}

#[allow(clippy::too_many_arguments)]
pub async fn evaluate_access_policy(
    pool: &PgPool,
    organization_id: Uuid,
    application_id: Uuid,
    connection_id: Uuid,
    mode: &str,
    method: &Method,
    route_path: &str,
    model: Option<&str>,
) -> Result<(), ApiError> {
    let row: Option<AccessPolicyRow> = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, AccessPolicyRow>(
            "SELECT
                allowed_modes, allowed_methods,
                allowed_routes, denied_routes,
                allowed_models, denied_models
             FROM access_policies
             WHERE organization_id = $1
               AND application_id = $2
               AND provider_connection_id = $3
               AND status = 'active'",
        )
        .bind(organization_id)
        .bind(application_id)
        .bind(connection_id)
        .fetch_optional(pool),
    )
    .await
    .map_err(|_| ApiError::ServiceUnavailable)?
    .map_err(|_| ApiError::ServiceUnavailable)?;

    let Some(policy) = row else {
        return Ok(());
    };

    evaluate_access_policy_rules(&policy, mode, method.as_str(), route_path, model)
}

fn evaluate_access_policy_rules(
    policy: &AccessPolicyRow,
    mode: &str,
    method: &str,
    route_path: &str,
    model: Option<&str>,
) -> Result<(), ApiError> {
    if !policy.allowed_modes.iter().any(|m| m == mode) {
        return Err(ApiError::RouteDenied);
    }
    if !policy
        .allowed_methods
        .iter()
        .any(|m| m.eq_ignore_ascii_case(method))
    {
        return Err(ApiError::MethodNotAllowed);
    }

    let normalized_route = normalize_route_for_match(route_path);
    let denied_routes = json_string_slice(&policy.denied_routes);
    if denied_routes
        .iter()
        .any(|pat| matches_pattern(pat, &normalized_route))
    {
        return Err(ApiError::RouteDenied);
    }
    let allowed_routes = json_string_slice(&policy.allowed_routes);
    if !allowed_routes.is_empty()
        && !allowed_routes
            .iter()
            .any(|pat| matches_pattern(pat, &normalized_route))
    {
        return Err(ApiError::RouteDenied);
    }

    let denied_models = json_string_slice(&policy.denied_models);
    let allowed_models = json_string_slice(&policy.allowed_models);
    if let Some(model_name) = model {
        let stripped = model_name.strip_prefix("models/").unwrap_or(model_name);
        if denied_models
            .iter()
            .any(|pat| matches_pattern(pat, model_name) || matches_pattern(pat, stripped))
        {
            return Err(ApiError::ModelDenied);
        }
        if !allowed_models.is_empty()
            && !allowed_models
                .iter()
                .any(|pat| matches_pattern(pat, model_name) || matches_pattern(pat, stripped))
        {
            return Err(ApiError::ModelDenied);
        }
    }

    Ok(())
}

pub fn extract_transparent_model(body: &[u8]) -> Option<String> {
    let val: Value = serde_json::from_slice(body).ok()?;
    val.get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .map(str::to_owned)
}

pub async fn load_applicable_usage_policies(
    pool: &PgPool,
    organization_id: Uuid,
    key_id: Uuid,
    application_id: Uuid,
    connection_id: Uuid,
    wati_operation: Option<&str>,
) -> Result<Vec<UsagePolicyRecord>, ApiError> {
    timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, UsagePolicyRecord>(
            "SELECT
                id,
                requests_per_second,
                requests_per_minute,
                requests_per_hour,
                daily_request_limit,
                monthly_request_limit,
                monthly_budget_microusd,
                estimated_request_cost_microusd,
                input_token_cost_microusd_per_1k,
                output_token_cost_microusd_per_1k
             FROM usage_policies
             WHERE organization_id = $1
               AND status = 'active'
               AND (
                    (scope_type = 'api_key' AND scope_id = $2)
                 OR (scope_type = 'application' AND scope_id = $3)
                 OR (scope_type = 'provider_connection' AND scope_id = $4)
                 OR (
                     scope_type = 'application_service'
                     AND scope_id IN (
                         SELECT aps.id
                         FROM application_services AS aps
                         JOIN provider_connections AS pc
                           ON pc.id = $4
                          AND pc.organization_id = $1
                         WHERE aps.organization_id = $1
                           AND aps.application_id = $3
                           AND aps.provider_id = pc.provider_id
                           AND aps.status = 'active'
                     )
                 )
                 OR (
                     scope_type = 'application_provider_connection'
                     AND scope_id IN (
                         SELECT apc.id
                         FROM application_provider_connections AS apc
                         WHERE apc.organization_id = $1
                           AND apc.application_id = $3
                           AND apc.provider_connection_id = $4
                           AND apc.status = 'active'
                     )
                 )
               )
             UNION ALL
             SELECT id, NULL::integer, requests_per_minute, NULL::integer, NULL::bigint,
                    NULL::bigint, NULL::bigint, 0::bigint, 0::bigint, 0::bigint
             FROM wati_endpoint_limits
             WHERE organization_id = $1 AND application_id = $3 AND operation = $5
             ORDER BY id ASC",
        )
        .bind(organization_id)
        .bind(key_id)
        .bind(application_id)
        .bind(connection_id)
        .bind(wati_operation)
        .fetch_all(pool),
    )
    .await
    .map_err(|_| ApiError::ServiceUnavailable)?
    .map_err(|_| ApiError::ServiceUnavailable)
}

pub async fn enforce_dragonfly_limits(
    dragonfly: Option<&DragonflyClient>,
    policies: &[UsagePolicyRecord],
    now: OffsetDateTime,
) -> Result<(), ApiError> {
    let checks = build_rate_quota_checks(policies, now);
    if checks.is_empty() {
        return Ok(());
    }

    let Some(client) = dragonfly else {
        return Err(ApiError::ServiceUnavailable);
    };
    let decision = client
        .check_and_increment_limits(&checks)
        .await
        .map_err(|_| ApiError::ServiceUnavailable)?;

    match decision {
        LimitDecision::Allowed => Ok(()),
        LimitDecision::Rejected {
            kind: LimitKind::RateLimit,
            retry_after_secs,
        } => Err(ApiError::TooManyRequests { retry_after_secs }),
        LimitDecision::Rejected {
            kind: LimitKind::Quota,
            retry_after_secs,
        } => Err(ApiError::QuotaExceeded { retry_after_secs }),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn reserve_budgets(
    pool: &PgPool,
    policies: &[UsagePolicyRecord],
    organization_id: Uuid,
    request_id: Uuid,
    application_id: Uuid,
    api_key_id: Uuid,
    connection_id: Uuid,
    input_bytes_hint: usize,
    max_tokens_hint: Option<u32>,
) -> Result<Vec<BudgetReservationHandle>, ApiError> {
    let budget_policies: Vec<&UsagePolicyRecord> = policies
        .iter()
        .filter(|p| p.monthly_budget_microusd.is_some())
        .collect();
    if budget_policies.is_empty() {
        return Ok(Vec::new());
    }

    let now = OffsetDateTime::now_utc();
    let period_month = format!("{:04}-{:02}", now.year(), u8::from(now.month()));

    let mut tx = timeout(DB_QUERY_TIMEOUT, pool.begin())
        .await
        .map_err(|_| ApiError::ServiceUnavailable)?
        .map_err(|_| ApiError::ServiceUnavailable)?;

    let mut handles = Vec::with_capacity(budget_policies.len());
    for pol in budget_policies {
        let monthly_limit = pol.monthly_budget_microusd.unwrap_or(0);
        let reserve_microusd = compute_reservation_amount(pol, input_bytes_hint, max_tokens_hint);

        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "INSERT INTO budget_periods (organization_id, usage_policy_id, period_month)
                 VALUES ($1, $2, $3)
                 ON CONFLICT (usage_policy_id, period_month) DO NOTHING",
            )
            .bind(organization_id)
            .bind(pol.id)
            .bind(&period_month)
            .execute(&mut *tx),
        )
        .await
        .map_err(|_| ApiError::ServiceUnavailable)?
        .map_err(|_| ApiError::ServiceUnavailable)?;

        let (mut reserved_microusd, settled_microusd): (i64, i64) = timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query_as::<_, (i64, i64)>(
                "SELECT reserved_microusd, settled_microusd
                 FROM budget_periods
                 WHERE usage_policy_id = $1 AND period_month = $2
                 FOR UPDATE",
            )
            .bind(pol.id)
            .bind(&period_month)
            .fetch_one(&mut *tx),
        )
        .await
        .map_err(|_| ApiError::ServiceUnavailable)?
        .map_err(|_| ApiError::ServiceUnavailable)?;

        let reclaimed: i64 = timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query_scalar(
                "WITH expired AS (
                    UPDATE budget_reservations
                    SET status = 'expired', actual_microusd = 0, reconciled_at = now()
                    WHERE usage_policy_id = $1
                      AND period_month = $2
                      AND status = 'reserved'
                      AND expires_at <= now()
                    RETURNING reserved_microusd
                )
                SELECT COALESCE(SUM(reserved_microusd), 0)::bigint FROM expired",
            )
            .bind(pol.id)
            .bind(&period_month)
            .fetch_one(&mut *tx),
        )
        .await
        .map_err(|_| ApiError::ServiceUnavailable)?
        .map_err(|_| ApiError::ServiceUnavailable)?;

        if reclaimed > 0 {
            reserved_microusd = reserved_microusd.saturating_sub(reclaimed).max(0);
            timeout(
                DB_QUERY_TIMEOUT,
                sqlx::query(
                    "UPDATE budget_periods
                     SET reserved_microusd = $1, updated_at = now()
                     WHERE usage_policy_id = $2 AND period_month = $3",
                )
                .bind(reserved_microusd)
                .bind(pol.id)
                .bind(&period_month)
                .execute(&mut *tx),
            )
            .await
            .map_err(|_| ApiError::ServiceUnavailable)?
            .map_err(|_| ApiError::ServiceUnavailable)?;
        }

        let projected = settled_microusd
            .saturating_add(reserved_microusd)
            .saturating_add(reserve_microusd);
        if projected > monthly_limit {
            return Err(ApiError::SpendLimitExceeded);
        }

        let new_reserved = reserved_microusd.saturating_add(reserve_microusd);
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "UPDATE budget_periods
                 SET reserved_microusd = $1, updated_at = now()
                 WHERE usage_policy_id = $2 AND period_month = $3",
            )
            .bind(new_reserved)
            .bind(pol.id)
            .bind(&period_month)
            .execute(&mut *tx),
        )
        .await
        .map_err(|_| ApiError::ServiceUnavailable)?
        .map_err(|_| ApiError::ServiceUnavailable)?;

        let reservation_id: Uuid = timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query_scalar(
                "INSERT INTO budget_reservations (
                    organization_id, usage_policy_id, period_month, request_id,
                    application_id, api_key_id, provider_connection_id,
                    reserved_microusd, status, expires_at
                 )
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'reserved', now() + make_interval(secs => $9::double precision))
                 RETURNING id",
            )
            .bind(organization_id)
            .bind(pol.id)
            .bind(&period_month)
            .bind(request_id)
            .bind(application_id)
            .bind(api_key_id)
            .bind(connection_id)
            .bind(reserve_microusd)
            .bind(RESERVATION_TTL_SECS as f64)
            .fetch_one(&mut *tx),
        )
        .await
        .map_err(|_| ApiError::ServiceUnavailable)?
        .map_err(|_| ApiError::ServiceUnavailable)?;

        handles.push(BudgetReservationHandle {
            reservation_id,
            usage_policy_id: pol.id,
            period_month: period_month.clone(),
            reserved_microusd: reserve_microusd,
            input_token_cost_microusd_per_1k: pol.input_token_cost_microusd_per_1k,
            output_token_cost_microusd_per_1k: pol.output_token_cost_microusd_per_1k,
        });
    }

    timeout(DB_QUERY_TIMEOUT, tx.commit())
        .await
        .map_err(|_| ApiError::ServiceUnavailable)?
        .map_err(|_| ApiError::ServiceUnavailable)?;

    Ok(handles)
}

pub async fn reconcile_budgets(
    pool: &PgPool,
    handles: &[BudgetReservationHandle],
    outcome: BudgetOutcome,
) {
    if handles.is_empty() {
        return;
    }
    let Ok(Ok(mut tx)) = timeout(DB_QUERY_TIMEOUT, pool.begin()).await else {
        tracing::warn!(
            service = "gateway",
            "failed to open budget reconciliation tx"
        );
        return;
    };

    for handle in handles {
        let (target_status, actual_microusd) = match outcome {
            BudgetOutcome::Released => ("released", 0i64),
            BudgetOutcome::SettledEstimated => ("settled", handle.reserved_microusd),
            BudgetOutcome::SettledExact {
                prompt_tokens,
                completion_tokens,
            } => (
                "settled",
                compute_token_cost(
                    prompt_tokens,
                    completion_tokens,
                    handle.input_token_cost_microusd_per_1k,
                    handle.output_token_cost_microusd_per_1k,
                ),
            ),
        };

        let existing: Option<String> = match timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query_scalar("SELECT status FROM budget_reservations WHERE id = $1 FOR UPDATE")
                .bind(handle.reservation_id)
                .fetch_optional(&mut *tx),
        )
        .await
        {
            Ok(Ok(row)) => row,
            _ => return,
        };
        if existing.as_deref() != Some("reserved") {
            continue;
        }

        if !matches!(
            timeout(
                DB_QUERY_TIMEOUT,
                sqlx::query(
                    "UPDATE budget_reservations
                     SET status = $1, actual_microusd = $2, reconciled_at = now()
                     WHERE id = $3",
                )
                .bind(target_status)
                .bind(actual_microusd)
                .bind(handle.reservation_id)
                .execute(&mut *tx),
            )
            .await,
            Ok(Ok(_))
        ) {
            return;
        }

        if !matches!(
            timeout(
                DB_QUERY_TIMEOUT,
                sqlx::query(
                    "UPDATE budget_periods
                     SET reserved_microusd = GREATEST(0, reserved_microusd - $1),
                         settled_microusd = settled_microusd + $2,
                         updated_at = now()
                     WHERE usage_policy_id = $3 AND period_month = $4",
                )
                .bind(handle.reserved_microusd)
                .bind(actual_microusd)
                .bind(handle.usage_policy_id)
                .bind(&handle.period_month)
                .execute(&mut *tx),
            )
            .await,
            Ok(Ok(_))
        ) {
            return;
        }
    }

    let _ = timeout(DB_QUERY_TIMEOUT, tx.commit()).await;
}

pub fn compute_token_cost(
    prompt_tokens: u64,
    completion_tokens: u64,
    input_rate_per_1k: i64,
    output_rate_per_1k: i64,
) -> i64 {
    let in_cost = ceil_mul_div(prompt_tokens, input_rate_per_1k.max(0) as u64, 1000);
    let out_cost = ceil_mul_div(completion_tokens, output_rate_per_1k.max(0) as u64, 1000);
    let sum = in_cost.saturating_add(out_cost);
    i64::try_from(sum).unwrap_or(i64::MAX / 2)
}

fn compute_reservation_amount(
    pol: &UsagePolicyRecord,
    input_bytes_hint: usize,
    max_tokens_hint: Option<u32>,
) -> i64 {
    let base = pol.estimated_request_cost_microusd.max(0);
    let Some(max_out) = max_tokens_hint else {
        return base;
    };
    let est_in_tokens = (input_bytes_hint as u64).div_ceil(4).max(1);
    let token_cost = compute_token_cost(
        est_in_tokens,
        u64::from(max_out),
        pol.input_token_cost_microusd_per_1k,
        pol.output_token_cost_microusd_per_1k,
    );
    token_cost.max(base)
}

fn ceil_mul_div(qty: u64, rate: u64, divisor: u64) -> u64 {
    if qty == 0 || rate == 0 {
        return 0;
    }
    let product = u128::from(qty).saturating_mul(u128::from(rate));
    let denom = u128::from(divisor.max(1));
    let ceil = product.saturating_add(denom - 1) / denom;
    u64::try_from(ceil).unwrap_or(u64::MAX)
}

fn build_rate_quota_checks(
    policies: &[UsagePolicyRecord],
    now: OffsetDateTime,
) -> Vec<RateQuotaCheck> {
    let mut checks = Vec::new();
    let unix_secs = now.unix_timestamp().max(0) as u64;
    let minute_bucket = unix_secs / 60;
    let min_ttl = 60 - (unix_secs % 60);
    let hour_bucket = unix_secs / 3600;
    let hour_ttl = 3600 - (unix_secs % 3600);
    let day_bucket = format!(
        "{:04}{:02}{:02}",
        now.year(),
        u8::from(now.month()),
        now.day()
    );
    let day_ttl = seconds_until_end_of_day(now);
    let month_bucket = format!("{:04}{:02}", now.year(), u8::from(now.month()));
    let month_ttl = seconds_until_end_of_month(now);

    for pol in policies {
        if let Some(rps) = pol.requests_per_second {
            checks.push(RateQuotaCheck {
                key: format!("apiman:rl:sec:{}:{unix_secs}", pol.id),
                limit: i64::from(rps),
                kind: LimitKind::RateLimit,
                ttl_secs: 2,
            });
        }
        if let Some(rpm) = pol.requests_per_minute {
            checks.push(RateQuotaCheck {
                key: format!("apiman:rl:min:{}:{minute_bucket}", pol.id),
                limit: i64::from(rpm),
                kind: LimitKind::RateLimit,
                ttl_secs: min_ttl.max(1),
            });
        }
        if let Some(rph) = pol.requests_per_hour {
            checks.push(RateQuotaCheck {
                key: format!("apiman:rl:hr:{}:{hour_bucket}", pol.id),
                limit: i64::from(rph),
                kind: LimitKind::RateLimit,
                ttl_secs: hour_ttl.max(1),
            });
        }
        if let Some(daily) = pol.daily_request_limit {
            checks.push(RateQuotaCheck {
                key: format!("apiman:qt:day:{}:{day_bucket}", pol.id),
                limit: daily,
                kind: LimitKind::Quota,
                ttl_secs: day_ttl.max(1),
            });
        }
        if let Some(monthly) = pol.monthly_request_limit {
            checks.push(RateQuotaCheck {
                key: format!("apiman:qt:mon:{}:{month_bucket}", pol.id),
                limit: monthly,
                kind: LimitKind::Quota,
                ttl_secs: month_ttl.max(1),
            });
        }
    }
    checks
}

fn seconds_until_end_of_day(now: OffsetDateTime) -> u64 {
    let elapsed =
        u64::from(now.hour()) * 3600 + u64::from(now.minute()) * 60 + u64::from(now.second());
    86_400u64.saturating_sub(elapsed).max(1)
}

fn seconds_until_end_of_month(now: OffsetDateTime) -> u64 {
    let days_in_month = u64::from(now.month().length(now.year()));
    let remaining_days = days_in_month.saturating_sub(u64::from(now.day()));
    remaining_days * 86_400 + seconds_until_end_of_day(now)
}

fn normalize_route_for_match(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "/".to_owned()
    } else if trimmed.starts_with('/') {
        trimmed.to_owned()
    } else {
        format!("/{trimmed}")
    }
}

fn json_string_slice(val: &Value) -> Vec<&str> {
    val.as_array()
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

fn matches_pattern(pattern: &str, value: &str) -> bool {
    if let Some(prefix) = pattern.strip_suffix('*') {
        value.starts_with(prefix)
    } else {
        pattern == value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn enforces_route_and_model_deny_over_allow_deterministically() {
        let policy = AccessPolicyRow {
            allowed_modes: vec!["transparent".to_owned(), "unified".to_owned()],
            allowed_methods: vec!["GET".to_owned(), "POST".to_owned()],
            allowed_routes: json!(["/v1/*", "/models"]),
            denied_routes: json!(["/v1/admin/*"]),
            allowed_models: json!(["openai/*", "gemini-2.5-*"]),
            denied_models: json!(["openai/gpt-blocked", "gemini-2.5-pro"]),
        };

        assert!(
            evaluate_access_policy_rules(
                &policy,
                "transparent",
                "POST",
                "v1/chat/completions",
                Some("openai/gpt-4o-mini"),
            )
            .is_ok()
        );
        assert!(matches!(
            evaluate_access_policy_rules(&policy, "transparent", "POST", "v1/admin/users", None),
            Err(ApiError::RouteDenied)
        ));
        assert!(matches!(
            evaluate_access_policy_rules(&policy, "transparent", "GET", "v2/other", None),
            Err(ApiError::RouteDenied)
        ));
        assert!(matches!(
            evaluate_access_policy_rules(
                &policy,
                "unified",
                "POST",
                "/v1/chat/completions",
                Some("openai/gpt-blocked"),
            ),
            Err(ApiError::ModelDenied)
        ));
        assert!(matches!(
            evaluate_access_policy_rules(
                &policy,
                "unified",
                "POST",
                "/v1/chat/completions",
                Some("models/gemini-2.5-pro"),
            ),
            Err(ApiError::ModelDenied)
        ));
        assert!(
            evaluate_access_policy_rules(
                &policy,
                "unified",
                "POST",
                "/v1/chat/completions",
                Some("models/gemini-2.5-flash"),
            )
            .is_ok()
        );
        assert!(matches!(
            evaluate_access_policy_rules(&policy, "transparent", "DELETE", "/models", None),
            Err(ApiError::MethodNotAllowed)
        ));
    }

    #[test]
    fn computes_microusd_token_costs_and_reservations() {
        let pol = UsagePolicyRecord {
            id: Uuid::new_v4(),
            requests_per_second: Some(5),
            requests_per_minute: Some(60),
            requests_per_hour: Some(600),
            daily_request_limit: Some(500),
            monthly_request_limit: None,
            monthly_budget_microusd: Some(50_000),
            estimated_request_cost_microusd: 1_000,
            input_token_cost_microusd_per_1k: 2_000,
            output_token_cost_microusd_per_1k: 4_000,
        };
        assert_eq!(compute_token_cost(500, 250, 2_000, 4_000), 2_000);
        // 400 bytes -> 100 in tokens -> 200 uUSD + 2000 out tokens -> 8000 uUSD = 8200 uUSD
        assert_eq!(compute_reservation_amount(&pol, 400, Some(2_000)), 8_200);
        assert_eq!(compute_reservation_amount(&pol, 400, None), 1_000);

        let checks = build_rate_quota_checks(&[pol], OffsetDateTime::now_utc());
        assert_eq!(checks.len(), 4);
    }
}
