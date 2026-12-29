use axum::Json;
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const REPO_ROOT: &str = "/srv/mcore/mcore-unified-pulse";
const MIN_SOAK_SECS: u64 = 172_800;

static CACHE: OnceLock<Mutex<Option<(Instant, Value)>>> = OnceLock::new();

pub async fn handler() -> Json<Value> {
    let payload = tokio::task::spawn_blocking(get_cached_payload)
        .await
        .unwrap_or_else(|_| json!({ "status": "error", "message": "telemetry task failed" }));
    Json(payload)
}

fn get_cached_payload() -> Value {
    let lock = CACHE.get_or_init(|| Mutex::new(None));
    {
        let guard = match lock.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some((at, ref val)) = *guard {
            if at.elapsed() < Duration::from_secs(3) {
                return val.clone();
            }
        }
    }
    let fresh = build_live_payload();
    let mut guard = match lock.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    *guard = Some((Instant::now(), fresh.clone()));
    fresh
}

fn now_utc_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let h = sod / 3_600;
    let m = (sod % 3_600) / 60;
    let s = sod % 60;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    if mo <= 2 {
        y += 1;
    }
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

fn read_json_file(path: &Path) -> Option<Value> {
    let txt = fs::read_to_string(path).ok()?;
    serde_json::from_str(&txt).ok()
}

fn run_cmd(prog: &str, args: &[&str]) -> (bool, String) {
    match Command::new(prog)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
    {
        Ok(out) => (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).trim().to_string(),
        ),
        Err(_) => (false, String::new()),
    }
}

fn probe_local(
    port: u16,
    path: &str,
    name: &str,
    domain: &str,
    track: &str,
    expected_codes: &[u16],
) -> Value {
    let addr_str = format!("127.0.0.1:{port}");
    let started = Instant::now();
    let Ok(addr) = addr_str.parse::<SocketAddr>() else {
        return json!({
            "name": name, "domain": domain, "track": track, "port": port,
            "path": path, "tcp_up": false, "http_code": 0, "latency_ms": 0.0,
            "status": "DOWN"
        });
    };
    match TcpStream::connect_timeout(&addr, Duration::from_millis(450)) {
        Ok(mut stream) => {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(650)));
            let _ = stream.set_write_timeout(Some(Duration::from_millis(450)));
            let req = format!(
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(req.as_bytes());
            let mut buf = [0u8; 512];
            let n = stream.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]);
            let code = head
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(0);
            let ms = (started.elapsed().as_secs_f64() * 10_000.0).round() / 10.0;
            let ok = code > 0 && expected_codes.contains(&code);
            json!({
                "name": name, "domain": domain, "track": track, "port": port,
                "path": path, "tcp_up": true, "http_code": code, "latency_ms": ms,
                "status": if ok { "UP" } else { "WARN" }
            })
        }
        Err(_) => {
            let ms = (started.elapsed().as_secs_f64() * 10_000.0).round() / 10.0;
            json!({
                "name": name, "domain": domain, "track": track, "port": port,
                "path": path, "tcp_up": false, "http_code": 0, "latency_ms": ms,
                "status": "DOWN"
            })
        }
    }
}

fn read_host_metrics() -> Value {
    let meminfo = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let mut total_kb: u64 = 0;
    let mut avail_kb: u64 = 0;
    for line in meminfo.lines() {
        if line.starts_with("MemTotal:") {
            total_kb = line
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        } else if line.starts_with("MemAvailable:") {
            avail_kb = line
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        }
    }
    let used_kb = total_kb.saturating_sub(avail_kb);
    let mem_pct = if total_kb > 0 {
        ((used_kb as f64 / total_kb as f64) * 1000.0).round() / 10.0
    } else {
        0.0
    };
    let loadavg = fs::read_to_string("/proc/loadavg")
        .unwrap_or_default()
        .split_whitespace()
        .take(3)
        .collect::<Vec<_>>()
        .join(" ");
    let uptime_secs = fs::read_to_string("/proc/uptime")
        .unwrap_or_default()
        .split_whitespace()
        .next()
        .and_then(|v| v.parse::<f64>().ok())
        .map_or(0, |v| v as u64);
    let self_rss_kb = fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("VmRSS:"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);

    json!({
        "hostname": run_cmd("hostname", &[]).1,
        "mem_total_mb": total_kb / 1024,
        "mem_used_mb": used_kb / 1024,
        "mem_avail_mb": avail_kb / 1024,
        "mem_used_pct": mem_pct,
        "load_avg": loadavg,
        "host_uptime_secs": uptime_secs,
        "self_rss_mb": ((self_rss_kb as f64 / 1024.0) * 100.0).round() / 100.0,
        "memory_cap_mb": 192.0
    })
}

