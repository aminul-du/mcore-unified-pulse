mod routes;
mod ui;

use axum::{routing::get, Router};
use routes::discovery::get_discovery;
use routes::evidence::get_evidence;
use routes::overview::{get_health, get_overview, AppState, ServiceTarget};
use std::{
    env,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

async fn get_domains() -> axum::response::Response {
    use axum::response::IntoResponse;
    let path = "/opt/mcore/AIS-ENG/domains/master-domain-register.json";
    match std::fs::read_to_string(path) {
        Ok(body) => (
            axum::http::StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            body,
        )
            .into_response(),
        Err(e) => (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            format!("{{\"error\":\"{}\"}}", e),
        )
            .into_response(),
    }
}

#[tokio::main]
async fn main() {
    let bind_addr = env::var("PULSE_BIND").unwrap_or_else(|_| "127.0.0.1:18091".to_string());
    let legacy_pulse_url =
        env::var("LEGACY_PULSE_URL").unwrap_or_else(|_| "http://127.0.0.1:18090".to_string());

    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(1500))
        .danger_accept_invalid_certs(true)
        .build()
        .expect("Failed to build HTTP client");

    let services = vec![
        ServiceTarget {
            id: "edge-5176",
            name: "Edge UI / Dev 5176",
            track: "Track 0",
            stack: "Vite / React 19",
            endpoint: "http://127.0.0.1:5176",
            public_domain: "localhost:5176",
        },
        ServiceTarget {
            id: "edge-5177",
            name: "Edge UI / Dev 5177",
            track: "Track 0",
            stack: "Vite / React 19",
            endpoint: "http://127.0.0.1:5177",
            public_domain: "localhost:5177",
        },
        ServiceTarget {
            id: "mcp-gw",
            name: "Unified MCP Gateway",
            track: "Track 2",
            stack: "FastAPI / Python",
            endpoint: "http://127.0.0.1:8000/healthz",
            public_domain: "mcp.mcoreai.com",
        },
        ServiceTarget {
            id: "mem-trust",
            name: "Memory Trust Engine",
            track: "Track 2",
            stack: "Python / pgvector",
            endpoint: "http://127.0.0.1:8100/healthz",
            public_domain: "localhost:8100",
        },
        ServiceTarget {
            id: "arena-ui",
            name: "Audio Arena Origin",
            track: "Track 3",
            stack: "Python / Pipecat",
            endpoint: "http://127.0.0.1:18088",
            public_domain: "arena.mcoreai.com",
        },
        ServiceTarget {
            id: "fastmcp",
            name: "FastMCP Ingress",
            track: "Track 2",
            stack: "Python / MCP",
            endpoint: "http://127.0.0.1:18089/mcp",
            public_domain: "mcp.mcoreai.com",
        },
        ServiceTarget {
            id: "legacy-pulse",
            name: "Legacy Pulse (Read-Only)",
            track: "Track 2",
            stack: "Uvicorn / PID 554",
            endpoint: "http://127.0.0.1:18090",
            public_domain: "pulse.mcoreai.com",
        },
        ServiceTarget {
            id: "qdrant",
            name: "Qdrant Vector Engine",
            track: "Track 2",
            stack: "Rust / v1.20.0",
            endpoint: "http://127.0.0.1:6333/healthz",
            public_domain: "localhost:6333",
        },
    ];

    let state = Arc::new(AppState {
        client,
        bind_addr: bind_addr.clone(),
        legacy_pulse_url,
        started_at: Instant::now(),
        services,
    });

    let app = Router::new()
        .route("/", get(ui::serve_dashboard))
        .route("/health", get(get_health))
        .route("/api/overview", get(get_overview))
        .route(
            "/api/local-trust",
            axum::routing::get(routes::live::local_trust),
        )
        .route("/api/discovery", get(get_discovery))
        .route("/api/evidence", get(get_evidence))
        .route("/api/live", axum::routing::get(routes::live::handler))
        .route("/api/domains", axum::routing::get(get_domains))
        .with_state(state);

    let addr: SocketAddr = bind_addr.parse().expect("Invalid PULSE_BIND address");
    println!(
        "MCore Unified Pulse (MODULAR PHASE 2) listening on http://{}",
        addr
    );
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
