//! Loopback-only web interface for inspecting the generated arithmetic parser.

use crate::{PlaygroundSession, TestCase, TestReport};
use anyhow::Result;
use axum::{
    Router,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Json, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use std::sync::Arc;
use tokio::sync::Mutex;

type SharedSession = Arc<Mutex<PlaygroundSession>>;
type ApiError = (StatusCode, Json<Value>);

fn bad_request(error: anyhow::Error) -> ApiError {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": format!("{error:#}") })),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ParseRequest {
    input: String,
    #[serde(default)]
    visualize: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TestRequest {
    name: String,
    input: String,
    #[serde(alias = "expected")]
    expected_tree: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    should_pass: Option<bool>,
}

#[derive(Deserialize)]
struct RemoveRequest {
    name: String,
}

#[derive(Deserialize)]
struct QueryParams {
    format: Option<String>,
}

fn routes(session: PlaygroundSession) -> Router {
    Router::new()
        .route("/", get(index_handler))
        .route("/api/parse", post(parse_handler))
        .route("/api/grammar", get(grammar_handler))
        .route("/api/test", post(test_handler).delete(remove_handler))
        .route("/api/tests", get(tests_handler))
        .route("/api/analyze", get(analyze_handler))
        .route("/api/export", get(export_handler))
        .route("/api/import", post(import_handler))
        .route("/static/app.js", get(js_handler))
        .route("/static/style.css", get(css_handler))
        .with_state(Arc::new(Mutex::new(session)))
}

/// Share one in-memory session between local tabs. Bind before announcing it.
pub fn launch_server(session: PlaygroundSession, port: u16) -> Result<()> {
    tokio::runtime::Runtime::new()?.block_on(async {
        let server = axum::Server::try_bind(&([127, 0, 0, 1], port).into())?;
        println!(
            "Adze arithmetic playground at http://{}",
            server.local_addr()
        );
        server.serve(routes(session).into_make_service()).await?;
        Ok(())
    })
}

async fn index_handler() -> Html<&'static str> {
    Html(include_str!("../static/index.html"))
}

async fn grammar_handler() -> &'static str {
    let source = include_str!("../../samples/downstream-demo/src/lib.rs");
    source.split("#[cfg(test)]").next().unwrap_or(source).trim()
}

async fn parse_handler(
    State(session): State<SharedSession>,
    Json(req): Json<ParseRequest>,
) -> Result<Json<crate::ParseResult>, ApiError> {
    let session = session.lock().await;
    let mut result = session.parse(&req.input).map_err(bad_request)?;
    if req.visualize
        && let Some(tree) = &result.tree
    {
        result.visualization = Some(session.visualize_tree(tree).map_err(bad_request)?);
    }
    Ok(Json(result))
}

async fn test_handler(
    State(session): State<SharedSession>,
    Json(req): Json<TestRequest>,
) -> Result<Json<Value>, ApiError> {
    session
        .lock()
        .await
        .try_add_test_case(TestCase {
            name: req.name,
            input: req.input,
            expected_tree: req.expected_tree,
            should_pass: req.should_pass.unwrap_or(true),
            tags: req.tags,
        })
        .map_err(bad_request)?;
    Ok(Json(json!({ "success": true })))
}

async fn remove_handler(
    State(session): State<SharedSession>,
    Json(req): Json<RemoveRequest>,
) -> Result<Json<Value>, ApiError> {
    let mut session = session.lock().await;
    let Some(index) = session
        .test_cases
        .iter()
        .position(|case| case.name == req.name)
    else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({"error": "Test not found."})),
        ));
    };
    session.test_cases.remove(index);
    Ok(Json(json!({"success":true})))
}

async fn tests_handler(State(session): State<SharedSession>) -> Json<Vec<TestReport>> {
    Json(session.lock().await.test_reports())
}

async fn analyze_handler(
    State(session): State<SharedSession>,
) -> Result<Json<crate::AnalysisResult>, ApiError> {
    Ok(Json(
        session
            .lock()
            .await
            .analyze_grammar()
            .map_err(bad_request)?
            .clone(),
    ))
}

async fn export_handler(
    State(session): State<SharedSession>,
    Query(params): Query<QueryParams>,
) -> Result<Response, ApiError> {
    let data = session.lock().await.export().map_err(bad_request)?;
    let mut response = ([(header::CONTENT_TYPE, "application/json")], data).into_response();
    if params.format.as_deref() == Some("download") {
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            header::HeaderValue::from_static("attachment; filename=\"adze-arithmetic.json\""),
        );
    }
    Ok(response)
}

async fn import_handler(
    State(session): State<SharedSession>,
    // Keep duplicate fields intact so the same suite is rejected in both interfaces.
    Json(data): Json<Box<RawValue>>,
) -> Result<Json<Value>, ApiError> {
    session
        .lock()
        .await
        .import(data.get())
        .map_err(bad_request)?;
    Ok(Json(json!({ "success": true })))
}

async fn js_handler() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/javascript")],
        include_str!("../static/app.js"),
    )
}

async fn css_handler() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css")],
        include_str!("../static/style.css"),
    )
}

#[cfg(test)]
mod tests;