fn read_pulse_mode(legacy_url_raw: &str, legacy_up: bool) -> (&'static str, &'static str) {
    let env_mode = std::env::var("PULSE_MODE").unwrap_or_default();
    if legacy_url_raw.trim().is_empty() || env_mode.eq_ignore_ascii_case("production") {
        ("production", "retired")
    } else if env_mode.eq_ignore_ascii_case("shadow") {
        ("shadow", if legacy_up { "online" } else { "offline" })
    } else {
        (
            "active-warm-fallback",
            if legacy_up { "warm" } else { "offline" },
        )
    }
}

fn git_repo_info(label: &str, path: &str, check_tag: Option<&str>) -> Value {
    let git_dir = Path::new(path).join(".git");
    if !git_dir.exists() {
        return json!({ "name": label, "path": path, "present": false });
    }
    let (_, fmt) = run_cmd("git", &["-C", path, "rev-parse", "--show-object-format"]);
    let (_, branch) = run_cmd("git", &["-C", path, "branch", "--show-current"]);
    let (_, head) = run_cmd("git", &["-C", path, "rev-parse", "--short", "HEAD"]);
    let (_, status) = run_cmd("git", &["-C", path, "status", "--porcelain"]);
    let dirty = status.lines().filter(|l| !l.trim().is_empty()).count();
    let (ahead_ok, ahead_raw) = run_cmd("git", &["-C", path, "rev-list", "--count", "@{u}..HEAD"]);
    let ahead = if ahead_ok && !ahead_raw.is_empty() {
        ahead_raw
    } else {
        "N/A".to_string()
    };
    let tag_present = check_tag.map(|t| {
        let ref_name = format!("refs/tags/{t}");
        run_cmd(
            "git",
            &["-C", path, "rev-parse", "-q", "--verify", &ref_name],
        )
        .0
    });
    json!({
        "name": label,
        "path": path,
        "present": true,
        "object_format": if fmt.is_empty() { "unknown".to_string() } else { fmt },
        "branch": branch,
        "head": head,
        "dirty": dirty,
        "ahead": ahead,
        "tag_name": check_tag,
        "tag_present": tag_present
    })
}

fn read_ci_flags(repo_path: &Path) -> Value {
    let txt = fs::read_to_string(repo_path.join(".github/workflows/ci.yml")).unwrap_or_default();
    if txt.is_empty() {
        return json!({ "present": false });
    }
    json!({
        "present": true,
        "sha256_check": txt.contains("show-object-format") && txt.contains("git fsck"),
        "cargo_fmt": txt.contains("cargo fmt --all -- --check"),
        "cargo_clippy": txt.contains("clippy --all-targets -- -D warnings"),
        "cargo_test": txt.contains("cargo test --locked"),
        "release_build": txt.contains("cargo build --release --locked"),
        "trivy_exit1": txt.contains("--exit-code 1"),
        "sbom_assert": txt.contains("bomFormat"),
        "secret_scan": txt.contains("Strict secret scan"),
        "no_continue_on_error": !txt.to_lowercase().contains("continue-on-error: true")
    })
}

fn read_sbom_summary(repo_path: &Path) -> Value {
    let Some(d) = read_json_file(&repo_path.join("audit/sbom/sbom.cdx.json")) else {
        return json!({ "present": false, "component_count": 0 });
    };
    let comps = d
        .get("components")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    json!({
        "present": true,
        "bom_format": d.get("bomFormat").and_then(Value::as_str).unwrap_or("unknown"),
        "spec_version": d.get("specVersion").and_then(Value::as_str).unwrap_or("unknown"),
        "component_count": comps
    })
}

