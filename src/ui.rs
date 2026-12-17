use axum::{
    http::{header, HeaderValue},
    response::{Html, IntoResponse},
};

pub async fn serve_dashboard() -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            ),
            (header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY")),
        ],
        Html(DASHBOARD_HTML),
    )
}

const DASHBOARD_HTML: &str = include_str!("dashboard.html");
