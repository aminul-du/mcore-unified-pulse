use axum::{
    extract::State,
    http::{header, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Json},
    routing::get,
    Router,
};
use chrono::Utc;
use futures::future::join_all;
use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    net::SocketAddr,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use walkdir::WalkDir;

#[derive(Clone)]
struct AppState {
    client: reqwest::Client,
    bind_addr: String,
    legacy_pulse_url: String,
    started_at: Instant,
    services: Vec<ServiceTarget>,
}

#[derive(Clone)]
struct ServiceTarget {
    id: &'static str,
    name: &'static str,
    track: &'static str,
    stack: &'static str,
    endpoint: &'static str,
    public_domain: &'static str,
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
    node_id: &'static str,
    bind_addr: String,
    legacy_upstream: String,
    uptime_secs: u64,
    rss_kb: u64,
}

#[derive(Serialize)]
struct ServiceStatus {
    id: String,
    name: String,
    track: String,
    stack: String,
    endpoint: String,
    public_domain: String,
    online: bool,
    status_text: String,
    latency_ms: u128,
}

#[derive(Serialize)]
struct OverviewResponse {
    node_id: &'static str,
    timestamp_utc: String,
    online_count: usize,
    total_count: usize,
    avg_latency_ms: u128,
    load_avg: String,
    mem_summary: String,
    legacy_pulse_reachable: bool,
    services: Vec<ServiceStatus>,
}

#[derive(Serialize)]
struct DiscoveredConfig {
    path: String,
    matched_keys: Vec<String>,
    hostnames: Vec<String>,
    sha256_short: String,
    secrets_redacted: bool,
}

#[derive(Serialize)]
struct DiscoveryResponse {
    scanned_roots: Vec<&'static str>,
    matched_count: usize,
    configs: Vec<DiscoveredConfig>,
}

#[tokio::main]
async fn main() {
    let bind_addr = env::var("PULSE_BIND").unwrap_or_else(|_| "127.0.0.1:18091".to_string());
    let legacy_pulse_url = env::var("LEGACY_PULSE_URL").unwrap_or_else(|_| "http://127.0.0.1:18090".to_string());

    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(1500))
        .danger_accept_invalid_certs(true)
        .build()
        .expect("Failed to build HTTP client");

    let services = vec![
        ServiceTarget { id: "edge-5176", name: "Edge UI / Dev 5176", track: "Track 0", stack: "Vite / React 19", endpoint: "http://127.0.0.1:5176", public_domain: "localhost:5176" },
        ServiceTarget { id: "edge-5177", name: "Edge UI / Dev 5177", track: "Track 0", stack: "Vite / React 19", endpoint: "http://127.0.0.1:5177", public_domain: "localhost:5177" },
        ServiceTarget { id: "mcp-gw", name: "Unified MCP Gateway", track: "Track 2", stack: "FastAPI / Python", endpoint: "http://127.0.0.1:8000/healthz", public_domain: "mcp.mcoreai.com" },
        ServiceTarget { id: "mem-trust", name: "Memory Trust Engine", track: "Track 2", stack: "Python / pgvector", endpoint: "http://127.0.0.1:8100/healthz", public_domain: "localhost:8100" },
        ServiceTarget { id: "arena-ui", name: "Audio Arena Origin", track: "Track 3", stack: "Python / Pipecat", endpoint: "http://127.0.0.1:18088", public_domain: "arena.mcoreai.com" },
        ServiceTarget { id: "fastmcp", name: "FastMCP Ingress", track: "Track 2", stack: "Python / MCP", endpoint: "http://127.0.0.1:18089/mcp", public_domain: "mcp.mcoreai.com" },
        ServiceTarget { id: "legacy-pulse", name: "Legacy Pulse (Read-Only)", track: "Track 2", stack: "Uvicorn / PID 554", endpoint: "http://127.0.0.1:18090", public_domain: "pulse.mcoreai.com" },
        ServiceTarget { id: "qdrant", name: "Qdrant Vector Engine", track: "Track 2", stack: "Rust / v1.20.0", endpoint: "http://127.0.0.1:6333/healthz", public_domain: "localhost:6333" },
    ];

    let state = Arc::new(AppState {
        client,
        bind_addr: bind_addr.clone(),
        legacy_pulse_url,
        started_at: Instant::now(),
        services,
    });

    let app = Router::new()
        .route("/", get(serve_dashboard))
        .route("/health", get(get_health))
        .route("/api/overview", get(get_overview))
        .route("/api/discovery", get(get_discovery))
        .route("/api/evidence", get(get_evidence))
        .with_state(state);

    let addr: SocketAddr = bind_addr.parse().expect("Invalid PULSE_BIND address");
    println!("MCore Unified Pulse (SHADOW) listening on http://{}", addr);
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