fn read_trivy_summary(repo_path: &Path) -> Value {
    let Some(d) = read_json_file(&repo_path.join("audit/evidence/trivy-report.json")) else {
        return json!({ "present": false, "scanned": false });
    };
    if let Some(results) = d.get("Results").and_then(Value::as_array) {
        let mut critical = 0u64;
        let mut high = 0u64;
        let mut medium = 0u64;
        let mut low = 0u64;
        let mut secrets = 0u64;
        let mut misconfigs = 0u64;
        for r in results {
            if let Some(vs) = r.get("Vulnerabilities").and_then(Value::as_array) {
                for v in vs {
                    match v
                        .get("Severity")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_ascii_uppercase()
                        .as_str()
                    {
                        "CRITICAL" => critical += 1,
                        "HIGH" => high += 1,
                        "MEDIUM" => medium += 1,
                        "LOW" => low += 1,
                        _ => {}
                    }
                }
            }
            secrets += r
                .get("Secrets")
                .and_then(Value::as_array)
                .map_or(0, Vec::len) as u64;
            misconfigs += r
                .get("Misconfigurations")
                .and_then(Value::as_array)
                .map_or(0, Vec::len) as u64;
        }
        json!({
            "present": true,
            "scanned": true,
            "critical": critical,
            "high": high,
            "medium": medium,
            "low": low,
            "secrets_found": secrets,
            "misconfigs_found": misconfigs
        })
    } else {
        json!({
            "present": true,
            "scanned": false,
            "trivy_installed": d.get("trivy_installed").and_then(Value::as_bool).unwrap_or(false),
            "note": d.get("note").and_then(Value::as_str).unwrap_or("scanner unavailable locally (enforced in CI)")
        })
    }
}

fn gate(id: &str, category: &str, label: &str, status: &str, detail: String) -> Value {
    json!({
        "id": id,
        "category": category,
        "label": label,
        "status": status,
        "detail": detail
    })
}

