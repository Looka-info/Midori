//! Fuller Decepticon-style security operations for Midori.
//!
//! Boundary: authorized targets only, scope-locked to the one host the
//! owner names and confirms. Recon, exposure, configuration and
//! defensive checks only. No exploitation, brute force, credential
//! attacks, C2, shells, privilege escalation, lateral movement,
//! payloads, or bypass tooling. Sensitive paths are checked with HEAD
//! requests only, so their bodies are never downloaded.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::ToSocketAddrs;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const AGENTS: [&str; 16] = [
    "Orchestrator",
    "Planner",
    "Recon",
    "DNS",
    "Subdomain",
    "Port",
    "TLS",
    "Web",
    "Crawler",
    "API Surface",
    "Exposure",
    "Headers",
    "Email Security",
    "Analyst",
    "Blue Team",
    "Reporter",
];

pub type ProgressFn = Arc<dyn Fn(Value) + Send + Sync>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Finding {
    pub key: String,
    pub agent: String,
    pub severity: String,
    pub title: String,
    pub evidence: String,
    pub remediation: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct Entity {
    pub kind: String,
    pub value: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct Relation {
    pub from_kind: String,
    pub from_value: String,
    pub relation: String,
    pub to_kind: String,
    pub to_value: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FindingDiff {
    pub new_keys: Vec<String>,
    pub fixed_keys: Vec<String>,
    pub still_present_keys: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentState {
    pub name: String,
    pub status: String,
    pub findings: usize,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OperationResult {
    pub host: String,
    pub objective: String,
    pub mode: String,
    pub plan: String,
    pub score: i64,
    pub findings: Vec<Finding>,
    pub entities: Vec<Entity>,
    pub relations: Vec<Relation>,
    pub agents: Vec<AgentState>,
    pub agent_log: Vec<String>,
    pub diff: FindingDiff,
    pub summary: String,
    pub report: String,
}

/// Validate and normalize one target host. Accepts a bare host or a URL
/// and returns only the host, lowercased. Rejects IPs with ports,
/// credentials, whitespace, and anything that is not a plausible DNS
/// name, so scope can never silently widen.
pub fn clean_target(raw: &str) -> Option<String> {
    let mut s = raw.trim().to_lowercase();
    if s.is_empty() || s.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    for prefix in ["https://", "http://"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
        }
    }
    s = s.split(['/', '?', '#']).next().unwrap_or("").to_string();
    if s.contains('@') || s.contains(':') || s.contains('_') {
        return None;
    }
    let s = s.trim_end_matches('.').to_string();
    if s.len() > 253 || !s.contains('.') {
        return None;
    }
    let labels: Vec<&str> = s.split('.').collect();
    if labels.iter().any(|l| {
        l.is_empty()
            || l.len() > 63
            || l.starts_with('-')
            || l.ends_with('-')
            || !l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    }) {
        return None;
    }
    let tld = labels.last().unwrap();
    if tld.len() < 2 || !tld.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(s)
}

/// Approximate registrable domain (last two labels). Multi-part public
/// suffixes such as co.uk are not special-cased; the plan states this.
pub fn registrable_domain(host: &str) -> String {
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() <= 2 {
        host.to_string()
    } else {
        labels[labels.len() - 2..].join(".")
    }
}

pub fn severity_rank(sev: &str) -> u8 {
    match sev {
        "Critical" => 0,
        "High" => 1,
        "Medium" => 2,
        "Low" => 3,
        _ => 4,
    }
}

/// Transparent hardening score: start at 100, deduct per finding with a
/// per-severity cap so one noisy category cannot zero the score alone.
/// Critical 25 (cap 50), High 12 (cap 36), Medium 6 (cap 30),
/// Low 2 (cap 14), Info 0.
pub fn hardening_score(findings: &[Finding]) -> i64 {
    let mut caps: HashMap<&str, (i64, i64)> = HashMap::new();
    caps.insert("Critical", (25, 50));
    caps.insert("High", (12, 36));
    caps.insert("Medium", (6, 30));
    caps.insert("Low", (2, 14));
    let mut spent: HashMap<&str, i64> = HashMap::new();
    for f in findings {
        if let Some((per, cap)) = caps.get(f.severity.as_str()) {
            let entry = spent.entry(f.severity.as_str()).or_insert(0);
            *entry = (*entry + per).min(*cap);
        }
    }
    (100 - spent.values().sum::<i64>()).clamp(0, 100)
}

pub fn diff_findings(previous_keys: &[String], current: &[Finding]) -> FindingDiff {
    let prev: BTreeSet<&str> = previous_keys.iter().map(|s| s.as_str()).collect();
    let cur: BTreeSet<&str> = current.iter().map(|f| f.key.as_str()).collect();
    FindingDiff {
        new_keys: cur.difference(&prev).map(|s| s.to_string()).collect(),
        fixed_keys: prev.difference(&cur).map(|s| s.to_string()).collect(),
        still_present_keys: cur.intersection(&prev).map(|s| s.to_string()).collect(),
    }
}

pub fn dedupe_entities(entities: Vec<Entity>) -> Vec<Entity> {
    let mut seen: HashMap<(String, String), Entity> = HashMap::new();
    for e in entities {
        let key = (e.kind.clone(), e.value.clone());
        match seen.get(&key) {
            Some(existing) if existing.detail.len() >= e.detail.len() => {}
            _ => {
                seen.insert(key, e);
            }
        }
    }
    let mut out: Vec<Entity> = seen.into_values().collect();
    out.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.value.cmp(&b.value)));
    out
}

pub fn dedupe_relations(relations: Vec<Relation>) -> Vec<Relation> {
    let mut set: HashSet<Relation> = HashSet::new();
    let mut out = Vec::new();
    for r in relations {
        if set.insert(r.clone()) {
            out.push(r);
        }
    }
    out.sort_by(|a, b| {
        a.from_value
            .cmp(&b.from_value)
            .then(a.relation.cmp(&b.relation))
            .then(a.to_value.cmp(&b.to_value))
    });
    out
}

pub fn build_plan(host: &str, objective: &str, mode: &str) -> String {
    let objective = if objective.trim().is_empty() {
        "General security posture check."
    } else {
        objective.trim()
    };
    format!(
        "# Operation plan: {host}\n\n\
         ## Scope\n\
         - Target host: {host} (the www variant is treated as the same site for web checks only)\n\
         - Subdomain discovery is DNS resolution only under {} and never probes those hosts\n\
         - Objective: {objective}\n\
         - Mode: {}\n\n\
         ## Authorization\n\
         The owner confirmed they own this target or are authorized to test it. \
         Scope is locked to this one host. If authorization is in doubt, stop.\n\n\
         ## Rules of engagement\n\
         - Recon, exposure, configuration and defensive checks only\n\
         - No exploitation, brute force, credential attacks, C2, shells, privilege escalation, lateral movement, payloads, or bypass tooling\n\
         - Sensitive paths are checked with HEAD requests only; bodies are never downloaded\n\
         - No probing payloads on ports; banner reads only where the server speaks first\n\
         - Optional sandbox tools are allowlisted, read-only recon, and need a separate approval\n\n\
         ## Phases\n\
         1. Orchestrator and Planner: scope lock and this plan\n\
         2. Recon, DNS, Subdomain, Email Security: records, resolution, mail policy\n\
         3. Port and TLS: common ports, service names, certificate facts\n\
         4. Web, Crawler, API Surface, Exposure, Headers: site surface and configuration\n\
         5. Analyst: ranking, hardening score, retest diff\n\
         6. Blue Team: remediation checklist and priority queue\n\
         7. Reporter: markdown report with plan, findings, graph summary, and agent log\n\n\
         ## Rate limits and stop conditions\n\
         - DNS over HTTPS queries are sequential or capped at 8 concurrent, with short timeouts\n\
         - Web crawl is same-host, depth 1, capped at 30 pages, with pauses between requests\n\
         - Every request has a timeout; failures are recorded as findings or notes, never retried aggressively\n\
         - Stop if the target stops resolving, returns sustained 5xx responses, or authorization is withdrawn\n",
        registrable_domain(host),
        if mode == "blue" { "Blue team (defense and remediation)" } else { "Red team (authorized recon)" }
    )
}

/// Analyze a Content-Security-Policy value. Returns (key suffix, title,
/// severity, evidence) tuples for each weakness found.
pub fn analyze_csp(csp: &str) -> Vec<(String, String, String, String)> {
    let mut out = Vec::new();
    let lower = csp.to_lowercase();
    let mut directives: HashMap<String, String> = HashMap::new();
    for part in lower.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let mut split = part.splitn(2, char::is_whitespace);
        if let Some(name) = split.next() {
            directives.insert(
                name.to_string(),
                split.next().unwrap_or("").trim().to_string(),
            );
        }
    }
    let script_src = directives
        .get("script-src")
        .or_else(|| directives.get("default-src"))
        .cloned()
        .unwrap_or_default();
    if script_src.contains("'unsafe-inline'") {
        out.push((
            "unsafe-inline".into(),
            "CSP allows unsafe-inline scripts".into(),
            "Medium".into(),
            format!("script source: {script_src}"),
        ));
    }
    if script_src.contains("'unsafe-eval'") {
        out.push((
            "unsafe-eval".into(),
            "CSP allows unsafe-eval".into(),
            "Medium".into(),
            format!("script source: {script_src}"),
        ));
    }
    if script_src.split_whitespace().any(|t| t == "*" || t == "https:" || t == "http:") {
        out.push((
            "wildcard".into(),
            "CSP script source is a wildcard".into(),
            "High".into(),
            format!("script source: {script_src}"),
        ));
    }
    if !directives.contains_key("object-src") && !directives.contains_key("default-src") {
        out.push((
            "object-src".into(),
            "CSP has no object-src or default-src".into(),
            "Low".into(),
            "Plugins and embeds are not restricted by this policy.".into(),
        ));
    }
    if !directives.contains_key("frame-ancestors") {
        out.push((
            "frame-ancestors".into(),
            "CSP has no frame-ancestors".into(),
            "Low".into(),
            "Clickjacking protection relies on X-Frame-Options alone, if present.".into(),
        ));
    }
    if !directives.contains_key("base-uri") {
        out.push((
            "base-uri".into(),
            "CSP has no base-uri".into(),
            "Low".into(),
            "A missing base-uri lets injected base tags retarget relative URLs.".into(),
        ));
    }
    out
}

/// Parse an SPF record. Returns (policy summary, weakness if any).
pub fn parse_spf(record: &str) -> (String, Option<String>) {
    let lower = record.to_lowercase();
    let policy = if lower.contains("-all") {
        "hard fail (-all)"
    } else if lower.contains("~all") {
        "soft fail (~all)"
    } else if lower.contains("?all") {
        "neutral (?all)"
    } else if lower.contains("+all") {
        "pass all (+all)"
    } else {
        "no all mechanism"
    };
    let weakness = if lower.contains("+all") {
        Some("SPF ends in +all, which authorizes every sender.".to_string())
    } else if lower.contains("?all") {
        Some("SPF ends in ?all, which gives receivers no guidance.".to_string())
    } else if !lower.contains("all") {
        Some("SPF has no all mechanism, so the default is neutral.".to_string())
    } else {
        None
    };
    (policy.to_string(), weakness)
}

/// Parse a DMARC record. Returns (policy summary, weakness if any).
pub fn parse_dmarc(record: &str) -> (String, Option<String>) {
    let lower = record.to_lowercase();
    let mut policy = "missing p tag".to_string();
    let mut pct: Option<u32> = None;
    for part in lower.split(';') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix("p=") {
            policy = v.trim().to_string();
        }
        if let Some(v) = part.strip_prefix("pct=") {
            pct = v.trim().parse().ok();
        }
    }
    let weakness = match policy.as_str() {
        "none" => Some("DMARC policy is p=none, monitoring only. Move to quarantine or reject when reports look clean.".to_string()),
        "quarantine" | "reject" => match pct {
            Some(p) if p < 100 => Some(format!("DMARC applies to only {p}% of mail (pct={p}).")),
            _ => None,
        },
        _ => Some(format!("DMARC policy value is not recognized: {policy}")),
    };
    (policy, weakness)
}