async fn get_health(State(state): State<Arc<AppState>>) -> Json<HealthResponse> {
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

async fn get_overview(State(state): State<Arc<AppState>>) -> Json<OverviewResponse> {
    let futures = state.services.iter().map(|svc| {
        let client = state.client.clone();
        let svc = svc.clone();
        async move {
            let start = Instant::now();
            match client.get(svc.endpoint).send().await {
                Ok(resp) => {
                    let latency = start.elapsed().as_millis();
                    let code = resp.status();
                    let online = code.is_success() || code == StatusCode::NOT_ACCEPTABLE || code == StatusCode::UNAUTHORIZED;
                    ServiceStatus {
                        id: svc.id.to_string(),
                        name: svc.name.to_string(),
                        track: svc.track.to_string(),
                        stack: svc.stack.to_string(),
                        endpoint: svc.endpoint.to_string(),
                        public_domain: svc.public_domain.to_string(),
                        online,
                        status_text: format!("{} {}", code.as_u16(), code.canonical_reason().unwrap_or("OK")),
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
    let sum_latency: u128 = results.iter().filter(|r| r.online).map(|r| r.latency_ms).sum();
    let avg_latency_ms = if online_count > 0 { sum_latency / online_count as u128 } else { 0 };
    let legacy_pulse_reachable = state.client.get(&state.legacy_pulse_url).send().await.is_ok();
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

async fn get_discovery() -> Json<DiscoveryResponse> {
    let roots = vec!["/etc", "/opt", "/srv", "/home", "/root"];
    let host_re = Regex::new(r"(?m)hostname:\s*([^\s#]+)").unwrap();
    let keys = ["ingress:", "tunnel:", "credentials-file:", "hostname:"];
    let mut configs = Vec::new();

    for root in &roots {
        if !Path::new(root).exists() {
            continue;
        }
        for entry in WalkDir::new(root)
            .max_depth(5)
            .into_iter()
            .filter_entry(|e| {
                let n = e.file_name().to_string_lossy();
                n != "node_modules" && n != ".git" && n != "target" && n != ".venv" && n != "venv"
            })
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            if ext != "yml" && ext != "yaml" && ext != "json" {
                continue;
            }
            let Ok(content) = fs::read_to_string(p) else { continue };
            let matched: Vec<String> = keys
                .iter()
                .filter(|k| content.contains(*k))
                .map(|k| k.trim_end_matches(':').to_string())
                .collect();
            if matched.is_empty() {
                continue;
            }
            let hostnames: Vec<String> = host_re
                .captures_iter(&content)
                .map(|c| c[1].trim_matches('"').to_string())
                .collect();
            let mut hasher = Sha256::new();
            hasher.update(content.as_bytes());
            let hash = format!("{:x}", hasher.finalize());

            configs.push(DiscoveredConfig {
                path: p.display().to_string(),
                matched_keys: matched,
                hostnames,
                sha256_short: hash[..12].to_string(),
                secrets_redacted: true,
            });
            if configs.len() >= 100 {
                break;
            }
        }
    }

    Json(DiscoveryResponse {
        scanned_roots: roots,
        matched_count: configs.len(),
        configs,
    })
}

async fn get_evidence() -> Json<serde_json::Value> {
    let sbom_components = fs::read_to_string("audit/sbom/sbom.cdx.json")
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("components").and_then(|c| c.as_array()).map(|a| a.len()))
        .unwrap_or(0);

    let (mut vulns, mut secrets, mut misconfigs) = (0usize, 0usize, 0usize);
    if let Ok(raw) = fs::read_to_string("audit/evidence/trivy-report.json") {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(results) = val.get("Results").and_then(|r| r.as_array()) {
                for r in results {
                    vulns += r.get("Vulnerabilities").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
                    secrets += r.get("Secrets").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
                    misconfigs += r.get("Misconfigurations").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
                }
            }
        }
    }

    Json(serde_json::json!({
        "node_id": "MCORE-FDR-AIS-001",
        "sbom_cdx_components": sbom_components,
        "trivy": {
            "critical_high_vulns": vulns,
            "secrets_detected": secrets,
            "misconfigurations": misconfigs
        },
        "secrets_policy": "REDACTED_BY_DESIGN"
    }))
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
                    total = l.split_whitespace().nth(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                } else if l.starts_with("MemAvailable:") {
                    avail = l.split_whitespace().nth(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                }
            }
            if total > 0 {
                format!("{:.1} / {:.1} GB", (total.saturating_sub(avail)) as f64 / 1_048_576.0, total as f64 / 1_048_576.0)
            } else {
                "N/A".to_string()
            }
        })
        .unwrap_or_else(|_| "N/A".to_string());
    (load, mem)
}

async fn serve_dashboard() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8")),
            (header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY")),
        ],
        Html(DASHBOARD_HTML),
    )
}

const DASHBOARD_HTML: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<title>MCore Unified Pulse // SHADOW :18091</title>
<style>
  :root { --navy:#0A1D3B; --emerald:#1F6F3D; --gold:#D4AF37; --bg:#F8FAFC; --card:#FFFFFF; --border:#E2E8F0; --muted:#64748B; --err:#B91C1C; }
  * { box-sizing:border-box; margin:0; padding:0; }
  body { font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif; background:var(--bg); color:#0F172A; padding:20px 24px; }
  header { display:flex; justify-content:space-between; align-items:center; background:var(--card); border:1px solid var(--border); border-left:5px solid var(--gold); padding:14px 20px; border-radius:8px; margin-bottom:16px; }
  h1 { font-size:16px; color:var(--navy); letter-spacing:0.04em; }
  .banner { font-size:11px; color:var(--emerald); font-weight:700; margin-top:3px; }
  .toolbar { display:flex; flex-wrap:wrap; gap:8px; align-items:center; margin-bottom:16px; background:var(--card); padding:10px 14px; border:1px solid var(--border); border-radius:8px; }
  .track-btn { padding:6px 12px; border:1px solid var(--border); background:#FFF; color:var(--navy); border-radius:6px; font-size:12px; font-weight:600; cursor:pointer; }
  .track-btn.active { background:var(--navy); color:#FFF; border-color:var(--navy); }
  #search { margin-left:auto; padding:6px 12px; border:1px solid var(--border); border-radius:6px; font-size:12px; width:240px; }
  .kpis { display:grid; grid-template-columns:repeat(4,1fr); gap:12px; margin-bottom:16px; }
  .kpi { background:var(--card); border:1px solid var(--border); border-top:3px solid var(--navy); padding:14px; border-radius:8px; }
  .kpi span { font-size:11px; color:var(--muted); text-transform:uppercase; font-weight:600; }
  .kpi strong { display:block; font-size:22px; color:var(--navy); margin-top:4px; }
  .panel { background:var(--card); border:1px solid var(--border); border-radius:8px; overflow:hidden; margin-bottom:16px; }
  .panel h2 { font-size:12px; text-transform:uppercase; letter-spacing:0.05em; background:#F1F5F9; padding:10px 16px; color:var(--navy); border-bottom:1px solid var(--border); }
  table { width:100%; border-collapse:collapse; font-size:13px; }
  th, td { padding:10px 16px; text-align:left; border-bottom:1px solid var(--border); }
  th { font-size:11px; text-transform:uppercase; color:var(--muted); }
  .badge { padding:2px 8px; border-radius:4px; font-size:11px; font-weight:700; }
  .ok { background:#ECFDF5; color:var(--emerald); }
  .bad { background:#FEF2F2; color:var(--err); }
  .mono { font-family:ui-monospace,Menlo,monospace; font-size:12px; }
</style>
</head>
<body>
  <header>
    <div>
      <h1>MCORE UNIFIED PULSE // MCORE-FDR-AIS-001</h1>
      <div class="banner">SHADOW MODE (127.0.0.1:18091) | LEGACY UPSTREAM (:18090 READ-ONLY)</div>
    </div>
    <div>
      <button class="track-btn active" onclick="loadAll()">Refresh</button>
    </div>
  </header>

  <div class="toolbar">
    <button class="track-btn active" onclick="setTrack('ALL',this)">ALL TRACKS</button>
    <button class="track-btn" onclick="setTrack('Track 0',this)">Track 0 (Edge)</button>
    <button class="track-btn" onclick="setTrack('Track 1',this)">Track 1 (Local)</button>
    <button class="track-btn" onclick="setTrack('Track 2',this)">Track 2 (Control &amp; MCP)</button>
    <button class="track-btn" onclick="setTrack('Track 3',this)">Track 3 (Audio Arena)</button>
    <button class="track-btn" onclick="setTrack('Track 4',this)">Track 4 (Cloud TPU)</button>
    <button class="track-btn" onclick="setTrack('AIGov',this)">AIGov Policy</button>
    <input id="search" placeholder="Live filter services / paths..." oninput="render()">
  </div>

  <div class="kpis">
    <div class="kpi"><span>Services Online</span><strong id="k-svc">--</strong></div>
    <div class="kpi"><span>Mean Latency</span><strong id="k-lat">--</strong></div>
    <div class="kpi"><span>YAML/JSON Ingress</span><strong id="k-cfg">--</strong></div>
    <div class="kpi"><span>Host RAM / Load</span><strong id="k-host" style="font-size:16px;">--</strong></div>
  </div>

  <div class="panel">
    <h2>Live Services &amp; Domain Matrix</h2>
    <table><thead><tr><th>Service</th><th>Track</th><th>Endpoint / Domain</th><th>Latency</th><th>Status</th></tr></thead><tbody id="svc-body"></tbody></table>
  </div>

  <div class="panel">
    <h2>Auto-Discovered Ingress &amp; Tunnel Configs (Secrets Redacted)</h2>
    <table><thead><tr><th>File Path</th><th>Matched Keys</th><th>Hostnames</th><th>SHA-256</th></tr></thead><tbody id="cfg-body"></tbody></table>
  </div>

<script>
  let activeTrack = 'ALL';
  let services = [];
  let configs = [];

  function setTrack(t, el) {
    activeTrack = t;
    document.querySelectorAll('.toolbar .track-btn').forEach(b => b.classList.remove('active'));
    el.classList.add('active');
    render();
  }

  function render() {
    const q = document.getElementById('search').value.toLowerCase();
    const sList = services.filter(s => (activeTrack === 'ALL' || s.track === activeTrack) && JSON.stringify(s).toLowerCase().includes(q));
    document.getElementById('svc-body').innerHTML = sList.map(s => `
      <tr>
        <td><strong>${s.name}</strong><br><span style="font-size:11px;color:#64748B">${s.stack}</span></td>
        <td class="mono">${s.track}</td>
        <td class="mono">${s.public_domain}<br><span style="font-size:11px;color:#64748B">${s.endpoint}</span></td>
        <td class="mono">${s.latency_ms} ms</td>
        <td><span class="badge ${s.online ? 'ok' : 'bad'}">${s.status_text}</span></td>
      </tr>`).join('') || '<tr><td colspan="5">No matching services.</td></tr>';

    const cList = configs.filter(c => JSON.stringify(c).toLowerCase().includes(q));
    document.getElementById('cfg-body').innerHTML = cList.map(c => `
      <tr>
        <td class="mono">${c.path}</td>
        <td class="mono">${c.matched_keys.join(', ')}</td>
        <td class="mono">${c.hostnames.join(', ') || '-'}</td>
        <td class="mono">${c.sha256_short}</td>
      </tr>`).join('') || '<tr><td colspan="4">No matching configs found.</td></tr>';
  }

  async function loadAll() {
    const [o, d] = await Promise.all([fetch('/api/overview').then(r=>r.json()), fetch('/api/discovery').then(r=>r.json())]);
    services = o.services || [];
    configs = d.configs || [];
    document.getElementById('k-svc').textContent = `${o.online_count} / ${o.total_count}`;
    document.getElementById('k-lat').textContent = `${o.avg_latency_ms} ms`;
    document.getElementById('k-cfg').textContent = d.matched_count;
    document.getElementById('k-host').textContent = `${o.mem_summary} | ${o.load_avg}`;
    render();
  }

  loadAll();
  setInterval(loadAll, 15000);
</script>
</body>
</html>
"##;
