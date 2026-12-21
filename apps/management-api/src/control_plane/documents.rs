use super::organizations::require_org_permission;
use crate::auth::{
    audit::{AuditEntry, write_audit_pool},
    http::{
        ApiJson, AuthState, DB_QUERY_TIMEOUT, attach_refreshed_cookie, authenticate_session,
        has_valid_csrf,
    },
    rbac::{OrganizationPermission, OrganizationRole},
};
use apiman_shared::http::{ApiError, RequestIds};
use axum::{
    Extension, Json,
    extract::{Path, State},
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::FromRow;
use tokio::time::timeout;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PatientFilter {
    op: String,
    term: String,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Action {
    Search {
        term: String,
        op: String,
        patient: Option<PatientFilter>,
        value: Option<f64>,
        since: Option<i64>,
        until: i64,
        before: Option<Uuid>,
    },
    Download {
        id: Uuid,
    },
}
#[derive(FromRow)]
struct Document {
    id: Uuid,
    log_id: Uuid,
    request_id: Uuid,
    application_slug: String,
    template_name: Option<String>,
    sent: i64,
    delivery_status: Option<String>,
    status: String,
    imported: bool,
    metadata: Vec<u8>,
    pages: Option<Vec<u8>>,
}
fn compact(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

// A report can span several pages or contain more than one encounter. Keep
// checking the identity fields after finding evidence, including on the same line.
#[derive(Default)]
struct Patient {
    name: String,
    ip: String,
    uhid: String,
    ambiguous: bool,
}

fn patient_name<'a>(line: &'a str, upper: &str, next: Option<&'a str>) -> Option<&'a str> {
    let label = ["PATIENT NAME", "PATIENT"].into_iter().find(|label| {
        upper.strip_prefix(label).is_some_and(|rest| {
            rest.is_empty()
                || rest.trim_start().starts_with([':', '-'])
                || rest.starts_with("  ")
                || (*label == "PATIENT NAME" && rest.starts_with(char::is_whitespace))
        })
    })?;
    let rest = line[label.len()..].trim_start_matches([' ', ':', '-', '\t']);
    let name = if rest.is_empty() { next? } else { rest };
    let name = name.split("  ").next()?.split(['\t', '|']).next()?.trim();
    let upper = name.to_ascii_uppercase();
    let end = upper
        .match_indices(' ')
        .find_map(|(at, _)| {
            let field = upper[at + 1..]
                .split(|c: char| !c.is_ascii_alphabetic())
                .next()?;
            matches!(
                field,
                "AGE" | "SEX" | "GENDER" | "IP" | "UHID" | "DOCTOR" | "CONSULTANT"
            )
            .then_some(at)
        })
        .unwrap_or(name.len());
    let name = name[..end].trim();
    (name.chars().any(char::is_alphabetic)
        && name.chars().count() <= 80
        && !name.contains(':')
        && !name.chars().any(|c| c.is_ascii_digit()))
    .then_some(name)
}

fn valid_uhid(id: &str) -> bool {
    id.bytes().any(|b| b.is_ascii_digit())
        && id
            .split(['-', '/'])
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn valid_patient_term(op: &str, term: &str) -> bool {
    term.len() <= 180
        && match op {
            "ip" => term
                .strip_prefix("ip")
                .is_some_and(|id| id.len() >= 4 && id.bytes().all(|b| b.is_ascii_digit())),
            "uhid" => valid_uhid(term),
            "name" => {
                term.chars().count() <= 80
                    && term.chars().any(char::is_alphabetic)
                    && term.chars().all(|c| {
                        !c.is_ascii()
                            || c.is_ascii_alphabetic()
                            || matches!(c, ' ' | '.' | '\'' | '-')
                    })
            }
            _ => false,
        }
}

fn identifiers<'a>(upper: &'a str, label: &'static str) -> impl Iterator<Item = &'a str> {
    upper.match_indices(label).filter_map(move |(at, _)| {
        if upper[..at].ends_with(char::is_alphanumeric) {
            return None;
        }
        let rest = upper[at + label.len()..].trim_start_matches([' ', '\t', '-', '_']);
        // An alphanumeric UHID can itself begin with ID- or NO.
        let rest = ["NUMBER", "NO", "ID"]
            .into_iter()
            .find_map(|prefix| {
                rest.strip_prefix(prefix)
                    .filter(|s| label == "IP" || s.starts_with([' ', '\t', '.', ':', '#', '=']))
            })
            .unwrap_or(rest);
        let id = rest
            .trim_start_matches([' ', '\t', '.', ':', '#', '-', '_', '/', '='])
            .split(|c: char| !c.is_alphanumeric() && !matches!(c, '-' | '/'))
            .next()?;
        let valid = if label == "IP" {
            id.len() >= 4 && id.bytes().all(|b| b.is_ascii_digit())
        } else {
            valid_uhid(id)
        };
        valid.then_some(id)
    })
}

fn conflicts(field: &mut String, value: &str) -> bool {
    if field.is_empty() {
        field.push_str(value);
    }
    !field.eq_ignore_ascii_case(value)
}

fn contains_words(text: &str, term: &str) -> bool {
    text.match_indices(term).any(|(at, _)| {
        !text[..at].ends_with(char::is_alphanumeric)
            && !text[at + term.len()..].starts_with(char::is_alphanumeric)
    })
}

fn name_words(value: &str) -> String {
    let normalized = value
        .to_lowercase()
        .replace(['.', ',', '-', '\'', '’'], " ");
    format!(" {} ", compact(&normalized))
}

impl Patient {
    fn matches(&self, filter: &PatientFilter) -> bool {
        !self.ambiguous
            && match filter.op.as_str() {
                "ip" => self.ip.eq_ignore_ascii_case(&filter.term),
                "uhid" => self.uhid.eq_ignore_ascii_case(&filter.term),
                "name" => name_words(&self.name).contains(&name_words(&filter.term)),
                _ => false,
            }
    }

    fn inspect<'a>(
        &mut self,
        line: &'a str,
        next: Option<&'a str>,
        op: &str,
        term: &str,
    ) -> Option<&'a str> {
        let upper = line.to_ascii_uppercase();
        let mut evidence = None;
        // A flattened multi-column header can contain two names on one line.
        self.ambiguous |= upper
            .match_indices("PATIENT")
            .filter(|(at, label)| {
                let rest = upper[at + label.len()..].trim_start();
                rest.starts_with("NAME") || rest.starts_with([':', '-'])
            })
            .nth(1)
            .is_some();
        if let Some(name) = patient_name(line, &upper, next) {
            self.ambiguous |= conflicts(&mut self.name, name);
            if op == "patients" || (op == "name" && name_words(name).contains(&name_words(term))) {
                evidence = Some(name);
            }
        }
        for digits in identifiers(&upper, "IP") {
            let ip = format!("IP{digits}");
            self.ambiguous |= conflicts(&mut self.ip, &ip);
            if op == "patients" || (op == "ip" && ip.eq_ignore_ascii_case(term)) {
                evidence = Some(line);
            }
        }
        for uhid in identifiers(&upper, "UHID") {
            self.ambiguous |= conflicts(&mut self.uhid, uhid);
            if op == "patients" || (op == "uhid" && uhid.eq_ignore_ascii_case(term)) {
                evidence = Some(line);
            }
        }
        evidence
    }

    fn display(self, op: &str, term: &str) -> (String, String) {
        if self.ambiguous {
            let ip = if op == "ip" {
                term.to_ascii_uppercase()
            } else {
                String::new()
            };
            (String::new(), ip)
        } else {
            (self.name, self.ip)
        }
    }
}

fn recipient_matches(phone: &str, term: &str) -> bool {
    fn local(number: &str) -> &str {
        if number.len() == 12 && number.starts_with("91") {
            &number[2..]
        } else {
            number
        }
    }
    let phone = phone.trim();
    let phone = phone.strip_prefix('+').unwrap_or(phone);
    if !phone
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '(' | ')' | '-'))
    {
        return false;
    }
    let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
    local(&digits) == local(term)
}