/// Analyze one Set-Cookie value. Returns missing flag names.
pub fn cookie_missing_flags(set_cookie: &str) -> Vec<&'static str> {
    let lower = set_cookie.to_lowercase();
    let mut missing = Vec::new();
    if !lower.contains("secure") {
        missing.push("Secure");
    }
    if !lower.contains("httponly") {
        missing.push("HttpOnly");
    }
    if !lower.contains("samesite") {
        missing.push("SameSite");
    }
    missing
}

pub fn remediation_for(key: &str, fallback: &str) -> String {
    let steps: &[&str] = if key.starts_with("exposed:") {
        &[
            "Block this path at the web server or CDN today.",
            "Rotate every secret the file may have contained.",
            "Check access logs for downloads of this path.",
            "Retest with Midori and confirm the path returns 403 or 404.",
        ]
    } else if key.starts_with("port:") {
        &[
            "Confirm the service is intentional and patched.",
            "Restrict it by firewall to known source IPs, or put it behind a VPN.",
            "Disable password-only remote access where the service supports keys or MFA.",
            "Retest and confirm the port is closed or restricted.",
        ]
    } else if key.starts_with("header:") || key.starts_with("csp:") || key.starts_with("cookie:") {
        &[
            "Add the missing header or cookie flag in the app or reverse proxy.",
            "Roll out in report-only mode first for CSP, then enforce.",
            "Verify with a fresh scan and a browser check.",
        ]
    } else if key.starts_with("email:") {
        &[
            "Publish or tighten the DNS record at your DNS provider.",
            "Watch DMARC aggregate reports for legitimate senders you missed.",
            "Move policy from none to quarantine to reject in steps.",
        ]
    } else if key.starts_with("tls:") {
        &[
            "Renew or replace the certificate before expiry; enable auto-renewal.",
            "Confirm the certificate covers every hostname you serve.",
            "Retest the TLS section after the change.",
        ]
    } else {
        &[
            "Review the evidence with the site owner.",
            "Apply the fix in staging first where possible.",
            "Retest with Midori and confirm the finding is gone.",
        ]
    };
    if fallback.trim().is_empty() {
        steps.join(" ")
    } else {
        format!("{fallback} Steps: {}", steps.join(" "))
    }
}

struct Ctx {
    host: String,
    objective: String,
    mode: String,
    plan: String,
    findings: Vec<Finding>,
    entities: Vec<Entity>,
    relations: Vec<Relation>,
    agents: Vec<AgentState>,
    log: Vec<String>,
    progress: Option<ProgressFn>,
    dns_records: BTreeMap<String, Vec<String>>,
    ips: Vec<String>,
    open_ports: Vec<(u16, String, Option<String>)>,
    homepage: Option<WebPage>,
    links: Vec<String>,
}

impl Ctx {
    fn new(host: &str, objective: &str, mode: &str, progress: Option<ProgressFn>) -> Self {
        Self {
            host: host.to_string(),
            objective: objective.to_string(),
            mode: mode.to_string(),
            plan: String::new(),
            findings: Vec::new(),
            entities: Vec::new(),
            relations: Vec::new(),
            agents: AGENTS
                .iter()
                .map(|name| AgentState {
                    name: name.to_string(),
                    status: "idle".into(),
                    findings: 0,
                    detail: String::new(),
                })
                .collect(),
            log: Vec::new(),
            progress,
            dns_records: BTreeMap::new(),
            ips: Vec::new(),
            open_ports: Vec::new(),
            homepage: None,
            links: Vec::new(),
        }
    }

    fn emit(&self, value: Value) {
        if let Some(progress) = &self.progress {
            progress(value);
        }
    }

    fn agent(&mut self, name: &str, status: &str, detail: &str) {
        let count = self.findings.iter().filter(|f| f.agent == name).count();
        if let Some(agent) = self.agents.iter_mut().find(|a| a.name == name) {
            agent.status = status.to_string();
            agent.detail = detail.to_string();
            agent.findings = count;
        }
        let line = format!("[{name}] {status}: {detail}");
        self.log.push(line.clone());
        self.emit(json!({
            "type": "security_agent",
            "agent": name,
            "status": status,
            "findings": count,
            "detail": detail,
            "agents": self.agents,
        }));
        self.emit(json!({
            "type": "status",
            "stage": "security",
            "text": format!("{name}: {detail}"),
        }));
    }

    fn finding(
        &mut self,
        agent: &str,
        key: &str,
        severity: &str,
        title: &str,
        evidence: &str,
        remediation: &str,
    ) {
        if self.findings.iter().any(|f| f.key == key) {
            return;
        }
        self.findings.push(Finding {
            key: key.to_string(),
            agent: agent.to_string(),
            severity: severity.to_string(),
            title: title.to_string(),
            evidence: evidence.to_string(),
            remediation: remediation_for(key, remediation),
        });
        self.entity("finding", key, title);
        self.relate("host", &self.host.clone(), "has_finding", "finding", key);
    }

    fn entity(&mut self, kind: &str, value: &str, detail: &str) {
        self.entities.push(Entity {
            kind: kind.to_string(),
            value: value.to_string(),
            detail: detail.to_string(),
        });
    }

    fn relate(&mut self, from_kind: &str, from: &str, relation: &str, to_kind: &str, to: &str) {
        self.relations.push(Relation {
            from_kind: from_kind.to_string(),
            from_value: from.to_string(),
            relation: relation.to_string(),
            to_kind: to_kind.to_string(),
            to_value: to.to_string(),
        });
    }
}

#[derive(Clone, Debug)]
struct WebPage {
    url: String,
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl WebPage {
    fn header(&self, name: &str) -> Option<String> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }
    fn headers_all(&self, name: &str) -> Vec<String> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
            .collect()
    }
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(9))
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent("Midori-Security/0.3 (authorized check)")
        .build()
        .map_err(|e| e.to_string())
}

async fn fetch_page(
    client: &reqwest::Client,
    url: &str,
    body_cap: usize,
) -> Result<WebPage, String> {
    let mut resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let final_url = resp.url().to_string();
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
        .collect::<Vec<_>>();
    let mut body = Vec::new();
    while body.len() < body_cap {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                let take = (body_cap - body.len()).min(chunk.len());
                body.extend_from_slice(&chunk[..take]);
            }
            _ => break,
        }
    }
    Ok(WebPage {
        url: final_url,
        status,
        headers,
        body: String::from_utf8_lossy(&body).to_string(),
    })
}

/// Status-only check. HEAD only, so sensitive bodies are never read.
async fn head_status(client: &reqwest::Client, url: &str) -> Option<(u16, Vec<(String, String)>)> {
    let resp = client.head(url).send().await.ok()?;
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    Some((resp.status().as_u16(), headers))
}

