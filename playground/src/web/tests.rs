//! Exercise the actual Axum extractors, responses and shared session without
//! opening a listening socket in the test runner.
use super::*;
use axum::{
    body::Body,
    http::{Method, Request},
};
use hyper::body::to_bytes;
use tower::ServiceExt;

async fn request(
    app: &Router,
    method: Method,
    path: &str,
    body: Value,
    expected: StatusCode,
) -> Value {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), expected, "{path}");
    let data = to_bytes(response.into_body()).await.unwrap();
    serde_json::from_slice(&data).unwrap()
}

#[tokio::test]
async fn real_syntax_and_diagnostics_reach_the_browser() {
    let app = routes(PlaygroundSession::arithmetic());
    let good = request(
        &app,
        Method::POST,
        "/api/parse",
        json!({"input":"3*2+7","visualize":true}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(good["success"], true);
    assert_eq!(
        good["inspection"]["typed"],
        "Add(Mul(Number(3), (), Number(2)), (), Number(7))"
    );
    assert!(
        good["visualization"]
            .as_str()
            .unwrap()
            .contains(">Expr_Mul<")
    );
    let timing = good["timing"].as_object().unwrap();
    assert_eq!(timing.len(), 1);
    assert!(timing["total_ms"].is_number());

    let bad = request(
        &app,
        Method::POST,
        "/api/parse",
        json!({"input":"1+🍋","visualize":true}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(bad["success"], false);
    assert_eq!(bad["unavailable"], false);
    assert_eq!(bad["errors"][0]["offset"], 2);
    assert_eq!(bad["errors"][0]["length"], 4);
    assert!(bad["visualization"].as_str().unwrap().contains(">ERROR<"));
    let refused = request(
        &app,
        Method::POST,
        "/api/parse",
        json!({"input":"+".repeat(65)}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    assert!(refused["error"].as_str().unwrap().contains("64 operators"));

    let app = routes(PlaygroundSession::new(adze_ir::Grammar::default()));
    let missing = request(
        &app,
        Method::POST,
        "/api/parse",
        json!({"input":"2+2"}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    assert!(
        missing["error"]
            .as_str()
            .unwrap()
            .contains("backend unavailable")
    );
}

#[tokio::test]
async fn browser_and_command_line_share_the_same_test_verdicts() {
    let app = routes(PlaygroundSession::arithmetic());
    let test = json!({"name":"missing","input":"1+","should_pass":false});
    request(
        &app,
        Method::POST,
        "/api/test",
        test.clone(),
        StatusCode::OK,
    )
    .await;
    request(
        &app,
        Method::POST,
        "/api/test",
        test,
        StatusCode::BAD_REQUEST,
    )
    .await;
    request(
        &app,
        Method::POST,
        "/api/test",
        json!({"name":"sum","input":"1+2","expected":"(wrong)"}),
        StatusCode::OK,
    )
    .await;
    let exported = request(
        &app,
        Method::GET,
        "/api/export",
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let reports = request(&app, Method::GET, "/api/tests", Value::Null, StatusCode::OK).await;
    assert_eq!(reports[0]["passed"], true);
    assert_eq!(reports[1]["passed"], false);
    assert!(
        reports[1]["mismatch"]
            .as_str()
            .unwrap()
            .contains("selected tree")
    );
    let mut session = PlaygroundSession::arithmetic();
    session.import(&exported.to_string()).unwrap();
    for (report, web) in session
        .test_reports()
        .iter()
        .zip(reports.as_array().unwrap())
    {
        assert_eq!(report.passed, web["passed"]);
        assert_eq!(report.test.name, web["test"]["name"]);
    }

    request(
        &app,
        Method::POST,
        "/api/import",
        json!([{"name":"no outcome","input":"7"}]),
        StatusCode::BAD_REQUEST,
    )
    .await;
    assert_eq!(
        request(
            &app,
            Method::GET,
            "/api/export",
            Value::Null,
            StatusCode::OK
        )
        .await,
        exported
    );
    request(
        &app,
        Method::DELETE,
        "/api/test",
        json!({"name":"missing"}),
        StatusCode::OK,
    )
    .await;
    request(
        &app,
        Method::DELETE,
        "/api/test",
        json!({"name":"missing"}),
        StatusCode::NOT_FOUND,
    )
    .await;
    request(
        &app,
        Method::POST,
        "/api/import",
        exported.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        request(
            &app,
            Method::GET,
            "/api/export",
            Value::Null,
            StatusCode::OK
        )
        .await,
        exported
    );
}

#[tokio::test]
async fn duplicate_json_keys_cannot_change_a_saved_expectation() {
    let app = routes(PlaygroundSession::arithmetic());
    request(
        &app,
        Method::POST,
        "/api/test",
        json!({"name":"original","input":"3"}),
        StatusCode::OK,
    )
    .await;
    for field in [
        r#""should_pass":false,"should_pass":true"#,
        r#""should_pass":true,"expected_tree":"(wrong)","expected_tree":null"#,
    ] {
        // A Value map would have discarded the first occurrence already.
        let body = format!(r#"[{{"name":"replacement","input":"3",{field}}}]"#);
        assert!(PlaygroundSession::arithmetic().import(&body).is_err());
        let import = Request::post("/api/import")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = app.clone().oneshot(import).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let data = to_bytes(response.into_body()).await.unwrap();
        assert!(
            std::str::from_utf8(&data)
                .unwrap()
                .contains("duplicate field")
        );
        let current = request(
            &app,
            Method::GET,
            "/api/export",
            Value::Null,
            StatusCode::OK,
        )
        .await;
        assert_eq!(current["test_cases"][0]["name"], "original");
    }
}