// Only compare the first result beside a test label, never scan the reference column for numbers.
fn matching_line(line: &str, term: &str, op: &str, target: Option<f64>) -> Option<String> {
    let lower = line.to_lowercase();
    let labels: &[&str] = match term {
        "packed cell volume" => &[
            "packed cell volume (pcv)",
            "packed cell volume",
            "pcv",
            "haematocrit",
            "hematocrit",
        ],
        "urine glucose" => &[
            "urine glucose",
            "glucose (urine)",
            "glucose - urine",
            "glucose urine",
            "urine sugar",
            "sugar (urine)",
        ],
        "hemoglobin" => &[
            "hemoglobin (hb)",
            "haemoglobin (hb)",
            "hemoglobin",
            "haemoglobin",
            "hgb",
            "hb",
        ],
        "hba1c" => &[
            "glycated hemoglobin (hba1c)",
            "glycated haemoglobin (hba1c)",
            "hba1c",
            "hb a1c",
        ],
        _ => &[term],
    };
    if op == "text" {
        return (lower.contains(term)
            || labels
                .iter()
                .any(|label| *label != term && contains_words(&lower, label)))
        .then(String::new);
    }
    for label in labels {
        let Some(after) = lower
            .trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, ' ' | '.' | ')'))
            .strip_prefix(label)
        else {
            continue;
        };
        if after.starts_with(char::is_alphanumeric) {
            continue;
        }
        let rest = after.trim_start_matches([' ', ':', '|', '=', '%']);
        let raw = rest
            .split_whitespace()
            .next()?
            .trim_end_matches([',', ';', '%']);
        if matches!(op, "negative" | "positive") {
            return (raw == op || raw == &op[..3]).then(|| op.to_string());
        }
        let token = raw.trim_end_matches(['l', 'h', '%', '*']);
        let value = token.parse::<f64>().ok()?;
        if !value.is_finite()
            || rest[token.len()..]
                .trim_start()
                .starts_with(['-', '–', '—'])
        {
            return None;
        }
        let matched = match op {
            "gt" => value > target?,
            "lt" => value < target?,
            "eq" => value == target?,
            "gte" => value >= target?,
            "lte" => value <= target?,
            "group" => true,
            _ => false,
        };
        return matched.then(|| value.to_string());
    }
    None
}
pub(super) async fn documents(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(org): Path<Uuid>,
    headers: HeaderMap,
    ApiJson(action): ApiJson<Action>,
) -> Result<Response, Response> {
    let session = authenticate_session(&state, ids, &headers).await?;
    if !has_valid_csrf(&headers, &session) {
        return Err(ApiError::CsrfRejected.response(ids));
    }
    let role = require_org_permission(
        &state,
        ids,
        &session,
        org,
        OrganizationPermission::UsageRead,
    )
    .await?;
    if !matches!(role, OrganizationRole::Owner | OrganizationRole::Admin) {
        return Err(ApiError::Forbidden.response(ids));
    }
    let db = state.db.pool();
    let vault = &state.config.vault;
    let unavailable = || ApiError::ServiceUnavailable.response(ids);
    let (event, resource) = match &action {
        Action::Download { id } => ("wati.document.download", Some(id.to_string())),
        _ => ("wati.document.search", None),
    };
    let audit = AuditEntry::with_ids(
        ids,
        Some(org),
        Some(session.user_id),
        event,
        "wati_document",
        resource,
        json!({}),
    );
    timeout(DB_QUERY_TIMEOUT, write_audit_pool(db, &audit))
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
    let mut response = match action {
        Action::Download { id } => {
            let (log,bytes)=timeout(DB_QUERY_TIMEOUT,sqlx::query_as::<_,(Uuid,Vec<u8>)>("SELECT l.id,d.original FROM wati_documents d JOIN gateway_request_logs l ON l.id=d.log_id WHERE l.organization_id=$1 AND d.id=$2 AND d.original IS NOT NULL").bind(org).bind(id).fetch_optional(db)).await.map_err(|_|unavailable())?.map_err(|_|unavailable())?.ok_or_else(||ApiError::NotFound.response(ids))?;
            let clear = vault
                .open_document(&bytes, org, log, id, "file")
                .map_err(|_| unavailable())?;
            (
                [
                    (header::CONTENT_TYPE, "application/octet-stream"),
                    (header::CONTENT_DISPOSITION, "attachment"),
                ],
                clear.to_vec(),
            )
                .into_response()
        }
        Action::Search {
            term,
            op,
            patient: mut filter,
            value,
            since,
            until,
            before,
        } => {
            let term = compact(&term).to_lowercase();
            if let Some(f) = &mut filter {
                f.term = compact(&f.term).to_lowercase();
            }
            let by_metadata = matches!(op.as_str(), "all" | "phone");
            let by_patient = matches!(op.as_str(), "name" | "ip" | "uhid" | "patients");
            let numeric = matches!(op.as_str(), "gt" | "lt" | "eq" | "gte" | "lte");
            let by_result = numeric || matches!(op.as_str(), "text" | "negative" | "positive");
            if term.len() > 180
                || term.is_empty()
                || (op == "phone"
                    && (!(7..=15).contains(&term.len())
                        || !term.bytes().all(|b| b.is_ascii_digit())))
                || (by_patient && op != "patients" && !valid_patient_term(&op, &term))
                || filter
                    .as_ref()
                    .is_some_and(|f| !by_result || !valid_patient_term(&f.op, &f.term))
                || (numeric && value.is_none())
                || since.is_some_and(|v| v >= until)
                || !(by_metadata || by_patient || by_result || op == "group")
            {
                return Err(ApiError::BadRequest.response(ids));
            }
            let mut docs=timeout(DB_QUERY_TIMEOUT,sqlx::query_as::<_,Document>("SELECT d.id,d.log_id,l.request_id,l.application_slug,l.template_name,l.delivery_status,
    floor(extract(epoch FROM l.created_at)*1000)::bigint AS sent,d.status,d.imported,d.metadata,d.pages
    FROM wati_documents d JOIN gateway_request_logs l ON d.log_id=l.id
    WHERE l.organization_id=$1 AND l.provider_slug='wati' AND l.success
    AND ($2::bigint IS NULL OR l.created_at>=to_timestamp($2/1000.0)) AND l.created_at<to_timestamp($3/1000.0)
    AND ($4::uuid IS NULL OR (l.created_at,d.id)<(SELECT b.created_at,a.id FROM wati_documents a JOIN gateway_request_logs b ON b.id=a.log_id WHERE a.id=$4 AND b.organization_id=$1))
    ORDER BY l.created_at DESC,d.id DESC LIMIT 33").bind(org).bind(since).bind(until).bind(before).fetch_all(db)).await.map_err(|_|unavailable())?.map_err(|_|unavailable())?;
            let more = docs.len() > 32;
            docs.truncate(32);
            let next = if more {
                docs.last().map(|d| d.id)
            } else {
                None
            };
            let mut items = vec![];
            let mut incomplete = 0;
            for d in &docs {
                if d.status != "indexed" {
                    incomplete += 1;
                }
                let decode = |bytes: &[u8], part| -> anyhow::Result<Value> {
                    Ok(serde_json::from_slice(
                        &vault.open_document(bytes, org, d.log_id, d.id, part)?,
                    )?)
                };
                let meta = decode(&d.metadata, "meta").map_err(|_| unavailable())?;
                if op == "phone" && !recipient_matches(meta["phone"].as_str().unwrap_or(""), &term)
                {
                    continue;
                }
                let pages = match d.pages.as_deref().map(|b| decode(b, "pages")).transpose() {
                    Ok(v) => v.unwrap_or_default(),
                    Err(_) => return Err(unavailable()),
                };
                let mut patient = Patient::default();
                let mut matched = None;
                for page in pages.as_array().into_iter().flatten() {
                    let text = page["text"].as_str().unwrap_or("");
                    let mut lines = text
                        .lines()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .peekable();
                    while let Some(line) = lines.next() {
                        let evidence = patient.inspect(line, lines.peek().copied(), &op, &term);
                        if matched.is_some() || by_metadata {
                            continue;
                        }
                        let (source, result) = if by_patient {
                            let Some(source) = evidence else { continue };
                            (source, String::new())
                        } else {
                            let Some(result) = matching_line(&compact(line), &term, &op, value)
                            else {
                                continue;
                            };
                            (line, result)
                        };
                        matched = Some((
                            result,
                            compact(source).chars().take(400).collect::<String>(),
                            page["label"].clone(),
                            page["method"].clone(),
                        ));
                    }
                }
                if (matched.is_none() && !by_metadata)
                    || filter.as_ref().is_some_and(|f| !patient.matches(f))
                {
                    continue;
                }
                let (name, ip) = patient.display(&op, &term);
                let (result, evidence, page, method) = matched.unwrap_or_default();
                items.push(json!({"id":d.id,"request":d.request_id,"application":d.application_slug,"template":d.template_name,
      "sent":d.sent,"delivery":d.delivery_status,"imported":d.imported,"status":d.status,
      "file":meta["file"],"phone":meta["phone"],"patient":name,"ip":ip,"value":result,"line":evidence,"page":page,"method":method}));
            }
            Json(json!({"items":items,"next":next,"checked":docs.len(),"incomplete":incomplete}))
                .into_response()
        }
    };
    attach_refreshed_cookie(&mut response, &session);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    Ok(response)
}

#[test]
fn lab_results_are_compared_by_value_not_reference_range() {
    assert_eq!(
        matching_line(
            "Packed Cell Volume 31.5 L % 34.5 - 45.0",
            "packed cell volume",
            "gt",
            Some(30.)
        ),
        Some("31.5".into())
    );
    assert!(
        matching_line(
            "Packed Cell Volume 29 L % 34.5 - 45.0",
            "packed cell volume",
            "gt",
            Some(30.)
        )
        .is_none()
    );
    assert!(matching_line("PCV 34.5 - 45.0", "packed cell volume", "gt", Some(30.)).is_none());
    assert!(matching_line("Urine Glucose Negative", "urine glucose", "negative", None).is_some());
    assert!(
        matching_line(
            "Urine Glucose Positive Negative",
            "urine glucose",
            "negative",
            None
        )
        .is_none()
    );
    assert_eq!(
        matching_line(
            "Haemoglobin (Hb): 10.1 L g/dL",
            "hemoglobin",
            "lt",
            Some(11.)
        ),
        Some("10.1".into())
    );
    assert_eq!(
        matching_line("Hb 13.8", "hemoglobin", "gte", Some(13.8)),
        Some("13.8".into())
    );
    assert_eq!(
        matching_line("HbA1C 6.2%", "hba1c", "gt", Some(6.)),
        Some("6.2".into())
    );
    assert!(matching_line("HbA1c 6.2%", "hemoglobin", "lt", Some(7.)).is_none());
    assert!(matching_line("HbA1c 6.2%", "hemoglobin", "text", None).is_none());
    assert!(matching_line("PCV 31.5%", "packed cell volume", "text", None).is_some());
}

#[test]
fn patient_queries_require_labeled_values_and_word_boundaries() {
    let mut patient = Patient::default();
    assert_eq!(
        patient.inspect(
            "PATIENT",
            Some("Example Person    OTHER"),
            "name",
            "example person"
        ),
        Some("Example Person")
    );
    for (line, op, term, expected) in [
        (
            "Patient Name Example Person",
            "name",
            "example person",
            true,
        ),
        ("Patient Name: Example Person", "name", "exam", false),
        (
            "Patient Name: Example Person Doctor: Different Name",
            "name",
            "different",
            false,
        ),
        (
            "Patient Name: Example Person Age: 42",
            "name",
            "person",
            true,
        ),
        ("Doctor: Example Person", "name", "example person", false),
        ("12345", "patients", "*", false),
        ("TRIP12345", "ip", "ip12345", false),
        ("IP No. : 12345", "patients", "*", true),
        ("IP Number 12345", "ip", "ip12345", true),
        ("IP12345", "ip", "ip1234", false),
        ("UHID: AB-12345", "uhid", "ab-12345", true),
        ("UHID: AB-12345", "uhid", "ab-1234", false),
    ] {
        assert_eq!(
            patient.inspect(line, None, op, term).is_some(),
            expected,
            "{line}"
        );
    }
    assert_eq!(
        patient.display("name", "person"),
        ("Example Person".into(), "IP12345".into())
    );
    assert_eq!(
        identifiers("UHID ID-12345", "UHID").next(),
        Some("ID-12345")
    );
    assert_eq!(identifiers("UHID NO12345", "UHID").next(), Some("NO12345"));
}

#[test]
fn conflicting_encounters_do_not_attribute_a_result_to_one_patient() {
    let filter = PatientFilter {
        op: "ip".into(),
        term: "ip12345".into(),
    };
    for conflict in [
        "IP12345 IP54321",
        "Patient: Second Person",
        "Patient Name: First Person | Patient Name: Second Person",
        "UHID: 12346",
    ] {
        let mut patient = Patient::default();
        patient.inspect("Patient: First Person", None, "patients", "*");
        assert!(!patient.matches(&filter));
        patient.inspect("IP12345 UHID: 12345", None, "patients", "*");
        assert!(patient.matches(&filter));
        patient.inspect(conflict, None, "patients", "*");
        assert!(!patient.matches(&filter));
        assert_eq!(
            patient.display("patients", "*"),
            (String::new(), String::new())
        );
    }
}

#[test]
fn recipient_phone_never_matches_only_a_suffix_or_multiple_numbers() {
    assert!(recipient_matches("+91 (00000) 00001", "0000000001"));
    assert!(recipient_matches("0000000001", "910000000001"));
    assert!(!recipient_matches("+91 00000 00001", "0000001"));
    assert!(!recipient_matches("+44 00000 00001", "0000000001"));
    assert!(!recipient_matches("0000000,0000001", "00000000000001"));
}