/// DNS over HTTPS against Cloudflare's public resolver, JSON API.
/// Returns record data strings for one name and type.
async fn doh_query(client: &reqwest::Client, name: &str, record_type: &str) -> Vec<String> {
    let resp = client
        .get("https://cloudflare-dns.com/dns-query")
        .query(&[("name", name), ("type", record_type)])
        .header("accept", "application/dns-json")
        .send()
        .await;
    let Ok(resp) = resp else { return Vec::new() };
    let Ok(value) = resp.json::<Value>().await else {
        return Vec::new();
    };
    value
        .get("Answer")
        .and_then(|a| a.as_array())
        .map(|answers| {
            answers
                .iter()
                .filter_map(|a| a.get("data").and_then(|d| d.as_str()))
                .map(|d| d.trim().trim_matches('"').to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn resolve_ips(host: &str) -> Vec<String> {
    let mut ips: Vec<String> = format!("{host}:443")
        .to_socket_addrs()
        .map(|addrs| addrs.map(|a| a.ip().to_string()).collect())
        .unwrap_or_default();
    ips.sort();
    ips.dedup();
    ips
}

async fn phase_dns(ctx: &mut Ctx, client: &reqwest::Client) {
    ctx.agent("Recon", "running", &format!("Resolving {}", ctx.host));
    ctx.ips = resolve_ips(&ctx.host);
    ctx.entity("host", &ctx.host.clone(), "Authorized target host");
    if ctx.ips.is_empty() {
        ctx.finding(
            "Recon",
            "dns:no-resolution",
            "Info",
            "Host did not resolve from this PC",
            &format!("{} returned no addresses via the system resolver.", ctx.host),
            "Check DNS records and propagation if the site should be public.",
        );
    }
    for ip in ctx.ips.clone() {
        ctx.entity("ip", &ip, "Resolved address");
        ctx.relate("host", &ctx.host.clone(), "resolves_to", "ip", &ip);
    }
    ctx.agent(
        "Recon",
        "done",
        &format!("Resolved to {}", if ctx.ips.is_empty() { "nothing".into() } else { ctx.ips.join(", ") }),
    );

    ctx.agent("DNS", "running", "Querying A, AAAA, CNAME, MX, TXT, NS, CAA via DNS over HTTPS");
    for record_type in ["A", "AAAA", "CNAME", "MX", "TXT", "NS", "CAA"] {
        let records = doh_query(client, &ctx.host.clone(), record_type).await;
        if !records.is_empty() {
            for record in &records {
                ctx.entity("dns_record", &format!("{record_type} {record}"), "DNS record");
                ctx.relate("host", &ctx.host.clone(), "serves", "dns_record", &format!("{record_type} {record}"));
            }
            ctx.dns_records.insert(record_type.to_string(), records);
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    if !ctx.dns_records.contains_key("CAA") {
        ctx.finding(
            "DNS",
            "dns:caa-missing",
            "Low",
            "No CAA record",
            "No CAA record restricts which certificate authorities may issue for this domain.",
            "Add a CAA record naming your certificate authority, for example letsencrypt.org.",
        );
    }
    if let Some(ns) = ctx.dns_records.get("NS") {
        if ns.len() < 2 {
            ctx.finding(
                "DNS",
                "dns:single-nameserver",
                "Low",
                "Only one nameserver",
                &format!("NS records: {}", ns.join(", ")),
                "Use at least two nameservers for resilience.",
            );
        }
    }
    let summary = ctx
        .dns_records
        .iter()
        .map(|(k, v)| format!("{k} x{}", v.len()))
        .collect::<Vec<_>>()
        .join(", ");
    ctx.agent("DNS", "done", &format!("Records: {}", if summary.is_empty() { "none returned".into() } else { summary }));
}

async fn phase_subdomains(ctx: &mut Ctx, client: &reqwest::Client) {
    ctx.agent("Subdomain", "running", "Resolving common subdomain names (DNS only, no probing)");
    let domain = registrable_domain(&ctx.host);
    let words = [
        "www", "api", "app", "admin", "mail", "webmail", "smtp", "imap", "pop", "ftp", "dev",
        "staging", "stage", "test", "beta", "portal", "dashboard", "blog", "shop", "store",
        "cdn", "static", "assets", "media", "images", "docs", "support", "help", "status",
        "auth", "login", "account", "accounts", "vpn", "remote", "git", "ci", "jenkins",
        "grafana", "monitor",
    ];
    let mut found = Vec::new();
    for chunk in words.chunks(8) {
        let mut handles = Vec::new();
        for word in chunk {
            let name = format!("{word}.{domain}");
            if name == ctx.host {
                continue;
            }
            let client = client.clone();
            handles.push(tokio::spawn(async move {
                let a = doh_query(&client, &name, "A").await;
                let cname = if a.is_empty() {
                    doh_query(&client, &name, "CNAME").await
                } else {
                    Vec::new()
                };
                (name, a, cname)
            }));
        }
        for handle in handles {
            if let Ok((name, a, cname)) = handle.await {
                if !a.is_empty() || !cname.is_empty() {
                    found.push((name, a, cname));
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    for (name, a, cname) in &found {
        let detail = if !a.is_empty() {
            format!("A: {}", a.join(", "))
        } else {
            format!("CNAME: {}", cname.join(", "))
        };
        ctx.entity("subdomain", name, &detail);
        ctx.relate("host", &ctx.host.clone(), "links_to", "subdomain", name);
        let risky = ["admin", "dev", "staging", "stage", "test", "jenkins", "grafana", "vpn", "remote", "git"];
        if risky.iter().any(|w| name.starts_with(&format!("{w}."))) {
            ctx.finding(
                "Subdomain",
                &format!("subdomain:sensitive:{name}"),
                "Info",
                &format!("Sensitive-looking subdomain resolves: {name}"),
                &detail,
                "Confirm it is intentional, authenticated, and patched. It was not probed.",
            );
        }
    }
    ctx.agent(
        "Subdomain",
        "done",
        &format!("{} of {} common names resolve under {domain}", found.len(), words.len()),
    );
}

async fn phase_email(ctx: &mut Ctx, client: &reqwest::Client) {
    ctx.agent("Email Security", "running", "Checking MX, SPF, DMARC, and common DKIM selectors");
    let domain = registrable_domain(&ctx.host);
    let mx = doh_query(client, &domain, "MX").await;
    let txt = doh_query(client, &domain, "TXT").await;
    let dmarc_txt = doh_query(client, &format!("_dmarc.{domain}"), "TXT").await;
    let spf = txt.iter().find(|r| r.to_lowercase().starts_with("v=spf1"));
    let dmarc = dmarc_txt
        .iter()
        .find(|r| r.to_lowercase().starts_with("v=dmarc1"));
    if mx.is_empty() {
        ctx.agent("Email Security", "done", "No MX records, domain does not receive mail");
        if spf.is_none() {
            ctx.finding(
                "Email Security",
                "email:spf-missing-no-mail",
                "Low",
                "No SPF record on a non-mail domain",
                "Without SPF, others can spoof this domain more easily.",
                "Publish v=spf1 -all if the domain never sends mail.",
            );
        }
        if dmarc.is_none() {
            ctx.finding(
                "Email Security",
                "email:dmarc-missing-no-mail",
                "Low",
                "No DMARC record on a non-mail domain",
                "Without DMARC, receivers get no policy for spoofed mail.",
                "Publish a DMARC record with p=reject if the domain never sends mail.",
            );
        }
        return;
    }
    for record in &mx {
        ctx.entity("dns_record", &format!("MX {record}"), "Mail exchanger");
    }
    match spf {
        Some(record) => {
            let (policy, weakness) = parse_spf(record);
            ctx.entity("technology", &format!("SPF {policy}"), record);
            if let Some(weakness) = weakness {
                ctx.finding(
                    "Email Security",
                    "email:spf-weak",
                    "Medium",
                    "SPF policy is weak",
                    &format!("{record} ({weakness})"),
                    "Tighten SPF to end in -all once every legitimate sender is listed.",
                );
            }
        }
        None => ctx.finding(
            "Email Security",
            "email:spf-missing",
            "Medium",
            "MX present but no SPF record",
            &format!("MX: {}", mx.join(", ")),
            "Publish an SPF record listing every legitimate sending service.",
        ),
    }
    match dmarc {
        Some(record) => {
            let (policy, weakness) = parse_dmarc(record);
            ctx.entity("technology", &format!("DMARC p={policy}"), record);
            if let Some(weakness) = weakness {
                ctx.finding(
                    "Email Security",
                    "email:dmarc-weak",
                    "Medium",
                    "DMARC policy is weak",
                    &format!("{record} ({weakness})"),
                    "Move DMARC toward p=reject with pct=100 in steps.",
                );
            }
        }
        None => ctx.finding(
            "Email Security",
            "email:dmarc-missing",
            "Medium",
            "MX present but no DMARC record",
            "Receivers get no policy for mail that fails SPF and DKIM.",
            "Publish a DMARC record, start with p=none and reporting, then tighten.",
        ),
    }
    let mut dkim_found = Vec::new();
    for selector in ["default", "google", "selector1", "selector2", "k1", "mail", "dkim", "s1"] {
        let records = doh_query(client, &format!("{selector}._domainkey.{domain}"), "TXT").await;
        if records.iter().any(|r| r.to_lowercase().contains("v=dkim1") || r.to_lowercase().contains("p=")) {
            dkim_found.push(selector.to_string());
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    if dkim_found.is_empty() {
        ctx.finding(
            "Email Security",
            "email:dkim-not-found",
            "Info",
            "No DKIM record at common selectors",
            "Checked default, google, selector1, selector2, k1, mail, dkim, s1. A custom selector may still exist.",
            "Confirm DKIM signing is enabled at your mail provider.",
        );
    } else {
        ctx.entity("technology", &format!("DKIM selectors: {}", dkim_found.join(", ")), "DKIM present");
    }
    ctx.agent(
        "Email Security",
        "done",
        &format!("MX x{}, SPF {}, DMARC {}, DKIM {}", mx.len(), spf.is_some(), dmarc.is_some(), dkim_found.len()),
    );
}

const PORTS: [(u16, &str); 32] = [
    (21, "FTP"), (22, "SSH"), (23, "Telnet"), (25, "SMTP"), (53, "DNS"), (80, "HTTP"),
    (110, "POP3"), (111, "RPCbind"), (135, "MS RPC"), (139, "NetBIOS"), (143, "IMAP"),
    (389, "LDAP"), (443, "HTTPS"), (445, "SMB"), (465, "SMTPS"), (587, "SMTP submission"),
    (993, "IMAPS"), (995, "POP3S"), (1433, "MSSQL"), (1723, "PPTP"), (2049, "NFS"),
    (3306, "MySQL"), (3389, "RDP"), (5432, "PostgreSQL"), (5900, "VNC"), (6379, "Redis"),
    (8080, "HTTP alt"), (8443, "HTTPS alt"), (9200, "Elasticsearch"), (11211, "Memcached"),
    (27017, "MongoDB"), (2375, "Docker API"),
];

async fn phase_ports(ctx: &mut Ctx) {
    ctx.agent("Port", "running", "Checking 32 common ports with connect timeouts");
    let mut handles = Vec::new();
    for (port, name) in PORTS {
        let host = ctx.host.clone();
        handles.push(tokio::spawn(async move {
            let addr = format!("{host}:{port}")
                .to_socket_addrs()
                .ok()
                .and_then(|mut addrs| addrs.next());
            let Some(addr) = addr else {
                return (port, name, false, None);
            };
            match tokio::time::timeout(Duration::from_millis(1100), tokio::net::TcpStream::connect(addr)).await {
                Ok(Ok(mut stream)) => {
                    // Banner only where the server speaks first.
                    let banner = if matches!(port, 21 | 22 | 25 | 110 | 143 | 3306) {
                        let mut buf = [0u8; 256];
                        match tokio::time::timeout(Duration::from_millis(350), stream.read(&mut buf)).await {
                            Ok(Ok(n)) if n > 0 => Some(
                                String::from_utf8_lossy(&buf[..n])
                                    .chars()
                                    .filter(|c| !c.is_control())
                                    .take(120)
                                    .collect::<String>()
                                    .trim()
                                    .to_string(),
                            ),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let _ = stream.shutdown().await;
                    (port, name, true, banner)
                }
                _ => (port, name, false, None),
            }
        }));
    }
    for handle in handles {
        if let Ok((port, name, true, banner)) = handle.await {
            ctx.open_ports.push((port, name.to_string(), banner.clone()));
            ctx.entity("port", &format!("{port}/tcp"), name);
            ctx.entity("service", name, &format!("Port {port}"));
            ctx.relate("host", &ctx.host.clone(), "has_port", "port", &format!("{port}/tcp"));
            ctx.relate("port", &format!("{port}/tcp"), "serves", "service", name);
            let severity = match port {
                23 | 445 | 6379 | 27017 | 2375 | 9200 | 11211 => Some("High"),
                21 | 3306 | 3389 | 5432 | 1433 | 5900 | 2049 | 389 => Some("Medium"),
                _ => None,
            };
            if let Some(sev) = severity {
                ctx.finding(
                    "Port",
                    &format!("port:open:{port}"),
                    sev,
                    &format!("Sensitive port open: {port} {name}"),
                    &format!(
                        "TCP connect succeeded.{}",
                        banner.as_ref().map(|b| format!(" Banner: {b}")).unwrap_or_default()
                    ),
                    "Confirm intentional, firewalled, and patched. Databases and remote access should rarely face the internet.",
                );
            }
        }
    }
    ctx.open_ports.sort_by_key(|p| p.0);
    let list = ctx
        .open_ports
        .iter()
        .map(|(p, n, _)| format!("{p} {n}"))
        .collect::<Vec<_>>()
        .join(", ");
    ctx.agent(
        "Port",
        "done",
        &format!("Open: {}", if list.is_empty() { "none of the 32".into() } else { list }),
    );
}

async fn run_capture(
    program: &str,
    args: &[String],
    envs: &[(&str, &str)],
    timeout: Duration,
) -> Option<String> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let output = tokio::time::timeout(timeout, cmd.output()).await.ok()?.ok()?;
    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Some(text.chars().take(20000).collect())
}

pub fn find_program(name: &str) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
            .split(';')
            .map(|s| s.to_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path_var) {
        for ext in &exts {
            let candidate = dir.join(format!("{name}{ext}"));
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().to_string());
            }
        }
        let bare = dir.join(name);
        if bare.is_file() {
            return Some(bare.to_string_lossy().to_string());
        }
    }
    None
}

fn parse_openssl_tls(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        for (label, key) in [
            ("subject=", "Subject"),
            ("issuer=", "Issuer"),
            ("notBefore=", "Valid from"),
            ("notAfter=", "Expires"),
            ("Protocol  :", "Protocol"),
            ("Cipher    :", "Cipher"),
            ("Verify return code:", "Verify"),
        ] {
            if let Some(rest) = line.strip_prefix(label) {
                out.push((key.to_string(), rest.trim().to_string()));
            }
        }
        if line.starts_with("DNS:") {
            out.push(("SAN".to_string(), line.to_string()));
        }
    }
    out
}

async fn phase_tls(ctx: &mut Ctx) {
    ctx.agent("TLS", "running", "Reading certificate facts for port 443");
    let mut facts: Vec<(String, String)> = Vec::new();
    let mut method = "unavailable";
    if let Some(openssl) = find_program("openssl") {
        let args = vec![
            "s_client".into(),
            "-connect".into(),
            format!("{}:443", ctx.host),
            "-servername".into(),
            ctx.host.clone(),
            "-showcerts".into(),
        ];
        if let Some(text) = run_capture(&openssl, &args, &[], Duration::from_secs(12)).await {
            facts = parse_openssl_tls(&text);
            if !facts.is_empty() {
                method = "openssl s_client";
            }
        }
    }
    if facts.is_empty() && cfg!(windows) {
        // .NET SslStream through PowerShell, target passed by env var.
        let script = "$h=$env:MIDORI_TLS_HOST; $c=New-Object Net.Sockets.TcpClient($h,443); $s=New-Object Net.Security.SslStream($c.GetStream(),$false,{$true}); $s.AuthenticateAsClient($h); $cert=$s.RemoteCertificate; Write-Output ('Subject='+$cert.Subject); Write-Output ('Issuer='+$cert.Issuer); Write-Output ('Expires='+$cert.GetExpirationDateString()); Write-Output ('Protocol='+$s.SslProtocol); Write-Output ('Cipher='+$s.CipherAlgorithm); $s.Close(); $c.Close()";
        if let Some(text) = run_capture(
            "powershell",
            &[
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                script.into(),
            ],
            &[("MIDORI_TLS_HOST", ctx.host.as_str())],
            Duration::from_secs(15),
        )
        .await
        {
            for line in text.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    if ["Subject", "Issuer", "Expires", "Protocol", "Cipher"].contains(&k.trim()) {
                        facts.push((k.trim().to_string(), v.trim().to_string()));
                    }
                }
            }
            if !facts.is_empty() {
                method = "PowerShell .NET SslStream";
            }
        }
    }
    if facts.is_empty() {
        ctx.finding(
            "TLS",
            "tls:unavailable",
            "Info",
            "TLS certificate details unavailable",
            "Neither openssl nor the Windows .NET fallback returned certificate facts. HTTPS reachability is still checked by the Web agent.",
            "Install openssl or test from Windows to get certificate expiry and issuer details.",
        );
        ctx.agent("TLS", "done", "Certificate details unavailable on this machine");
        return;
    }
    for (key, value) in &facts {
        ctx.entity("technology", &format!("TLS {key}: {value}"), "Certificate fact");
        if key == "Expires" {
            if let Ok(expiry) = chrono::DateTime::parse_from_str(value, "%b %d %H:%M:%S %Y %Z")
                .or_else(|_| chrono::DateTime::parse_from_rfc2822(value))
            {
                let days = (expiry.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_days();
                if days < 0 {
                    ctx.finding(
                        "TLS",
                        "tls:expired",
                        "High",
                        "TLS certificate has expired",
                        &format!("Expires: {value}"),
                        "Renew the certificate now and enable auto-renewal.",
                    );
                } else if days < 21 {
                    ctx.finding(
                        "TLS",
                        "tls:expiring-soon",
                        "Medium",
                        "TLS certificate expires soon",
                        &format!("Expires: {value} ({days} days)"),
                        "Renew early and enable auto-renewal.",
                    );
                }
            }
        }
        if key == "Protocol" && (value.contains("TLSv1.0") || value.contains("TLSv1.1") || value.contains("Ssl")) {
            ctx.finding(
                "TLS",
                "tls:old-protocol",
                "Medium",
                "Old TLS protocol negotiated",
                &format!("Protocol: {value}"),
                "Disable TLS below 1.2 at the server or CDN.",
            );
        }
        if key == "Verify" && !value.starts_with('0') {
            ctx.finding(
                "TLS",
                "tls:verify-failed",
                "Medium",
                "Certificate verification did not return ok",
                &format!("Verify return code: {value}"),
                "Check chain completeness and hostname coverage.",
            );
        }
    }
    let summary = facts
        .iter()
        .map(|(k, v)| format!("{k} {v}"))
        .collect::<Vec<_>>()
        .join("; ");
    ctx.agent("TLS", "done", &format!("Via {method}: {}", summary.chars().take(220).collect::<String>()));
}

fn extract_attr_values(body: &str, attr: &str) -> Vec<String> {
    let lower = body.to_lowercase();
    let needle = format!("{attr}=");
    let mut out = Vec::new();
    let mut rest = lower.as_str();
    let mut offset = 0usize;
    while let Some(pos) = rest.find(&needle) {
        let after = &body[offset + pos + needle.len()..];
        let after = after.trim_start();
        if let Some(quote) = after.chars().next() {
            if quote == '"' || quote == '\'' {
                if let Some(end) = after[1..].find(quote) {
                    out.push(after[1..1 + end].to_string());
                }
            }
        }
        let advance = pos + needle.len();
        offset += advance;
        rest = &lower[offset..];
        if out.len() > 300 {
            break;
        }
    }
    out
}

fn same_site_url(host: &str, raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('#') || raw.starts_with("mailto:") || raw.starts_with("tel:") || raw.starts_with("javascript:") {
        return None;
    }
    let url = if raw.starts_with("//") {
        format!("https:{raw}")
    } else if raw.starts_with('/') {
        format!("https://{host}{raw}")
    } else if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else {
        format!("https://{host}/{raw}")
    };
    let cleaned = clean_target(&url)?;
    if cleaned == host || cleaned == format!("www.{host}") || host == format!("www.{cleaned}") {
        Some(url.split('#').next().unwrap_or(&url).to_string())
    } else {
        None
    }
}

fn fingerprint(ctx: &mut Ctx, page: &WebPage) {
    let mut techs: Vec<String> = Vec::new();
    if let Some(server) = page.header("server") {
        techs.push(format!("Server: {server}"));
    }
    if let Some(powered) = page.header("x-powered-by") {
        techs.push(format!("X-Powered-By: {powered}"));
        ctx.finding(
            "Web",
            "web:x-powered-by",
            "Low",
            "X-Powered-By header present",
            &powered,
            "Remove X-Powered-By so the stack is not advertised.",
        );
    }
    for (header, label) in [
        ("cf-ray", "Cloudflare CDN"),
        ("x-amz-cf-id", "Amazon CloudFront"),
        ("x-vercel-id", "Vercel"),
        ("x-nf-request-id", "Netlify"),
        ("x-served-by", "Fastly or similar CDN"),
        ("x-github-request-id", "GitHub Pages or API edge"),
    ] {
        if page.header(header).is_some() {
            techs.push(label.to_string());
        }
    }
    let lower = page.body.to_lowercase();
    for (marker, label) in [
        ("wp-content", "WordPress"),
        ("__next_data__", "Next.js"),
        ("data-reactroot", "React"),
        ("ng-version", "Angular"),
        ("laravel", "Laravel hints"),
        ("django", "Django hints"),
        ("shopify", "Shopify"),
        ("wix.com", "Wix"),
        ("squarespace", "Squarespace"),
    ] {
        if lower.contains(marker) {
            techs.push(label.to_string());
        }
    }
    if let Some(generator_pos) = lower.find("name=\"generator\"") {
        let snippet: String = page.body[generator_pos..].chars().take(120).collect();
        techs.push(format!("Generator meta: {snippet}"));
    }
    techs.sort();
    techs.dedup();
    for tech in &techs {
        ctx.entity("technology", tech, "Fingerprint");
        ctx.relate("host", &ctx.host.clone(), "uses", "technology", tech);
    }
}

async fn phase_web(ctx: &mut Ctx, client: &reqwest::Client) {
    ctx.agent("Web", "running", &format!("Fetching https://{}/", ctx.host));
    match fetch_page(client, &format!("https://{}/", ctx.host), 512 * 1024).await {
        Ok(page) => {
            ctx.entity("url", &page.url, &format!("Homepage HTTP {}", page.status));
            ctx.relate("host", &ctx.host.clone(), "serves", "url", &page.url.clone());
            if page.status >= 500 {
                ctx.finding(
                    "Web",
                    "web:homepage-5xx",
                    "Medium",
                    "Homepage returns a server error",
                    &format!("{} returned HTTP {}", page.url, page.status),
                    "Check origin health and error logs.",
                );
            }
            fingerprint(ctx, &page);
            // Mixed content and forms.
            let lower = page.body.to_lowercase();
            let mixed = extract_attr_values(&page.body, "src")
                .into_iter()
                .chain(extract_attr_values(&page.body, "href"))
                .filter(|u| u.to_lowercase().starts_with("http://"))
                .count();
            if page.url.starts_with("https://") && mixed > 0 {
                ctx.finding(
                    "Web",
                    "web:mixed-content",
                    "Medium",
                    "Mixed content references on HTTPS page",
                    &format!("{mixed} http:// asset or link references found."),
                    "Serve every asset over HTTPS and add upgrade-insecure-requests to CSP.",
                );
            }
            let form_count = lower.matches("<form").count();
            let password_fields = lower.matches("type=\"password\"").count()
                + lower.matches("type='password'").count();
            if form_count > 0 {
                ctx.entity(
                    "technology",
                    &format!("Forms: {form_count}, password fields: {password_fields}"),
                    "Form inventory",
                );
            }
            if password_fields > 0 && page.url.starts_with("http://") {
                ctx.finding(
                    "Web",
                    "web:password-over-http",
                    "High",
                    "Password field served over HTTP",
                    &page.url,
                    "Serve login pages over HTTPS only and redirect HTTP.",
                );
            }
            // Asset inventory with obvious version strings.
            let mut assets = Vec::new();
            for url in extract_attr_values(&page.body, "src")
                .into_iter()
                .chain(extract_attr_values(&page.body, "href"))
            {
                let l = url.to_lowercase();
                if l.contains(".js") || l.contains(".css") {
                    assets.push(url);
                }
            }
            assets.sort();
            assets.dedup();
            for asset in assets.iter().take(40) {
                ctx.entity("url", asset, "JS or CSS asset");
            }
            let versioned: Vec<&String> = assets
                .iter()
                .filter(|a| {
                    let l = a.to_lowercase();
                    l.contains("ver=") || l.contains("version=") || l.contains("jquery-") || l.contains("bootstrap")
                })
                .collect();
            if !versioned.is_empty() {
                ctx.finding(
                    "Web",
                    "web:asset-versions",
                    "Info",
                    "Asset URLs reveal library versions",
                    &versioned.iter().take(5).map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
                    "Keep libraries patched; version disclosure mainly helps attackers pick known bugs.",
                );
            }
            ctx.links = extract_attr_values(&page.body, "href")
                .into_iter()
                .filter_map(|href| same_site_url(&ctx.host, &href))
                .collect();
            ctx.links.sort();
            ctx.links.dedup();
            ctx.agent(
                "Web",
                "done",
                &format!("Homepage HTTP {}, {} same-site links, {} assets", page.status, ctx.links.len(), assets.len()),
            );
            ctx.homepage = Some(page);
        }
        Err(e) => {
            ctx.finding(
                "Web",
                "web:https-unreachable",
                "Medium",
                "HTTPS homepage did not answer",
                &e,
                "Check TLS, DNS, and origin health.",
            );
            ctx.agent("Web", "done", "HTTPS homepage unreachable");
        }
    }
    // HTTP should redirect to HTTPS.
    if let Some((status, headers)) = head_status(client, &format!("http://{}/", ctx.host)).await {
        let location = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("location"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        if status == 200 {
            ctx.finding(
                "Web",
                "web:http-no-redirect",
                "Medium",
                "HTTP serves content without HTTPS redirect",
                &format!("http://{}/ returned 200", ctx.host),
                "Redirect all HTTP traffic to HTTPS.",
            );
        } else if (300..400).contains(&status) && !location.to_lowercase().starts_with("https://") {
            ctx.finding(
                "Web",
                "web:http-redirect-not-https",
                "Low",
                "HTTP redirect does not go to HTTPS",
                &format!("HTTP {status} to {location}"),
                "Redirect HTTP directly to the HTTPS URL.",
            );
        }
    }
}

async fn phase_crawler(ctx: &mut Ctx, client: &reqwest::Client) {
    ctx.agent("Crawler", "running", "Reading robots.txt, sitemap, security.txt, then depth 1 same-host links");
    if let Ok(page) = fetch_page(client, &format!("https://{}/robots.txt", ctx.host), 64 * 1024).await {
        if page.status == 200 {
            ctx.entity("url", &page.url, "robots.txt");
            let disallowed: Vec<String> = page
                .body
                .lines()
                .filter_map(|l| l.trim().strip_prefix("Disallow:").map(|p| p.trim().to_string()))
                .filter(|p| !p.is_empty() && p != "/")
                .take(20)
                .collect();
            if !disallowed.is_empty() {
                ctx.finding(
                    "Crawler",
                    "crawler:robots-paths",
                    "Info",
                    "robots.txt lists non-public paths",
                    &disallowed.join(", "),
                    "robots.txt is public. Never rely on it for protection; authenticate those paths.",
                );
            }
        } else {
            ctx.finding(
                "Crawler",
                "crawler:robots-missing",
                "Info",
                "No robots.txt",
                &format!("HTTP {}", page.status),
                "Add robots.txt to guide crawlers and point to the sitemap.",
            );
        }
    }
    if let Ok(page) = fetch_page(client, &format!("https://{}/sitemap.xml", ctx.host), 128 * 1024).await {
        if page.status == 200 {
            let count = page.body.matches("<loc>").count();
            ctx.entity("url", &page.url, &format!("sitemap with {count} URLs"));
        }
    }
    let mut security_txt_found = false;
    for path in ["/.well-known/security.txt", "/security.txt"] {
        if let Ok(page) = fetch_page(client, &format!("https://{}{}", ctx.host, path), 32 * 1024).await {
            if page.status == 200 && page.body.to_lowercase().contains("contact:") {
                security_txt_found = true;
                ctx.entity("url", &page.url, "security.txt");
                break;
            }
        }
    }
    if !security_txt_found {
        ctx.finding(
            "Crawler",
            "crawler:security-txt-missing",
            "Info",
            "No security.txt",
            "No contact policy found at /.well-known/security.txt.",
            "Publish security.txt so researchers can report issues to you.",
        );
    }
    let mut status_map: BTreeMap<u16, usize> = BTreeMap::new();
    let mut checked = 0usize;
    for link in ctx.links.clone().into_iter().take(30) {
        if let Some((status, _)) = head_status(client, &link).await {
            *status_map.entry(status).or_insert(0) += 1;
            ctx.entity("url", &link, &format!("HTTP {status}"));
            ctx.relate("host", &ctx.host.clone(), "links_to", "url", &link);
            if status >= 500 {
                ctx.finding(
                    "Crawler",
                    &format!("crawler:5xx:{}", link),
                    "Low",
                    "Linked page returns a server error",
                    &format!("{link} returned HTTP {status}"),
                    "Fix the origin error or remove the link.",
                );
            }
        }
        checked += 1;
        tokio::time::sleep(Duration::from_millis(90)).await;
    }
    let map = status_map
        .iter()
        .map(|(s, n)| format!("{s} x{n}"))
        .collect::<Vec<_>>()
        .join(", ");
    ctx.agent(
        "Crawler",
        "done",
        &format!("Checked {checked} links: {}", if map.is_empty() { "no responses".into() } else { map }),
    );
}

async fn phase_api(ctx: &mut Ctx, client: &reqwest::Client) {
    ctx.agent("API Surface", "running", "Checking common API paths by status only");
    let mut hints: Vec<String> = ctx
        .links
        .iter()
        .filter(|l| {
            let lower = l.to_lowercase();
            lower.contains("/api/") || lower.contains("swagger") || lower.contains("openapi") || lower.contains("graphql")
        })
        .cloned()
        .collect();
    if let Some(page) = &ctx.homepage {
        let lower = page.body.to_lowercase();
        for marker in ["/api/", "swagger", "openapi", "graphql"] {
            if lower.contains(marker) {
                hints.push(format!("homepage mentions {marker}"));
            }
        }
    }
    let paths = [
        "/api/", "/api/docs", "/swagger", "/swagger-ui/", "/swagger-ui.html",
        "/openapi.json", "/api/openapi.json", "/graphql", "/graphiql", "/.well-known/openid-configuration",
    ];
    let mut answering = Vec::new();
    for path in paths {
        if let Some((status, _)) = head_status(client, &format!("https://{}{}", ctx.host, path)).await {
            if status != 404 {
                answering.push(format!("{path} HTTP {status}"));
                ctx.entity("url", &format!("https://{}{}", ctx.host, path), &format!("API surface HTTP {status}"));
            }
        }
        tokio::time::sleep(Duration::from_millis(70)).await;
    }
    if !answering.is_empty() {
        let docs_public = answering.iter().any(|a| {
            (a.contains("swagger") || a.contains("openapi") || a.contains("graphiql")) && a.contains("200")
        });
        ctx.finding(
            "API Surface",
            "api:surface-answers",
            if docs_public { "Medium" } else { "Info" },
            "API surface paths answer",
            &answering.join(", "),
            "Confirm API docs and explorers are authenticated or disabled in production, and every endpoint enforces auth.",
        );
    }
    // HTTP methods via OPTIONS on the homepage.
    let options = client
        .request(reqwest::Method::OPTIONS, format!("https://{}/", ctx.host))
        .send()
        .await;
    if let Ok(resp) = options {
        if let Some(allow) = resp.headers().get("allow").and_then(|v| v.to_str().ok()) {
            ctx.entity("technology", &format!("OPTIONS Allow: {allow}"), "HTTP methods");
            let upper = allow.to_uppercase();
            if upper.contains("PUT") || upper.contains("DELETE") || upper.contains("TRACE") {
                ctx.finding(
                    "API Surface",
                    "api:methods",
                    "Low",
                    "OPTIONS advertises write or TRACE methods",
                    allow,
                    "Disable TRACE and confirm write methods require authentication.",
                );
            }
        }
    }
    hints.sort();
    hints.dedup();
    ctx.agent(
        "API Surface",
        "done",
        &format!("{} answering paths, {} hints", answering.len(), hints.len()),
    );
}

async fn phase_exposure(ctx: &mut Ctx, client: &reqwest::Client) {
    ctx.agent("Exposure", "running", "HEAD-only status checks on sensitive paths, bodies never downloaded");
    let paths: [(&str, &str, &str); 24] = [
        ("/.env", "Critical", "Environment file"),
        ("/.env.local", "Critical", "Local environment file"),
        ("/.git/HEAD", "Critical", "Git repository metadata"),
        ("/.git/config", "Critical", "Git config"),
        ("/.svn/entries", "High", "SVN metadata"),
        ("/wp-config.php.bak", "High", "WordPress config backup"),
        ("/config.php.bak", "High", "Config backup"),
        ("/backup.zip", "High", "Backup archive"),
        ("/backup.sql", "High", "Database dump"),
        ("/db.sql", "High", "Database dump"),
        ("/dump.sql", "High", "Database dump"),
        ("/.aws/credentials", "Critical", "AWS credentials file"),
        ("/id_rsa", "Critical", "Private key file"),
        ("/.DS_Store", "Low", "macOS folder metadata"),
        ("/phpinfo.php", "Medium", "phpinfo page"),
        ("/server-status", "Medium", "Apache server status"),
        ("/actuator/env", "High", "Spring actuator environment"),
        ("/actuator/health", "Info", "Spring actuator health"),
        ("/.well-known/security.txt", "Info", "security.txt"),
        ("/admin", "Info", "Admin path"),
        ("/login", "Info", "Login path"),
        ("/wp-admin/", "Info", "WordPress admin"),
        ("/debug", "Medium", "Debug path"),
        ("/console", "Medium", "Console path"),
    ];
    let mut hits = Vec::new();
    for (path, severity, title) in paths {
        if let Some((status, headers)) = head_status(client, &format!("https://{}{}", ctx.host, path)).await {
            if status == 200 {
                hits.push(format!("{path} HTTP 200"));
                ctx.entity("url", &format!("https://{}{}", ctx.host, path), &format!("{title} HTTP 200"));
                if severity != "Info" || path == "/admin" || path == "/login" {
                    ctx.finding(
                        "Exposure",
                        &format!("exposed:{path}"),
                        severity,
                        &format!("{title} exposed: {path}"),
                        "HEAD request returned HTTP 200. Body was not downloaded.",
                        "Block it at the server now and rotate any secrets it may contain.",
                    );
                }
                let cache = headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("cache-control"))
                    .map(|(_, v)| v.to_lowercase())
                    .unwrap_or_default();
                if (path.contains("admin") || path.contains("login") || path.contains("actuator"))
                    && !cache.contains("no-store")
                    && !cache.contains("private")
                {
                    ctx.finding(
                        "Exposure",
                        &format!("cache:{path}"),
                        "Low",
                        &format!("Sensitive page may be cached: {path}"),
                        &format!("Cache-Control: {}", if cache.is_empty() { "missing".into() } else { cache }),
                        "Send Cache-Control: no-store on authenticated and sensitive pages.",
                    );
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    // Directory listing markers on a few common folders, title only.
    for path in ["/uploads/", "/files/", "/backup/", "/static/"] {
        if let Ok(page) = fetch_page(client, &format!("https://{}{}", ctx.host, path), 32 * 1024).await {
            let lower = page.body.to_lowercase();
            if page.status == 200
                && (lower.contains("index of /") || lower.contains("directory listing"))
            {
                ctx.finding(
                    "Exposure",
                    &format!("exposed:listing:{path}"),
                    "Medium",
                    &format!("Directory listing enabled: {path}"),
                    "Page title markers indicate an auto-generated index.",
                    "Disable autoindex and serve an explicit index page or 403.",
                );
            }
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    ctx.agent(
        "Exposure",
        "done",
        &format!("{} paths returned 200: {}", hits.len(), hits.join(", ")),
    );
}

fn phase_headers(ctx: &mut Ctx) {
    ctx.agent("Headers", "running", "Analyzing security headers, CSP, HSTS, cookies, and CORS");
    let Some(page) = ctx.homepage.clone() else {
        ctx.agent("Headers", "done", "No homepage response to analyze");
        return;
    };
    let checks: [(&str, &str, &str, &str); 6] = [
        ("strict-transport-security", "Medium", "HSTS missing", "Add Strict-Transport-Security with a long max-age."),
        ("content-security-policy", "Medium", "CSP missing", "Add a Content-Security-Policy to limit script injection impact."),
        ("x-frame-options", "Low", "Clickjacking header missing", "Add X-Frame-Options or CSP frame-ancestors."),
        ("x-content-type-options", "Low", "MIME sniffing header missing", "Add X-Content-Type-Options: nosniff."),
        ("referrer-policy", "Low", "Referrer-Policy missing", "Add a Referrer-Policy to limit URL leakage."),
        ("permissions-policy", "Low", "Permissions-Policy missing", "Add a Permissions-Policy for camera, mic, and location."),
    ];
    for (header, severity, title, fix) in checks {
        let present = page.header(header).is_some()
            || (header == "x-frame-options"
                && page
                    .header("content-security-policy")
                    .map(|c| c.to_lowercase().contains("frame-ancestors"))
                    .unwrap_or(false));
        if !present {
            ctx.finding(
                "Headers",
                &format!("header:missing:{header}"),
                severity,
                title,
                &format!("Header {header} was absent on {}", page.url),
                fix,
            );
        }
    }
    if let Some(hsts) = page.header("strict-transport-security") {
        let lower = hsts.to_lowercase();
        let max_age: u64 = lower
            .split("max-age=")
            .nth(1)
            .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        if max_age < 15_552_000 {
            ctx.finding(
                "Headers",
                "header:hsts-short",
                "Low",
                "HSTS max-age is short",
                &hsts,
                "Raise HSTS max-age to at least 15552000 (180 days), ideally one year with includeSubDomains.",
            );
        }
        if !lower.contains("includesubdomains") {
            ctx.finding(
                "Headers",
                "header:hsts-no-subdomains",
                "Info",
                "HSTS does not cover subdomains",
                &hsts,
                "Add includeSubDomains once every subdomain serves HTTPS, then consider preload.",
            );
        }
    }
    if let Some(csp) = page.header("content-security-policy") {
        for (suffix, title, severity, evidence) in analyze_csp(&csp) {
            ctx.finding(
                "Headers",
                &format!("csp:{suffix}"),
                &severity,
                &title,
                &evidence,
                "Tighten the policy, remove unsafe directives, and use nonces or hashes for inline scripts.",
            );
        }
    }
    for cookie in page.headers_all("set-cookie") {
        let name = cookie.split('=').next().unwrap_or("cookie").trim().to_string();
        let missing = cookie_missing_flags(&cookie);
        if !missing.is_empty() {
            let sensitive = ["session", "auth", "token", "sid", "jwt"]
                .iter()
                .any(|m| name.to_lowercase().contains(m));
            ctx.finding(
                "Headers",
                &format!("cookie:flags:{name}"),
                if sensitive { "Medium" } else { "Low" },
                &format!("Cookie {name} is missing flags"),
                &format!("Missing: {}", missing.join(", ")),
                "Set Secure, HttpOnly, and SameSite=Lax or Strict on session cookies.",
            );
        }
    }
    if let Some(cors) = page.header("access-control-allow-origin") {
        if cors.trim() == "*" {
            let credentials = page
                .header("access-control-allow-credentials")
                .map(|v| v.to_lowercase().contains("true"))
                .unwrap_or(false);
            ctx.finding(
                "Headers",
                "header:cors-wildcard",
                if credentials { "High" } else { "Medium" },
                "CORS allows any origin",
                &format!("Access-Control-Allow-Origin: *{}", if credentials { " with credentials" } else { "" }),
                "Restrict CORS to trusted origins, especially on authenticated APIs.",
            );
        }
    }
    if let Some(server) = page.header("server") {
        if server.chars().any(|c| c.is_ascii_digit()) {
            ctx.finding(
                "Headers",
                "header:server-version",
                "Low",
                "Server header reveals a version",
                &server,
                "Remove version numbers from the Server header.",
            );
        }
    }
    let count = ctx.findings.iter().filter(|f| f.agent == "Headers").count();
    ctx.agent("Headers", "done", &format!("{count} header, CSP, cookie, or CORS findings"));
}

fn build_report(ctx: &Ctx, score: i64, diff: &FindingDiff) -> String {
    let mut out = format!("# Midori security report: {}\n\n", ctx.host);
    out.push_str(&format!(
        "- Mode: {}\n- Hardening score: {score}/100\n- Findings: {} ({} critical, {} high, {} medium, {} low, {} info)\n\n",
        if ctx.mode == "blue" { "Blue team" } else { "Red team" },
        ctx.findings.len(),
        ctx.findings.iter().filter(|f| f.severity == "Critical").count(),
        ctx.findings.iter().filter(|f| f.severity == "High").count(),
        ctx.findings.iter().filter(|f| f.severity == "Medium").count(),
        ctx.findings.iter().filter(|f| f.severity == "Low").count(),
        ctx.findings.iter().filter(|f| f.severity == "Info").count(),
    ));
    out.push_str("Score formula: start at 100. Critical minus 25 each capped at 50, High minus 12 capped at 36, Medium minus 6 capped at 30, Low minus 2 capped at 14, Info minus 0.\n\n");
    out.push_str(&ctx.plan);
    out.push_str("\n## Retest diff\n\n");
    if diff.new_keys.is_empty() && diff.fixed_keys.is_empty() && diff.still_present_keys.is_empty() {
        out.push_str("No previous operation on this target to compare against.\n\n");
    } else {
        out.push_str(&format!(
            "- New: {}\n- Fixed: {}\n- Still present: {}\n\n",
            if diff.new_keys.is_empty() { "none".into() } else { diff.new_keys.join(", ") },
            if diff.fixed_keys.is_empty() { "none".into() } else { diff.fixed_keys.join(", ") },
            if diff.still_present_keys.is_empty() { "none".into() } else { diff.still_present_keys.join(", ") },
        ));
    }
    out.push_str("## Findings\n\n");
    if ctx.findings.is_empty() {
        out.push_str("No findings from the native checks. Clean surface.\n\n");
    } else {
        out.push_str("| Severity | Agent | Finding | Evidence | Remediation |\n| --- | --- | --- | --- | --- |\n");
        for f in &ctx.findings {
            let clean = |s: &str| s.replace('|', "/").replace('\n', " ");
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} |\n",
                f.severity,
                f.agent,
                clean(&f.title),
                clean(&f.evidence),
                clean(&f.remediation)
            ));
        }
        out.push('\n');
    }
    out.push_str("## Blue team priority queue\n\n");
    let mut queue: Vec<&Finding> = ctx
        .findings
        .iter()
        .filter(|f| f.severity != "Info")
        .collect();
    queue.sort_by_key(|f| severity_rank(&f.severity));
    if queue.is_empty() {
        out.push_str("Nothing above Info severity. Keep monitoring and retest after changes.\n\n");
    } else {
        for (i, f) in queue.iter().enumerate() {
            out.push_str(&format!(
                "{}. [{}] {}: {}\n",
                i + 1,
                f.severity,
                f.title,
                f.remediation
            ));
        }
        out.push('\n');
    }
    out.push_str("## Knowledge graph summary\n\n");
    let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &ctx.entities {
        *by_kind.entry(e.kind.as_str()).or_insert(0) += 1;
    }
    for (kind, count) in by_kind {
        out.push_str(&format!("- {kind}: {count}\n"));
    }
    out.push_str(&format!("- relations: {}\n\n", ctx.relations.len()));
    out.push_str("## Agent log\n\n```text\n");
    for line in &ctx.log {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("```\n");
    out
}

/// Run the full 16-agent pipeline against one authorized host.
/// `previous_keys` enables the retest diff.
pub async fn run_operation(
    target_raw: &str,
    objective: &str,
    mode: &str,
    previous_keys: &[String],
    progress: Option<ProgressFn>,
) -> Result<OperationResult, String> {
    let host = clean_target(target_raw)
        .ok_or_else(|| "Give me one valid host, like example.com.".to_string())?;
    let mode = if mode == "blue" { "blue" } else { "red" };
    let mut ctx = Ctx::new(&host, objective, mode, progress);
    ctx.agent("Orchestrator", "running", &format!("Scope locked to {host}, authorized target only"));
    ctx.agent("Orchestrator", "done", "Scope lock confirmed, defensive checks only");
    ctx.agent("Planner", "running", "Writing operation plan and rules of engagement");
    ctx.plan = build_plan(&host, objective, mode);
    ctx.emit(json!({ "type": "security_plan", "host": host, "plan": ctx.plan }));
    ctx.agent("Planner", "done", "Plan ready: scope, phases, rate limits, stop conditions");

    let client = http_client()?;
    phase_dns(&mut ctx, &client).await;
    phase_subdomains(&mut ctx, &client).await;
    phase_email(&mut ctx, &client).await;
    phase_ports(&mut ctx).await;
    phase_tls(&mut ctx).await;
    phase_web(&mut ctx, &client).await;
    phase_crawler(&mut ctx, &client).await;
    phase_api(&mut ctx, &client).await;
    phase_exposure(&mut ctx, &client).await;
    phase_headers(&mut ctx);

    ctx.agent("Analyst", "running", "Ranking findings, computing hardening score and retest diff");
    ctx.findings
        .sort_by(|a, b| severity_rank(&a.severity).cmp(&severity_rank(&b.severity)).then(a.key.cmp(&b.key)));
    let score = hardening_score(&ctx.findings);
    let diff = if previous_keys.is_empty() {
        FindingDiff::default()
    } else {
        diff_findings(previous_keys, &ctx.findings)
    };
    ctx.agent(
        "Analyst",
        "done",
        &format!(
            "Score {score}/100, {} findings, diff new {} fixed {} still {}",
            ctx.findings.len(),
            diff.new_keys.len(),
            diff.fixed_keys.len(),
            diff.still_present_keys.len()
        ),
    );
    ctx.agent("Blue Team", "running", "Building remediation checklist and priority queue");
    let actionable = ctx.findings.iter().filter(|f| f.severity != "Info").count();
    ctx.agent(
        "Blue Team",
        "done",
        &format!("{actionable} actionable fixes queued by severity"),
    );
    ctx.entities = dedupe_entities(std::mem::take(&mut ctx.entities));
    ctx.relations = dedupe_relations(std::mem::take(&mut ctx.relations));
    ctx.agent("Reporter", "running", "Building markdown report with plan, graph, and agent log");
    let report = build_report(&ctx, score, &diff);
    ctx.agent("Reporter", "done", "Report ready for download");

    let top: Vec<String> = ctx
        .findings
        .iter()
        .take(8)
        .map(|f| format!("- **[{sev}] {title}** {evidence}", sev = f.severity, title = f.title, evidence = f.evidence))
        .collect();
    let summary = format!(
        "## Security operation: {host}\n\n- Mode: {}\n- Hardening score: **{score}/100**\n- Findings: {} total\n- Open ports: {}\n- Diff vs previous: {} new, {} fixed, {} still present\n\n### Top findings\n\n{}\n",
        if mode == "blue" { "Blue team" } else { "Red team" },
        ctx.findings.len(),
        if ctx.open_ports.is_empty() {
            "none of the 32 checked".into()
        } else {
            ctx.open_ports.iter().map(|(p, n, _)| format!("{p} {n}")).collect::<Vec<_>>().join(", ")
        },
        diff.new_keys.len(),
        diff.fixed_keys.len(),
        diff.still_present_keys.len(),
        if top.is_empty() { "No findings. Clean surface.".into() } else { top.join("\n") }
    );
    Ok(OperationResult {
        host,
        objective: ctx.objective.clone(),
        mode: mode.to_string(),
        plan: ctx.plan.clone(),
        score,
        findings: ctx.findings.clone(),
        entities: ctx.entities.clone(),
        relations: ctx.relations.clone(),
        agents: ctx.agents.clone(),
        agent_log: ctx.log.clone(),
        diff,
        summary,
        report,
    })
}

/* ---------- Optional sandbox tool runner (allowlisted) ---------- */

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SandboxTool {
    pub name: String,
    pub available: bool,
    pub path: Option<String>,
    pub description: String,
    pub install_hint: String,
    pub runnable: bool,
}

pub fn sandbox_availability() -> Vec<SandboxTool> {
    let defs = [
        ("docker", "Container runtime detection only. Midori never pulls images or starts containers for you.", "Install Docker Desktop from docker.com", false),
        ("wsl", "Windows Subsystem for Linux detection only.", "Run wsl --install in an admin PowerShell", false),
        ("nmap", "Read-only service and version scan of the scope host, top ports.", "Install from nmap.org or: winget install Insecure.Nmap", true),
        ("whatweb", "Web technology fingerprint of the scope host homepage.", "Install via WSL: sudo apt install whatweb", true),
        ("nuclei", "Safe-template checks only: ssl, headers, misconfiguration tags, rate limited.", "Install from projectdiscovery.io or: go install github.com/projectdiscovery/nuclei/v3/cmd/nuclei@latest", true),
    ];
    defs.iter()
        .map(|(name, description, hint, runnable)| {
            let path = find_program(name);
            SandboxTool {
                name: name.to_string(),
                available: path.is_some(),
                path,
                description: description.to_string(),
                install_hint: hint.to_string(),
                runnable: *runnable,
            }
        })
        .collect()
}

/// Build the exact allowlisted command. No shell, fixed arguments, and
/// the target must clean to exactly the scope host. Anything else is
/// rejected, which blocks injection and scope widening.
pub fn sandbox_command(tool: &str, target_raw: &str, scope_host: &str) -> Result<(String, Vec<String>), String> {
    let target = clean_target(target_raw)
        .ok_or_else(|| "Target is not a valid host.".to_string())?;
    let scope = clean_target(scope_host)
        .ok_or_else(|| "Scope host is not a valid host.".to_string())?;
    if target != scope {
        return Err(format!(
            "Sandbox tools are scope-locked: target {target} does not equal the authorized host {scope}."
        ));
    }
    match tool {
        "nmap" => Ok((
            "nmap".into(),
            vec![
                "-sV".into(),
                "--top-ports".into(),
                "100".into(),
                "-T3".into(),
                "--host-timeout".into(),
                "120s".into(),
                "--max-retries".into(),
                "1".into(),
                target,
            ],
        )),
        "whatweb" => Ok((
            "whatweb".into(),
            vec![
                "--no-errors".into(),
                "-a".into(),
                "1".into(),
                format!("https://{target}/"),
            ],
        )),
        "nuclei" => Ok((
            "nuclei".into(),
            vec![
                "-u".into(),
                format!("https://{target}"),
                "-tags".into(),
                "ssl,headers,misconfig".into(),
                "-etags".into(),
                "intrusive,dos,fuzz,bruteforce".into(),
                "-rate-limit".into(),
                "10".into(),
                "-timeout".into(),
                "5".into(),
                "-silent".into(),
                "-no-color".into(),
            ],
        )),
        _ => Err(format!(
            "Tool {tool} is not allowlisted. Allowed: nmap, whatweb, nuclei."
        )),
    }
}

pub async fn run_sandbox_tool(tool: &str, target_raw: &str, scope_host: &str) -> Result<String, String> {
    let (program, args) = sandbox_command(tool, target_raw, scope_host)?;
    let path = find_program(&program)
        .ok_or_else(|| format!("{program} is not installed on this PC."))?;
    let output = run_capture(&path, &args, &[], Duration::from_secs(180))
        .await
        .ok_or_else(|| format!("{program} timed out or failed to start."))?;
    Ok(format!(
        "$ {program} {}\n\n{}",
        args.join(" "),
        output.chars().take(12000).collect::<String>()
    ))
}

/* ---------- MCP server mode (stdio JSON-RPC 2.0) ---------- */

pub fn mcp_tool_schemas() -> Value {
    json!([
        {
            "name": "security_plan",
            "description": "Build the operation plan for one authorized host without scanning.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "objective": { "type": "string" },
                    "mode": { "type": "string", "enum": ["red", "blue"] }
                },
                "required": ["target"]
            }
        },
        {
            "name": "security_scan",
            "description": "Run the authorized 16-agent defensive pipeline on one host. Requires authorized=true.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "objective": { "type": "string" },
                    "mode": { "type": "string", "enum": ["red", "blue"] },
                    "authorized": { "type": "boolean" }
                },
                "required": ["target", "authorized"]
            }
        },
        {
            "name": "security_operations",
            "description": "List past security operations stored by Midori.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "security_report",
            "description": "Fetch the markdown report for one operation id.",
            "inputSchema": {
                "type": "object",
                "properties": { "id": { "type": "string" } },
                "required": ["id"]
            }
        }
    ])
}

/// Parse one JSON-RPC request line. Returns (id, method, params).
pub fn parse_mcp_request(line: &str) -> Result<(Value, String, Value), String> {
    let value: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
    if value.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        return Err("jsonrpc must be 2.0".into());
    }
    let id = value.get("id").cloned().unwrap_or(Value::Null);
    let method = value
        .get("method")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "method is required".to_string())?
        .to_string();
    let params = value.get("params").cloned().unwrap_or(json!({}));
    Ok((id, method, params))
}

fn mcp_result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn mcp_error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn mcp_text(id: &Value, text: &str, is_error: bool) -> Value {
    mcp_result(
        id,
        json!({
            "content": [{ "type": "text", "text": text }],
            "isError": is_error
        }),
    )
}

/// Run the MCP stdio loop. Reuses the same engine and database as the
/// web app. Notifications (no id) get no response.
pub async fn run_mcp_server(db: crate::db::Database) {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();
    let mut stdout = tokio::io::stdout();
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        let (id, method, params) = match parse_mcp_request(&line) {
            Ok(parsed) => parsed,
            Err(e) => {
                let resp = mcp_error(&Value::Null, -32700, &e);
                let _ = stdout.write_all(format!("{resp}\n").as_bytes()).await;
                let _ = stdout.flush().await;
                continue;
            }
        };
        if id.is_null() && method.starts_with("notifications/") {
            continue;
        }
        let response = match method.as_str() {
            "initialize" => mcp_result(
                &id,
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "midori-security", "version": env!("CARGO_PKG_VERSION") }
                }),
            ),
            "ping" => mcp_result(&id, json!({})),
            "tools/list" => mcp_result(&id, json!({ "tools": mcp_tool_schemas() })),
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                match name {
                    "security_plan" => {
                        let target = args.get("target").and_then(|v| v.as_str()).unwrap_or("");
                        match clean_target(target) {
                            Some(host) => mcp_text(
                                &id,
                                &build_plan(
                                    &host,
                                    args.get("objective").and_then(|v| v.as_str()).unwrap_or(""),
                                    args.get("mode").and_then(|v| v.as_str()).unwrap_or("red"),
                                ),
                                false,
                            ),
                            None => mcp_text(&id, "Give one valid host, like example.com.", true),
                        }
                    }
                    "security_scan" => {
                        let authorized = args
                            .get("authorized")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        if !authorized {
                            mcp_text(
                                &id,
                                "Refused: security_scan requires authorized=true. Only scan targets you own or are authorized to test.",
                                true,
                            )
                        } else {
                            let target = args.get("target").and_then(|v| v.as_str()).unwrap_or("");
                            let previous = clean_target(target)
                                .and_then(|host| db.previous_sec_finding_keys(&host, None).ok())
                                .unwrap_or_default();
                            match run_operation(
                                target,
                                args.get("objective").and_then(|v| v.as_str()).unwrap_or(""),
                                args.get("mode").and_then(|v| v.as_str()).unwrap_or("red"),
                                &previous,
                                None,
                            )
                            .await
                            {
                                Ok(result) => {
                                    let op_id = uuid::Uuid::new_v4().to_string();
                                    let _ = db.save_sec_operation(&op_id, &result, None);
                                    mcp_text(
                                        &id,
                                        &format!("Operation id: {op_id}\n\n{}\n\n{}", result.summary, result.report),
                                        false,
                                    )
                                }
                                Err(e) => mcp_text(&id, &e, true),
                            }
                        }
                    }
                    "security_operations" => match db.list_sec_operations(30) {
                        Ok(ops) => mcp_text(
                            &id,
                            &serde_json::to_string_pretty(&ops).unwrap_or_default(),
                            false,
                        ),
                        Err(e) => mcp_text(&id, &e.to_string(), true),
                    },
                    "security_report" => {
                        let op_id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        match db.get_sec_operation(op_id) {
                            Ok(Some(op)) => mcp_text(&id, &op.report, false),
                            Ok(None) => mcp_text(&id, "Operation not found.", true),
                            Err(e) => mcp_text(&id, &e.to_string(), true),
                        }
                    }
                    _ => mcp_error(&id, -32602, &format!("Unknown tool: {name}")),
                }
            }
            _ => mcp_error(&id, -32601, &format!("Method not found: {method}")),
        };
        let _ = stdout.write_all(format!("{response}\n").as_bytes()).await;
        let _ = stdout.flush().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(key: &str, severity: &str) -> Finding {
        Finding {
            key: key.into(),
            agent: "Analyst".into(),
            severity: severity.into(),
            title: key.into(),
            evidence: String::new(),
            remediation: String::new(),
        }
    }

    #[test]
    fn cleans_and_rejects_targets() {
        assert_eq!(clean_target("https://Example.com/path?x=1").as_deref(), Some("example.com"));
        assert_eq!(clean_target("mumer.info").as_deref(), Some("mumer.info"));
        assert_eq!(clean_target("not a host"), None);
        assert_eq!(clean_target("example.com; rm -rf /"), None);
        assert_eq!(clean_target("user@example.com"), None);
        assert_eq!(clean_target("example.com:8080"), None);
        assert_eq!(clean_target(""), None);
        assert_eq!(registrable_domain("api.example.com"), "example.com");
    }

    #[test]
    fn score_formula_with_caps() {
        assert_eq!(hardening_score(&[]), 100);
        assert_eq!(hardening_score(&[finding("a", "Critical")]), 75);
        let many: Vec<Finding> = (0..10).map(|i| finding(&format!("c{i}"), "Critical")).collect();
        assert_eq!(hardening_score(&many), 50);
        let mixed = vec![finding("a", "High"), finding("b", "Medium"), finding("c", "Info")];
        assert_eq!(hardening_score(&mixed), 82);
    }

    #[test]
    fn diff_by_stable_key() {
        let previous = vec!["a".to_string(), "b".to_string()];
        let current = vec![finding("b", "Low"), finding("c", "High")];
        let diff = diff_findings(&previous, &current);
        assert_eq!(diff.new_keys, vec!["c"]);
        assert_eq!(diff.fixed_keys, vec!["a"]);
        assert_eq!(diff.still_present_keys, vec!["b"]);
    }

    #[test]
    fn graph_dedupe() {
        let entities = dedupe_entities(vec![
            Entity { kind: "host".into(), value: "example.com".into(), detail: "short".into() },
            Entity { kind: "host".into(), value: "example.com".into(), detail: "longer detail".into() },
            Entity { kind: "ip".into(), value: "1.2.3.4".into(), detail: String::new() },
        ]);
        assert_eq!(entities.len(), 2);
        assert_eq!(entities[0].detail, "longer detail");
        let rel = Relation {
            from_kind: "host".into(),
            from_value: "example.com".into(),
            relation: "resolves_to".into(),
            to_kind: "ip".into(),
            to_value: "1.2.3.4".into(),
        };
        assert_eq!(dedupe_relations(vec![rel.clone(), rel]).len(), 1);
    }

    #[test]
    fn csp_analysis() {
        let weak = analyze_csp("default-src 'self' 'unsafe-inline' 'unsafe-eval' *");
        let keys: Vec<&str> = weak.iter().map(|w| w.0.as_str()).collect();
        assert!(keys.contains(&"unsafe-inline"));
        assert!(keys.contains(&"unsafe-eval"));
        assert!(keys.contains(&"wildcard"));
        let strong = analyze_csp(
            "default-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'self'",
        );
        assert!(strong.is_empty());
    }

    #[test]
    fn email_policy_parsing() {
        assert_eq!(parse_spf("v=spf1 include:_spf.google.com -all").1, None);
        assert!(parse_spf("v=spf1 +all").1.is_some());
        assert!(parse_spf("v=spf1 ?all").1.is_some());
        assert_eq!(parse_dmarc("v=DMARC1; p=reject; pct=100").1, None);
        assert!(parse_dmarc("v=DMARC1; p=none").1.is_some());
        assert!(parse_dmarc("v=DMARC1; p=quarantine; pct=50").1.is_some());
    }

    #[test]
    fn cookie_flags() {
        assert!(cookie_missing_flags("sid=1; Secure; HttpOnly; SameSite=Lax").is_empty());
        assert_eq!(cookie_missing_flags("sid=1; Path=/").len(), 3);
        assert_eq!(cookie_missing_flags("sid=1; Secure").len(), 2);
    }

    #[test]
    fn sandbox_allowlist_rejects_injection_and_other_hosts() {
        let (program, args) = sandbox_command("nmap", "example.com", "example.com").unwrap();
        assert_eq!(program, "nmap");
        assert_eq!(args.last().unwrap(), "example.com");
        assert!(sandbox_command("nmap", "other.com", "example.com").is_err());
        assert!(sandbox_command("nmap", "example.com; rm -rf /", "example.com").is_err());
        assert!(sandbox_command("nmap", "example.com -oX /tmp/x", "example.com").is_err());
        assert!(sandbox_command("metasploit", "example.com", "example.com").is_err());
        assert!(sandbox_command("docker", "example.com", "example.com").is_err());
        let (_, args) = sandbox_command("nuclei", "example.com", "example.com").unwrap();
        assert!(args.iter().any(|a| a.contains("intrusive")));
    }

    #[test]
    fn mcp_protocol_parsing_and_schemas() {
        let (id, method, params) = parse_mcp_request(
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"security_plan","arguments":{"target":"example.com"}}}"#,
        )
        .unwrap();
        assert_eq!(id, json!(7));
        assert_eq!(method, "tools/call");
        assert_eq!(params["name"], "security_plan");
        assert!(parse_mcp_request(r#"{"id":1,"method":"ping"}"#).is_err());
        assert!(parse_mcp_request("not json").is_err());
        let schemas = mcp_tool_schemas();
        let names: Vec<&str> = schemas
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec!["security_plan", "security_scan", "security_operations", "security_report"]
        );
        let scan = &schemas[1];
        assert_eq!(scan["inputSchema"]["required"][1], "authorized");
    }

    #[test]
    fn plan_states_boundary() {
        let plan = build_plan("example.com", "Check posture", "blue");
        assert!(plan.contains("Scope is locked to this one host"));
        assert!(plan.contains("No exploitation"));
        assert!(plan.contains("Blue team"));
        assert_eq!(AGENTS.len(), 16);
    }
}
