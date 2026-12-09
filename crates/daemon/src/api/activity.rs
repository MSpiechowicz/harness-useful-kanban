//! The activity log, newest first, paged by `before` — and its export as a file download (Settings → Data).

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::Response;
use serde::Deserialize;
use serde_json::json;

use super::extract::ApiQuery;
use super::{ApiError, parse_id};
use crate::model::{Activity, ActivityPage};
use crate::state::AppState;
use crate::store::ActivityQuery;
use crate::validate;

#[derive(Deserialize)]
pub struct Params {
    before: Option<i64>,
    limit: Option<i64>,
    ticket: Option<i64>,
}

/// `GET /api/activity?before=&limit=&ticket=`
pub async fn list(
    State(state): State<AppState>,
    ApiQuery(params): ApiQuery<Params>,
) -> Result<Json<ActivityPage>, ApiError> {
    let query = ActivityQuery {
        before: params.before,
        limit: page_size(params.limit)?,
        ticket: params.ticket,
    };

    Ok(Json(state.store.activity(query).await?))
}

/// `GET /api/tickets/{id}/activity?before=&limit=`
pub async fn for_ticket(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiQuery(params): ApiQuery<Params>,
) -> Result<Json<ActivityPage>, ApiError> {
    let limit = page_size(params.limit)?;

    Ok(Json(
        state
            .store
            .ticket_activity(parse_id(&id)?, params.before, limit)
            .await?,
    ))
}

fn page_size(limit: Option<i64>) -> Result<usize, ApiError> {
    validate::page_size(limit).map_err(ApiError::invalid)
}

#[derive(Deserialize)]
pub struct ExportParams {
    format: Option<String>,
}

/// The export's file name: `activity-<utc timestamp>.<ext>`.
fn export_filename(ext: &str) -> String {
    let stamp = jiff::Timestamp::now().strftime("%Y%m%dT%H%M%SZ").to_string();

    format!("activity-{stamp}.{ext}")
}

/// `GET /api/activity/export?format=json|csv` — the whole log oldest first, as a file download. The default
/// format is JSON; an unknown one is a 400.
pub async fn export(
    State(state): State<AppState>,
    ApiQuery(params): ApiQuery<ExportParams>,
) -> Result<Response, ApiError> {
    let rows = state.store.all_activity().await?;

    match params.format.as_deref().unwrap_or("json") {
        "json" => {
            let body = serde_json::to_string(&json!({ "items": rows })).map_err(|_| ApiError::Internal)?;

            download(body, "application/json; charset=utf-8", &export_filename("json"))
        }
        "csv" => download(render_csv(&rows), "text/csv; charset=utf-8", &export_filename("csv")),
        other => Err(ApiError::invalid(format!("format must be json or csv, not `{other}`"))),
    }
}

/// A download response: the body with its content type and a `Content-Disposition` attachment name.
fn download(body: String, content_type: &str, filename: &str) -> Result<Response, ApiError> {
    Response::builder()
        .header(CONTENT_TYPE, content_type)
        .header(CONTENT_DISPOSITION, format!("attachment; filename=\"{filename}\""))
        .body(Body::from(body))
        .map_err(|_| ApiError::Internal)
}

const CSV_HEADER: &str = "id,at,ticket_id,kind,actor,station,round,summary,data";

/// The whole log as CSV: a header row, then one row per activity row, oldest first.
fn render_csv(rows: &[Activity]) -> String {
    let mut out = String::from(CSV_HEADER);
    out.push('\n');

    for row in rows {
        out.push_str(&csv_cell(&row.id.to_string()));
        out.push(',');
        out.push_str(&csv_cell(&row.at));
        out.push(',');
        out.push_str(&csv_cell(&row.ticket_id.map(|id| id.to_string()).unwrap_or_default()));
        out.push(',');
        out.push_str(&csv_cell(&row.kind));
        out.push(',');
        out.push_str(&csv_cell(&row.actor));
        out.push(',');
        out.push_str(&csv_cell(&row.station.clone().unwrap_or_default()));
        out.push(',');
        out.push_str(&csv_cell(&row.round.map(|round| round.to_string()).unwrap_or_default()));
        out.push(',');
        out.push_str(&csv_cell(&row.summary));
        out.push(',');
        out.push_str(&csv_cell(&row.data.to_string()));
        out.push('\n');
    }

    out
}

/// One CSV cell: quoted when it holds a comma, quote or line break, with quotes doubled (RFC 4180).
fn csv_cell(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{csv_cell, render_csv};
    use crate::model::{Activity, now_millis, rfc3339};
    use serde_json::json;

    #[test]
    fn a_plain_cell_is_not_quoted_and_a_tricky_one_is() {
        assert_eq!(csv_cell("ticket.created"), "ticket.created");
        assert_eq!(csv_cell("a,b"), "\"a,b\"");
        assert_eq!(csv_cell("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_cell("line\nbreak"), "\"line\nbreak\"");
        assert_eq!(csv_cell(""), "");
    }

    #[test]
    fn the_csv_has_a_header_and_one_quoted_row_per_activity() {
        let summary = "Created #3 \"Login, with extras\"".to_owned();
        let data = json!({ "x": 1 });
        let rows = vec![Activity {
            id: 7,
            at: rfc3339_for_test(),
            ticket_id: Some(3),
            kind: "ticket.created".to_owned(),
            actor: "user".to_owned(),
            station: Some("backlog".to_owned()),
            round: Some(0),
            summary: summary.clone(),
            data: data.clone(),
        }];

        let csv = render_csv(&rows);
        let lines: Vec<&str> = csv.lines().collect();

        // Each cell with a comma or quote is wrapped in quotes with the quotes doubled (RFC 4180).
        let cell = |value: &str| format!("\"{}\"", value.replace('"', "\"\""));

        assert_eq!(lines[0], "id,at,ticket_id,kind,actor,station,round,summary,data");
        assert_eq!(
            lines[1],
            format!(
                "7,{},3,ticket.created,user,backlog,0,{},{}",
                rfc3339_for_test(),
                cell(&summary),
                cell(&data.to_string())
            )
        );
    }

    fn rfc3339_for_test() -> String {
        rfc3339(now_millis())
    }
}