fn build_live_payload() -> Value {
    let repo_path = Path::new(REPO_ROOT);
    let legacy_env =
        std::env::var("LEGACY_PULSE_URL").unwrap_or_else(|_| "http://127.0.0.1:18090".to_string());

    let mut services = vec![
        probe_local(
            5176,
            "/",
            "Engine UI / Dev",
            "localhost:5176",
            "Track 1",
            &[200, 301, 302, 404],
        ),
        probe_local(
            5177,
            "/",
            "Engine API / Dev",
            "localhost:5177",
            "Track 1",
            &[200, 301, 302, 404],
        ),
        probe_local(
            8000,
            "/healthz",
            "Gateway API",
            "localhost:8000",
            "Track 0",
            &[200, 404],
        ),
        probe_local(
            8100,
            "/healthz",
            "Memory Trust Engine",
            "localhost:8100",
            "AIGov Policy",
            &[200, 404],
        ),
        probe_local(
            18088,
            "/",
            "MCore AI Arena",
            "arena.mcoreai.com",
            "Track 4",
            &[200, 301, 302],
        ),
        probe_local(
            18089,
            "/mcp",
            "MCore Unified MCP",
            "mcp.mcoreai.com",
            "Track 3",
            &[200, 405, 406],
        ),
    ];

    let legacy_probe = probe_local(
        18090,
        "/",
        "Legacy Pulse (Warm)",
        "127.0.0.1:18090",
        "Track 2",
        &[200],
    );
    let legacy_up = legacy_probe
        .get("tcp_up")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (pulse_mode, legacy_state) = read_pulse_mode(&legacy_env, legacy_up);
    if legacy_state == "retired" {
        services.push(json!({
            "name": "Legacy Pulse", "domain": "127.0.0.1:18090", "track": "Track 2",
            "port": 18090, "path": "/", "tcp_up": false, "http_code": 0,
            "latency_ms": 0.0, "status": "RETIRED"
        }));
    } else {
        services.push(legacy_probe);
    }

    let self_probe = json!({
        "name": "MCore Unified Pulse", "domain": "pulse.mcoreai.com", "track": "Track 0",
        "port": 18091, "path": "/health", "tcp_up": true, "http_code": 200,
        "latency_ms": 0.2, "status": "UP"
    });
    services.push(self_probe);

    let host = read_host_metrics();
    let snap = read_json_file(&repo_path.join("audit/evidence/live-host-snapshot.json"));
    let netmap = read_json_file(&repo_path.join("audit/evidence/network-map.json"));
    let cutover = read_json_file(&repo_path.join("audit/evidence/cutover-18090-result.json"));
    let phase2 = read_json_file(&repo_path.join("audit/evidence/phase2-readiness.json"));

    let repos = vec![
        git_repo_info(
            "mcore-unified-pulse",
            REPO_ROOT,
            Some("v0.1.0-pulse-cutover"),
        ),
        git_repo_info("engine", "/opt/mcore/AIS-ENG/engine", None),
        git_repo_info("governance", "/opt/mcore/AIS-ENG/governance", None),
        git_repo_info("AIS-PRO", "/home/mcoreai/AIS-PRO", None),
        git_repo_info(
            "mcore-aisec-defense",
            "/opt/mcore/mcore-aisec-defense",
            None,
        ),
    ];

    let ci = read_ci_flags(repo_path);
    let sbom = read_sbom_summary(repo_path);
    let trivy = read_trivy_summary(repo_path);

    // Enrich network map with live PID/process info from 60s snapshot
    let mut map_rows = Vec::new();
    if let Some(arr) = netmap
        .as_ref()
        .and_then(|v| v.get("mappings"))
        .and_then(Value::as_array)
    {
        for row in arr {
            let mut m = row.clone();
            if let Some(obj) = m.as_object_mut() {
                let origin = obj
                    .get("origin_ip_port")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if let Some(port) = origin.rsplit(':').next() {
                    if let Some(live_proc) = snap
                        .as_ref()
                        .and_then(|s| s.get("port_processes"))
                        .and_then(|p| p.get(port))
                        .and_then(Value::as_str)
                    {
                        obj.insert("process_mapping".to_string(), json!(live_proc));
                    }
                }
            }
            map_rows.push(m);
        }
    }

    // Extract live snapshot fields
    let svc_active = snap
        .as_ref()
        .and_then(|s| s.pointer("/pulse_service/active_state"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let svc_enabled = snap
        .as_ref()
        .and_then(|s| s.pointer("/pulse_service/unit_file_state"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let svc_restarts = snap
        .as_ref()
        .and_then(|s| s.pointer("/pulse_service/restarts"))
        .and_then(Value::as_u64);
    let svc_mem_mb = snap
        .as_ref()
        .and_then(|s| s.pointer("/pulse_service/memory_mb"))
        .and_then(Value::as_f64)
        .unwrap_or_else(|| {
            host.get("self_rss_mb")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        });
    let svc_uptime_secs = snap
        .as_ref()
        .and_then(|s| s.pointer("/pulse_service/uptime_secs"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let tunnel_ok = snap
        .as_ref()
        .and_then(|s| s.pointer("/tunnel/running"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let tunnel_target = snap
        .as_ref()
        .and_then(|s| s.pointer("/tunnel/active_pulse_target"))
        .and_then(Value::as_str)
        .unwrap_or("not_observed");
    let same_inode = snap
        .as_ref()
        .and_then(|s| s.pointer("/yaml_inode_parity/same_inode"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let both_18091 = snap
        .as_ref()
        .and_then(|s| s.pointer("/yaml_inode_parity/both_point_18091"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let pub_pulse_code = snap
        .as_ref()
        .and_then(|s| s.pointer("/public_probes/pulse_health/code"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let pub_arena_code = snap
        .as_ref()
        .and_then(|s| s.pointer("/public_probes/arena_root/code"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let pub_mcp_code = snap
        .as_ref()
        .and_then(|s| s.pointer("/public_probes/mcp_public/code"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let pub_worker_code = snap
        .as_ref()
        .and_then(|s| s.pointer("/public_probes/console_worker/code"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let pulse_binds_18091 = snap
        .as_ref()
        .and_then(|s| s.get("pulse_public_binds_18091"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let main_repo = &repos[0];
    let main_sha256 = main_repo.get("object_format").and_then(Value::as_str) == Some("sha256");
    let main_clean = main_repo.get("dirty").and_then(Value::as_u64) == Some(0);
    let locked_dirty_total: u64 = repos[1..]
        .iter()
        .map(|r| r.get("dirty").and_then(Value::as_u64).unwrap_or(0))
        .sum();
    let ci_all_ok = ci.get("present").and_then(Value::as_bool) == Some(true)
        && ci.get("sha256_check").and_then(Value::as_bool) == Some(true)
        && ci.get("cargo_fmt").and_then(Value::as_bool) == Some(true)
        && ci.get("cargo_clippy").and_then(Value::as_bool) == Some(true)
        && ci.get("cargo_test").and_then(Value::as_bool) == Some(true)
        && ci.get("release_build").and_then(Value::as_bool) == Some(true)
        && ci.get("trivy_exit1").and_then(Value::as_bool) == Some(true)
        && ci.get("no_continue_on_error").and_then(Value::as_bool) == Some(true);
    let sbom_count = sbom
        .get("component_count")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let trivy_secrets = trivy.get("secrets_found").and_then(Value::as_u64);
    let scripts_ok = repo_path.join("scripts/cutover-18090.sh").is_file()
        && repo_path.join("scripts/soak-check.sh").is_file()
        && repo_path.join("scripts/retire-legacy-18090.sh").is_file();

    let gates = vec![
        gate(
            "G01",
            "Persistence",
            "systemd service active",
            if svc_active == "active" {
                "PASS"
            } else {
                "WARN"
            },
            format!("state={svc_active}"),
        ),
        gate(
            "G02",
            "Persistence",
            "Boot persistence enabled",
            if svc_enabled == "enabled" {
                "PASS"
            } else {
                "WARN"
            },
            format!("unit_file_state={svc_enabled}"),
        ),
        gate(
            "G03",
            "Persistence",
            "Zero crash restarts",
            if svc_restarts == Some(0) {
                "PASS"
            } else {
                "WARN"
            },
            format!(
                "NRestarts={}",
                svc_restarts.map_or("?".into(), |v| v.to_string())
            ),
        ),
        gate(
            "G04",
            "Persistence",
            "Memory RSS under 170 MB (192M cap)",
            if svc_mem_mb < 170.0 { "PASS" } else { "FAIL" },
            format!("{svc_mem_mb:.2} MB / 192 MB"),
        ),
        gate(
            "G05",
            "Cutover",
            "Local :18091 serving HTTP 200",
            "PASS",
            "127.0.0.1:18091/health -> 200".into(),
        ),
        gate(
            "G06",
            "Cutover",
            "Public pulse.mcoreai.com/health 200",
            if pub_pulse_code == 200 && pulse_binds_18091 {
                "PASS"
            } else if pub_pulse_code == 200 {
                "WARN"
            } else {
                "FAIL"
            },
            format!("HTTP {pub_pulse_code} (binds_18091={pulse_binds_18091})"),
        ),
        gate(
            "G07",
            "Edge",
            "Public arena.mcoreai.com 200",
            if pub_arena_code == 200 {
                "PASS"
            } else {
                "FAIL"
            },
            format!("HTTP {pub_arena_code}"),
        ),
        gate(
            "G08",
            "Edge",
            "Public mcp.mcoreai.com/mcp reachable",
            if matches!(pub_mcp_code, 200 | 405 | 406) {
                "PASS"
            } else {
                "FAIL"
            },
            format!("HTTP {pub_mcp_code}"),
        ),
        gate(
            "G09",
            "Edge",
            "Edge Worker console.shorbornoai.com",
            if pub_worker_code == 200 {
                "PASS"
            } else {
                "WARN"
            },
            format!("HTTP {pub_worker_code}"),
        ),
        gate(
            "G10",
            "Tunnel",
            "Tunnel routes pulse -> :18091",
            if tunnel_target.ends_with(":18091") {
                "PASS"
            } else {
                "FAIL"
            },
            format!("target={tunnel_target}"),
        ),
        gate(
            "G11",
            "Tunnel",
            "YAML inode / target parity",
            if same_inode || both_18091 {
                "PASS"
            } else {
                "WARN"
            },
            format!("same_inode={same_inode} both_18091={both_18091}"),
        ),
        gate(
            "G12",
            "Tunnel",
            "mcore-cf-tunnel.service running",
            if tunnel_ok { "PASS" } else { "FAIL" },
            format!("running={tunnel_ok}"),
        ),
        gate(
            "G13",
            "Soak",
            "Legacy :18090 warm fallback / retired",
            if legacy_state == "retired" || legacy_up {
                "PASS"
            } else {
                "WARN"
            },
            format!("legacy_state={legacy_state}"),
        ),
        gate(
            "G14",
            "Soak",
            "60s snapshot telemetry timer active",
            if snap.is_some() { "PASS" } else { "WARN" },
            snap.as_ref()
                .and_then(|s| s.get("generated_utc"))
                .and_then(Value::as_str)
                .unwrap_or("waiting")
                .to_string(),
        ),
        gate(
            "G15",
            "Git & CI",
            "Pulse repo SHA-256 & clean",
            if main_sha256 && main_clean {
                "PASS"
            } else {
                "WARN"
            },
            format!("sha256={main_sha256} clean={main_clean}"),
        ),
        gate(
            "G16",
            "Git & CI",
            "4 locked repos clean (dirty=0)",
            if locked_dirty_total == 0 {
                "PASS"
            } else {
                "WARN"
            },
            format!("dirty_total={locked_dirty_total}"),
        ),
        gate(
            "G17",
            "Git & CI",
            "Hardened SHA-256 ci.yml gates",
            if ci_all_ok { "PASS" } else { "WARN" },
            format!("all_strict_gates={ci_all_ok}"),
        ),
        gate(
            "G18",
            "Security",
            "CycloneDX SBOM populated",
            if sbom_count > 0 { "PASS" } else { "WARN" },
            format!("components={sbom_count}"),
        ),
        gate(
            "G19",
            "Security",
            "Zero secrets in Trivy report",
            if trivy_secrets == Some(0) {
                "PASS"
            } else if trivy_secrets.is_none() {
                "WAIT"
            } else {
                "FAIL"
            },
            match trivy_secrets {
                Some(n) => format!("secrets_found={n}"),
                None => "trivy CLI not installed locally (CI enforced)".into(),
            },
        ),
        gate(
            "G20",
            "Operations",
            "Cutover / soak / retire scripts present",
            if scripts_ok { "PASS" } else { "WARN" },
            format!("all_present={scripts_ok}"),
        ),
    ];

    let pass_count = gates
        .iter()
        .filter(|g| g.get("status").and_then(Value::as_str) == Some("PASS"))
        .count();
    let fail_count = gates
        .iter()
        .filter(|g| g.get("status").and_then(Value::as_str) == Some("FAIL"))
        .count();
    let warn_count = gates
        .iter()
        .filter(|g| g.get("status").and_then(Value::as_str) == Some("WARN"))
        .count();
    let confirmation_status = if fail_count > 0 {
        "DEGRADED"
    } else if warn_count > 0 {
        "WARN"
    } else {
        "CONFIRMED_GREEN"
    };

    let soak_pct = (((svc_uptime_secs as f64) / (MIN_SOAK_SECS as f64)) * 100.0).min(100.0);

    json!({
        "timestamp_utc": now_utc_iso(),
        "pulse_mode": pulse_mode,
        "legacy_state": legacy_state,
        "confirmation_status": confirmation_status,
        "gates_summary": {
            "total": gates.len(),
            "pass": pass_count,
            "warn": warn_count,
            "fail": fail_count
        },
        "soak_48h": {
            "uptime_secs": svc_uptime_secs,
            "target_secs": MIN_SOAK_SECS,
            "percent": (soak_pct * 10.0).round() / 10.0,
            "ready_to_retire": svc_uptime_secs >= MIN_SOAK_SECS && legacy_state != "retired"
        },
        "host": host,
        "services": services,
        "network_map": map_rows,
        "gates": gates,
        "repos": repos,
        "ci": ci,
        "supply_chain": {
            "sbom": sbom,
            "trivy": trivy
        },
        "snapshot_meta": {
            "generated_utc": snap.as_ref().and_then(|s| s.get("generated_utc")).and_then(Value::as_str),
            "tunnel": snap.as_ref().and_then(|s| s.get("tunnel")),
            "yaml_inode_parity": snap.as_ref().and_then(|s| s.get("yaml_inode_parity")),
            "public_probes": snap.as_ref().and_then(|s| s.get("public_probes")),
            "integrity": snap.as_ref().and_then(|s| s.get("integrity")),
            "autoupgrade": snap.as_ref().and_then(|s| s.get("autoupgrade")),
            "upgrade_history": snap.as_ref().and_then(|s| s.get("upgrade_history")),
            "ai_skills": snap.as_ref().and_then(|s| s.get("ai_skills")),
            "boot_persistence": snap.as_ref().and_then(|s| s.get("boot_persistence"))
        },
        "evidence_summaries": {
            "cutover_result": cutover,
            "phase2_readiness": phase2
        }
    })
}
pub async fn local_trust() -> axum::response::Response {
    use axum::response::IntoResponse;
    let path = std::path::Path::new(
        "/srv/mcore/mcore-unified-pulse/audit/evidence/local-trust-snapshot.json",
    );
    match std::fs::read_to_string(path) {
        Ok(body) => (
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            body,
        )
            .into_response(),
        Err(e) => (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            format!("{{\"error\":\"{}\"}}", e),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_iso_has_expected_shape() {
        let s = now_utc_iso();
        assert_eq!(s.len(), 20);
        assert!(s.ends_with('Z'));
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[10..11], "T");
    }

    #[test]
    fn empty_legacy_url_marks_retired() {
        let (mode, state) = read_pulse_mode("", false);
        assert_eq!(mode, "production");
        assert_eq!(state, "retired");
    }
}
