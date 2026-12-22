use axum::{extract::State, http::StatusCode, response::Json};
use chrono::Utc;
use futures::future::join_all;
use serde::Serialize;
use std::{fs, sync::Arc, time::Instant};

#[derive(Clone)]
pub struct ServiceTarget {
    pub id: &'static str,
    pub name: &'static str,
    pub track: &'static str,
    pub stack: &'static str,
    pub endpoint: &'static str,
    pub public_domain: &'static str,
}

#[derive(Clone)]
pub struct AppState {
    pub client: reqwest::Client,
    pub bind_addr: String,
    pub legacy_pulse_url: String,
    pub started_at: Instant,
    pub services: Vec<ServiceTarget>,
}

#[derive(Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
    pub version: &'static str,
    pub node_id: &'static str,
    pub bind_addr: String,
    pub legacy_upstream: String,
    pub uptime_secs: u64,
    pub rss_kb: u64,
}

#[derive(Serialize)]
pub struct ServiceStatus {
    pub id: String,
    pub name: String,
    pub track: String,
    pub stack: String,
    pub endpoint: String,
    pub public_domain: String,
    pub online: bool,
    pub status_text: String,
    pub latency_ms: u128,
}

#[derive(Serialize)]
pub struct OverviewResponse {
    pub node_id: &'static str,
    pub timestamp_utc: String,
    pub online_count: usize,
    pub total_count: usize,
    pub avg_latency_ms: u128,
    pub load_avg: String,
    pub mem_summary: String,
    pub legacy_pulse_reachable: bool,
    pub services: Vec<ServiceStatus>,
}

pub async fn get_health(State(state): State<Arc<AppState>>) -> Json<HealthResponse> {
    let rss_kb = fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0);

    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
        node_id: "MCORE-FDR-AIS-001",
        bind_addr: state.bind_addr.clone(),
        legacy_upstream: state.legacy_pulse_url.clone(),
        uptime_secs: state.started_at.elapsed().as_secs(),
        rss_kb,
    })
}

pub async fn get_overview(State(state): State<Arc<AppState>>) -> Json<OverviewResponse> {
    let futures = state.services.iter().map(|svc| {
        let client = state.client.clone();
        let svc = svc.clone();
        async move {
            let start = Instant::now();
            match client.get(svc.endpoint).send().await {
                Ok(resp) => {
                    let latency = start.elapsed().as_millis();
                    let code = resp.status();
                    let online = code.is_success()
                        || code == StatusCode::NOT_ACCEPTABLE
                        || code == StatusCode::UNAUTHORIZED;
                    ServiceStatus {
                        id: svc.id.to_string(),
                        name: svc.name.to_string(),
                        track: svc.track.to_string(),
                        stack: svc.stack.to_string(),
                        endpoint: svc.endpoint.to_string(),
                        public_domain: svc.public_domain.to_string(),
                        online,
                        status_text: format!(
                            "{} {}",
                            code.as_u16(),
                            code.canonical_reason().unwrap_or("OK")
                        ),
                        latency_ms: latency,
                    }
                }
                Err(_) => ServiceStatus {
                    id: svc.id.to_string(),
                    name: svc.name.to_string(),
                    track: svc.track.to_string(),
                    stack: svc.stack.to_string(),
                    endpoint: svc.endpoint.to_string(),
                    public_domain: svc.public_domain.to_string(),
                    online: false,
                    status_text: "OFFLINE / TIMEOUT".to_string(),
                    latency_ms: start.elapsed().as_millis(),
                },
            }
        }
    });

    let results = join_all(futures).await;
    let total_count = results.len();
    let online_count = results.iter().filter(|r| r.online).count();
    let sum_latency: u128 = results
        .iter()
        .filter(|r| r.online)
        .map(|r| r.latency_ms)
        .sum();
    let avg_latency_ms = if online_count > 0 {
        sum_latency / online_count as u128
    } else {
        0
    };
    let legacy_pulse_reachable = state
        .client
        .get(&state.legacy_pulse_url)
        .send()
        .await
        .is_ok();
    let (load_avg, mem_summary) = read_linux_telemetry();

    Json(OverviewResponse {
        node_id: "MCORE-FDR-AIS-001",
        timestamp_utc: Utc::now().to_rfc3339(),
        online_count,
        total_count,
        avg_latency_ms,
        load_avg,
        mem_summary,
        legacy_pulse_reachable,
        services: results,
    })
}

fn read_linux_telemetry() -> (String, String) {
    let load = fs::read_to_string("/proc/loadavg")
        .map(|s| s.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .unwrap_or_else(|_| "N/A".to_string());
    let mem = fs::read_to_string("/proc/meminfo")
        .map(|s| {
            let mut total = 0u64;
            let mut avail = 0u64;
            for l in s.lines() {
                if l.starts_with("MemTotal:") {
                    total = l
                        .split_whitespace()
                        .nth(1)
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                } else if l.starts_with("MemAvailable:") {
                    avail = l
                        .split_whitespace()
                        .nth(1)
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                }
            }
            if total > 0 {
                format!(
                    "{:.1} / {:.1} GB",
                    (total.saturating_sub(avail)) as f64 / 1_048_576.0,
                    total as f64 / 1_048_576.0
                )
            } else {
                "N/A".to_string()
            }
        })
        .unwrap_or_else(|_| "N/A".to_string());
    (load, mem)
}
