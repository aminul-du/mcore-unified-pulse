use axum::{
    http::{header, HeaderValue},
    response::{Html, IntoResponse},
};

pub async fn serve_dashboard() -> impl IntoResponse {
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
<title>MCore Unified Pulse // Modular Phase 2</title>
<style>
  :root { --navy:#0A1D3B; --navy2:#132C54; --emerald:#1F6F3D; --gold:#D4AF37; --bg:#F8FAFC; --card:#FFFFFF; --border:#E2E8F0; --muted:#64748B; --err:#B91C1C; }
  * { box-sizing:border-box; margin:0; padding:0; }
  body { font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif; background:var(--bg); color:#0F172A; display:flex; min-height:100vh; }
  aside { width:220px; background:var(--navy); color:#FFF; border-right:2px solid var(--gold); flex-shrink:0; display:flex; flex-direction:column; }
  .brand { padding:18px 16px; border-bottom:1px solid rgba(255,255,255,0.12); }
  .brand h1 { font-size:14px; color:var(--gold); letter-spacing:0.06em; }
  .brand p { font-size:11px; color:#CBD5E1; margin-top:3px; font-family:monospace; }
  nav { padding:12px 10px; flex:1; }
  .nav-btn { width:100%; text-align:left; background:transparent; border:1px solid transparent; color:#E2E8F0; padding:9px 12px; border-radius:6px; font-size:13px; cursor:pointer; margin-bottom:4px; }
  .nav-btn.active { background:var(--navy2); border-color:var(--gold); color:#FFF; font-weight:600; }
  main { flex:1; padding:20px 24px; min-width:0; }
  header { display:flex; justify-content:space-between; align-items:center; background:var(--card); border:1px solid var(--border); border-left:5px solid var(--gold); padding:12px 18px; border-radius:8px; margin-bottom:14px; }
  .banner { font-size:11px; color:var(--emerald); font-weight:700; margin-top:2px; }
  .toolbar { display:flex; flex-wrap:wrap; gap:6px; align-items:center; margin-bottom:14px; background:var(--card); padding:10px 14px; border:1px solid var(--border); border-radius:8px; }
  .track-btn { padding:5px 10px; border:1px solid var(--border); background:#FFF; color:var(--navy); border-radius:6px; font-size:12px; font-weight:600; cursor:pointer; }
  .track-btn.active { background:var(--navy); color:#FFF; border-color:var(--navy); }
  #search { margin-left:auto; padding:5px 10px; border:1px solid var(--border); border-radius:6px; font-size:12px; width:220px; }
  .kpis { display:grid; grid-template-columns:repeat(5,1fr); gap:10px; margin-bottom:14px; }
  .kpi { background:var(--card); border:1px solid var(--border); border-top:3px solid var(--navy); padding:12px; border-radius:8px; }
  .kpi span { font-size:10px; color:var(--muted); text-transform:uppercase; font-weight:700; }
  .kpi strong { display:block; font-size:20px; color:var(--navy); margin-top:4px; }
  .panel { background:var(--card); border:1px solid var(--border); border-radius:8px; overflow:hidden; margin-bottom:14px; }
  .panel h2 { font-size:11px; text-transform:uppercase; letter-spacing:0.05em; background:#F1F5F9; padding:9px 14px; color:var(--navy); border-bottom:1px solid var(--border); }
  table { width:100%; border-collapse:collapse; font-size:12px; }
  th, td { padding:9px 14px; text-align:left; border-bottom:1px solid var(--border); vertical-align:top; }
  th { font-size:10px; text-transform:uppercase; color:var(--muted); }
  .badge { padding:2px 7px; border-radius:4px; font-size:11px; font-weight:700; }
  .ok { background:#ECFDF5; color:var(--emerald); }
  .bad { background:#FEF2F2; color:var(--err); }
  .mono { font-family:ui-monospace,Menlo,monospace; font-size:11px; word-break:break-word; }
  .page { display:none; }
  .page.active { display:block; }
  @media (max-width:1100px) { .kpis { grid-template-columns:repeat(2,1fr); } aside { width:170px; } }
</style>
</head>
<body>
  <aside>
    <div class="brand"><h1>MCORE PULSE</h1><p>MCORE-FDR-AIS-001</p></div>
    <nav>
      <button class="nav-btn active" onclick="showPage('overview',this)">Overview</button>
      <button class="nav-btn" onclick="showPage('discovery',this)">Ingress Discovery</button>
      <button class="nav-btn" onclick="showPage('evidence',this)">Evidence &amp; Trivy</button>
      <button class="nav-btn" onclick="showPage('netmap',this)">Network &amp; DNS Map</button>
    </nav>
  </aside>
  <main>
    <header>
      <div>
        <strong style="color:var(--navy);font-size:15px;">MCORE UNIFIED PULSE // PHASE 2 MODULAR</strong>
        <div class="banner">SHADOW (:18091) | LEGACY (:18090 READ-ONLY) | TUNNEL PID 541 PROTECTED</div>
      </div>
      <button class="track-btn active" onclick="loadAll()">Refresh</button>
    </header>

    <div class="toolbar">
      <button class="track-btn active" onclick="setTrack('ALL',this)">ALL TRACKS</button>
      <button class="track-btn" onclick="setTrack('Track 0',this)">Track 0 (Edge)</button>
      <button class="track-btn" onclick="setTrack('Track 1',this)">Track 1 (Local)</button>
      <button class="track-btn" onclick="setTrack('Track 2',this)">Track 2 (Control &amp; MCP)</button>
      <button class="track-btn" onclick="setTrack('Track 3',this)">Track 3 (Audio Arena)</button>
      <button class="track-btn" onclick="setTrack('Track 4',this)">Track 4 (Cloud TPU)</button>
      <button class="track-btn" onclick="setTrack('AIGov',this)">AIGov Policy</button>
      <input id="search" placeholder="Filter services, paths, domains..." oninput="render()">
    </div>

    <div class="kpis">
      <div class="kpi"><span>Services Online</span><strong id="k-svc">--</strong></div>
      <div class="kpi"><span>Mean Latency</span><strong id="k-lat">--</strong></div>
      <div class="kpi"><span>YAML/JSON Ingress</span><strong id="k-cfg">--</strong></div>
      <div class="kpi"><span>SBOM / Trivy C+H</span><strong id="k-sec">--</strong></div>
      <div class="kpi"><span>Host RAM / Load</span><strong id="k-host" style="font-size:14px;">--</strong></div>
    </div>

    <section id="page-overview" class="page active">
      <div class="panel"><h2>Live Services &amp; Domain Matrix</h2>
        <table><thead><tr><th>Service</th><th>Track</th><th>Endpoint / Domain</th><th>Latency</th><th>Status</th></tr></thead><tbody id="svc-body"></tbody></table>
      </div>
    </section>

    <section id="page-discovery" class="page">
      <div class="panel"><h2>Auto-Discovered Ingress &amp; Tunnel Configs (Secrets Redacted)</h2>
        <table><thead><tr><th>File Path</th><th>Matched Keys</th><th>Hostnames</th><th>SHA-256</th></tr></thead><tbody id="cfg-body"></tbody></table>
      </div>
    </section>

    <section id="page-evidence" class="page">
      <div class="panel"><h2>Trivy Vulnerability &amp; SBOM Attestation</h2>
        <table><thead><tr><th>Metric</th><th>Value</th><th>Policy Status</th></tr></thead><tbody id="ev-body"></tbody></table>
      </div>
    </section>

    <section id="page-netmap" class="page">
      <div class="panel"><h2>Domain -> CF Proxy IP -> Tunnel ID -> Local Origin Map</h2>
        <table><thead><tr><th>Domain</th><th>CF Proxy A / AAAA</th><th>Tunnel ID</th><th>Local Origin</th></tr></thead><tbody id="nm-body"></tbody></table>
      </div>
    </section>
  </main>

<script>
  let activeTrack = 'ALL', services = [], configs = [], evidence = {};
  function showPage(id, el) {
    document.querySelectorAll('.page').forEach(p => p.classList.remove('active'));
    document.querySelectorAll('.nav-btn').forEach(b => b.classList.remove('active'));
    document.getElementById('page-' + id).classList.add('active');
    el.classList.add('active');
  }
  function setTrack(t, el) {
    activeTrack = t;
    document.querySelectorAll('.toolbar .track-btn').forEach(b => b.classList.remove('active'));
    el.classList.add('active');
    render();
  }
  function render() {
    const q = document.getElementById('search').value.toLowerCase();
    document.getElementById('svc-body').innerHTML = services
      .filter(s => (activeTrack === 'ALL' || s.track === activeTrack) && JSON.stringify(s).toLowerCase().includes(q))
      .map(s => `<tr><td><strong>${s.name}</strong><br><span style="color:#64748B;font-size:11px">${s.stack}</span></td><td class="mono">${s.track}</td><td class="mono">${s.public_domain}<br>${s.endpoint}</td><td class="mono">${s.latency_ms} ms</td><td><span class="badge ${s.online?'ok':'bad'}">${s.status_text}</span></td></tr>`).join('') || '<tr><td colspan="5">No matches</td></tr>';
    document.getElementById('cfg-body').innerHTML = configs
      .filter(c => JSON.stringify(c).toLowerCase().includes(q))
      .map(c => `<tr><td class="mono">${c.path}</td><td class="mono">${c.matched_keys.join(', ')}</td><td class="mono">${c.hostnames.join(', ')||'-'}</td><td class="mono">${c.sha256_short}</td></tr>`).join('') || '<tr><td colspan="4">No matches</td></tr>';
    const t = evidence.trivy || {};
    document.getElementById('ev-body').innerHTML = `
      <tr><td>CycloneDX SBOM Components</td><td class="mono">${evidence.sbom_cdx_components ?? 0}</td><td><span class="badge ok">INDEXED</span></td></tr>
      <tr><td>Trivy Critical + High CVEs</td><td class="mono">${t.critical_high_vulns ?? 0}</td><td><span class="badge ${(t.critical_high_vulns||0)===0?'ok':'bad'}">${(t.critical_high_vulns||0)===0?'PASS':'REVIEW'}</span></td></tr>
      <tr><td>Secrets Detected</td><td class="mono">${t.secrets_detected ?? 0}</td><td><span class="badge ok">${evidence.secrets_policy||'REDACTED'}</span></td></tr>
      <tr><td>Misconfigurations</td><td class="mono">${t.misconfigurations ?? 0}</td><td><span class="badge ${(t.misconfigurations||0)===0?'ok':'bad'}">${(t.misconfigurations||0)===0?'PASS':'REVIEW'}</span></td></tr>`;
    document.getElementById('nm-body').innerHTML = (evidence.network_map || [])
      .filter(n => JSON.stringify(n).toLowerCase().includes(q))
      .map(n => `<tr><td class="mono"><strong>${n.domain}</strong></td><td class="mono">A: ${(n.cf_proxy_ipv4||[]).join(', ')||'-'}<br>AAAA: ${(n.cf_proxy_ipv6||[]).join(', ')||'-'}</td><td class="mono">${n.tunnel_id}</td><td class="mono">${n.origin_url}</td></tr>`).join('') || '<tr><td colspan="4">No mappings</td></tr>';
  }
  async function loadAll() {
    const [o, d, e] = await Promise.all([fetch('/api/overview').then(r=>r.json()), fetch('/api/discovery').then(r=>r.json()), fetch('/api/evidence').then(r=>r.json())]);
    services = o.services || []; configs = d.configs || []; evidence = e || {};
    document.getElementById('k-svc').textContent = `${o.online_count} / ${o.total_count}`;
    document.getElementById('k-lat').textContent = `${o.avg_latency_ms} ms`;
    document.getElementById('k-cfg').textContent = d.matched_count;
    document.getElementById('k-sec').textContent = `${e.sbom_cdx_components??0} / ${(e.trivy&&e.trivy.critical_high_vulns)??0}`;
    document.getElementById('k-host').textContent = `${o.mem_summary} | ${o.load_avg}`;
    render();
  }
  loadAll(); setInterval(loadAll, 15000);
</script>
</body>
</html>
"##;
