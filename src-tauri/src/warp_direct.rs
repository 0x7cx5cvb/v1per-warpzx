use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const WIREPROXY: &str = "wireproxy.exe";
const TRACE_URL: &str = "https://www.cloudflare.com/cdn-cgi/trace";
const WARP_ENDPOINTS: [&str; 4] = [
    "162.159.192.1:2408",
    "162.159.192.1:500",
    "162.159.192.1:1701",
    "162.159.192.1:4500",
];

static RUNNING: OnceLock<Mutex<Option<Child>>> = OnceLock::new();
static CURRENT: OnceLock<Mutex<Option<Value>>> = OnceLock::new();

fn running_lock() -> &'static Mutex<Option<Child>> {
    RUNNING.get_or_init(|| Mutex::new(None))
}

fn current_lock() -> &'static Mutex<Option<Value>> {
    CURRENT.get_or_init(|| Mutex::new(None))
}

fn dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join("AppData")
                .join("Local")
        });
    base.join("warp-cloudflare-gui")
}

fn state_file() -> PathBuf {
    dir().join("warp-direct.json")
}

fn conf_file() -> PathBuf {
    dir().join("warp-direct.conf")
}

fn log_file() -> PathBuf {
    dir().join("warp-direct.log")
}

pub fn tunnel_path() -> Result<String, String> {
    if let Some(path) = std::env::var_os("WARP_WIREPROXY") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path.to_string_lossy().into_owned());
        }
    }

    for dir in resource_dirs() {
        let path = dir.join("bin").join(WIREPROXY);
        if path.is_file() {
            return Ok(path.to_string_lossy().into_owned());
        }
        let path = dir.join(WIREPROXY);
        if path.is_file() {
            return Ok(path.to_string_lossy().into_owned());
        }
    }

    let fallback = PathBuf::from("resources").join("bin").join(WIREPROXY);
    Ok(fallback.to_string_lossy().into_owned())
}

fn resource_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("src-tauri").join("resources"));
        dirs.push(cwd.join("resources"));
        dirs.push(cwd);
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("resources"));
            dirs.push(parent.to_path_buf());
        }
    }

    dirs
}

pub fn available() -> Result<bool, String> {
    let path = tunnel_path()?;
    Ok(std::path::Path::new(&path).is_file())
}

pub fn port_of(value: f64) -> Result<f64, String> {
    Ok(value)
}

pub async fn register() -> Result<Value, String> {
    let secret = x25519_dalek::StaticSecret::random_from_rng(rand_core::OsRng);
    let public = x25519_dalek::PublicKey::from(&secret);
    let key = STANDARD.encode(public.as_bytes());
    let own = STANDARD.encode(secret.to_bytes());
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .post("https://api.cloudflareclient.com/v0a2158/reg")
        .header("Content-Type", "application/json")
        .header("CF-Client-Version", "a-6.10-2158")
        .header("User-Agent", "okhttp/3.12.1")
        .header("Accept", "application/json")
        .json(&serde_json::json!({
            "key": key,
            "install_id": "",
            "fcm_token": "",
            "tos": iso_now(),
            "model": "PC",
            "serial_number": "",
            "locale": "en_US",
            "type": "Windows",
            "warp_enabled": true,
        }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    let addrs = &body["config"]["interface"]["addresses"];
    let address = addrs["v4"].as_str().unwrap_or("");
    let address6 = addrs["v6"].as_str();
    let peer = &body["config"]["peers"][0];
    let peer_key = peer["public_key"].as_str().unwrap_or("");
    let endpoint = peer["endpoint"]["host"].as_str().unwrap_or("");

    if !status.is_success() || address.is_empty() || peer_key.is_empty() || endpoint.is_empty() {
        return Err(format!(
            "Cloudflare refused the WARP registration (HTTP {}).",
            status.as_u16()
        ));
    }

    Ok(serde_json::json!({
        "privateKey": own,
        "address": address,
        "address6": address6,
        "peerKey": peer_key,
        "endpoint": endpoint,
    }))
}

pub fn config(profile: Value, port: f64) -> Result<String, String> {
    let pk = profile["privateKey"].as_str().unwrap_or("");
    let addr = profile["address"].as_str().unwrap_or("");
    let peer = profile["peerKey"].as_str().unwrap_or("");
    let ep = profile["endpoint"].as_str().unwrap_or("");
    let addr6 = profile["address6"].as_str().filter(|s| !s.is_empty());
    let address = match addr6 {
        Some(a6) => format!("{addr}/32, {a6}/128"),
        None => format!("{addr}/32"),
    };
    let port = port_to_u16(port)?;

    Ok(format!(
        "# Generated by Warp Cloudflare GUI. Delete this file to force a new registration.\n[Interface]\nAddress = {address}\nPrivateKey = {pk}\nDNS = 1.1.1.1\n\n[Peer]\nPublicKey = {peer}\nEndpoint = {ep}\nAllowedIPs = 0.0.0.0/0, ::/0\n\n[HTTP]\nBindAddress = 127.0.0.1:{port}\n"
    ))
}

pub fn forget() -> Result<(), String> {
    let _ = std::fs::remove_file(state_file());
    if let Ok(mut current) = current_lock().lock() {
        *current = None;
    }
    Ok(())
}

pub fn profile() -> Result<Value, String> {
    if let Ok(current) = current_lock().lock() {
        if let Some(profile) = current.as_ref() {
            return Ok(profile.clone());
        }
    }
    Ok(read_profile().unwrap_or(Value::Null))
}

pub async fn stop() -> Result<(), String> {
    let child = running_lock().lock().ok().and_then(|mut g| g.take());
    if let Some(mut child) = child {
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    Ok(())
}

pub async fn start(port: f64) -> Result<Value, String> {
    let port = port_to_u16(port)?;
    warp_direct_start(port, false).await?;
    profile()
}

pub async fn rotate(port: f64) -> Result<Value, String> {
    forget()?;
    let port = port_to_u16(port)?;
    warp_direct_start(port, true).await?;
    if !connected(port).await {
        return Err("The WARP tunnel did not verify warp=on.".into());
    }
    profile()
}

pub async fn warp_direct_start(port: u16, force_new: bool) -> Result<(), String> {
    let exe = tunnel_path()?;
    if !std::path::Path::new(&exe).is_file() {
        return Err("The WARP tunnel (wireproxy) is missing.".into());
    }

    stop().await?;
    let state_f = state_file();
    if force_new {
        let _ = std::fs::remove_file(&state_f);
        if let Ok(mut current) = current_lock().lock() {
            *current = None;
        }
    }
    kill_lingering(port, &["wireproxy"]);

    let profile = match read_profile() {
        Some(profile) => profile,
        None => {
            let profile = register().await?;
            persist_profile(&state_f, &profile);
            profile
        }
    };

    let pk = profile["privateKey"].as_str().unwrap_or("");
    let peer = profile["peerKey"].as_str().unwrap_or("");
    let saved_ep = profile["endpoint"].as_str().unwrap_or("").to_string();
    let a4 = profile["address"].as_str().unwrap_or("");
    let a6 = profile["address6"].as_str().filter(|s| !s.is_empty());
    let addr_line = a6.map_or_else(|| format!("{a4}/32"), |v6| format!("{a4}/32, {v6}/128"));

    if let Ok(mut current) = current_lock().lock() {
        *current = Some(profile.clone());
    }

    let _ = std::fs::create_dir_all(dir());
    let conf_f = conf_file();
    let log_f = log_file();
    let mut endpoints = vec![saved_ep.clone()];
    endpoints.extend(
        WARP_ENDPOINTS
            .iter()
            .filter(|e| **e != saved_ep)
            .map(|e| (*e).to_string()),
    );

    for ep in endpoints.iter().filter(|e| !e.is_empty()) {
        let conf = format!(
            "# Generated by Warp Cloudflare GUI. Delete this file to force a new registration.\n[Interface]\nAddress = {addr_line}\nPrivateKey = {pk}\nDNS = 1.1.1.1\n\n[Peer]\nPublicKey = {peer}\nEndpoint = {ep}\nAllowedIPs = 0.0.0.0/0, ::/0\n\n[HTTP]\nBindAddress = 127.0.0.1:{port}\n"
        );
        let _ = std::fs::write(&conf_f, conf);
        match spawn_warp_tunnel(std::path::Path::new(&exe), &conf_f, &log_f, port).await {
            Ok(()) => {
                if *ep != saved_ep {
                    update_saved_endpoint(&state_f, ep);
                }
                return Ok(());
            }
            Err(Some(e)) => return Err(e),
            Err(None) => stop().await?,
        }
    }

    Err(format!(
        "Cloudflare did not answer the WARP handshake on any address ({}).",
        endpoints
            .iter()
            .filter(|e| !e.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

fn port_to_u16(port: f64) -> Result<u16, String> {
    if !port.is_finite() || port < 1.0 || port > u16::MAX as f64 {
        return Err(format!("Invalid local proxy port: {port}"));
    }
    Ok(port as u16)
}

fn persist_profile(state_f: &std::path::Path, profile: &Value) {
    let _ = std::fs::create_dir_all(dir());
    let _ = std::fs::write(
        state_f,
        serde_json::json!({ "profile": profile, "registeredAt": iso_now() }).to_string(),
    );
}

fn update_saved_endpoint(state_f: &std::path::Path, ep: &str) {
    if let Ok(txt) = std::fs::read_to_string(state_f) {
        if let Ok(mut value) = serde_json::from_str::<Value>(&txt) {
            value["profile"]["endpoint"] = Value::String(ep.to_string());
            let _ = std::fs::write(state_f, value.to_string());
        }
    }
}

fn read_profile() -> Option<Value> {
    let text = std::fs::read_to_string(state_file()).ok()?;
    let stored: Value = serde_json::from_str(&text).ok()?;
    let profile = stored.get("profile")?;
    let has_required = ["privateKey", "address", "peerKey", "endpoint"]
        .into_iter()
        .all(|key| {
            profile
                .get(key)
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.is_empty())
        });
    has_required.then(|| profile.clone())
}

async fn spawn_warp_tunnel(
    exe: &std::path::Path,
    conf_f: &std::path::Path,
    log_f: &std::path::Path,
    port: u16,
) -> Result<(), Option<String>> {
    'start: for attempt in 0..2 {
        let _ = std::fs::write(log_f, "");
        let log_out = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_f)
            .ok();
        let mut cmd = Command::new(exe);
        cmd.args(["-c", &conf_f.to_string_lossy()])
            .stdin(Stdio::null());
        if let Some(file) = log_out {
            if let Ok(file2) = file.try_clone() {
                cmd.stdout(Stdio::from(file)).stderr(Stdio::from(file2));
            } else {
                cmd.stdout(Stdio::null()).stderr(Stdio::null());
            }
        } else {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
        hide_console(&mut cmd);
        let child = cmd.spawn().map_err(|e| Some(e.to_string()))?;
        if let Ok(mut current) = running_lock().lock() {
            *current = Some(child);
        }

        let started = Instant::now();
        let deadline = started + Duration::from_secs(25);
        while Instant::now() < deadline {
            let alive = running_lock()
                .lock()
                .ok()
                .and_then(|mut current| {
                    current
                        .as_mut()
                        .map(|child| child.try_wait().ok().flatten().is_none())
                })
                .unwrap_or(false);
            if !alive {
                let said = tail_warp_log(log_f);
                if attempt == 0 && port_taken(&said) {
                    kill_lingering(port, &["wireproxy"]);
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue 'start;
                }
                if port_taken(&said) {
                    return Err(Some(format!(
                        "Port {port} is used by another program. Close it or pick another port."
                    )));
                }
                return Err(Some(format!(
                    "The WARP tunnel stopped as soon as it started: {said}"
                )));
            }
            if started.elapsed() > Duration::from_secs(8) && handshake_unanswered(&read_log(log_f))
            {
                return Err(None);
            }
            let left = deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u64;
            if ready_probe(port, left.clamp(250, 2_000)) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if !read_log(log_f).contains("Received handshake response") {
            return Err(None);
        }
        return Err(Some(format!(
            "The WARP tunnel did not answer in time: {}",
            tail_warp_log(log_f)
        )));
    }
    Err(Some("The WARP tunnel could not start.".into()))
}

pub fn ready(port: u16) -> bool {
    ready_probe(port, 2_000)
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct WarpTrace {
    pub ip: String,
    pub loc: Option<String>,
    pub warp_on: bool,
}

pub async fn trace_warp(port: u16) -> Result<Option<WarpTrace>, String> {
    let proxy =
        reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .proxy(proxy)
        .timeout(Duration::from_secs(4))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(TRACE_URL)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let body = resp.text().await.unwrap_or_default();
    let warp_on = body.lines().any(|line| line.trim() == "warp=on");
    let Some(ip) = parse_trace_field(&body, "ip") else {
        return Ok(None);
    };

    Ok(Some(WarpTrace {
        ip,
        loc: parse_trace_field(&body, "loc"),
        warp_on,
    })
    .filter(|trace| trace.warp_on))
}

pub async fn connected(port: u16) -> bool {
    trace_warp(port).await.ok().flatten().is_some()
}

pub async fn ipv6_connected(port: u16) -> bool {
    trace_warp(port).await.ok().flatten().is_some_and(|trace| {
        trace
            .ip
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_ipv6())
    })
}

fn parse_trace_field(out: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    out.lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn ready_probe(port: u16, timeout_ms: u64) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms))
    else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(timeout_ms)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(timeout_ms)));
    if stream
        .write_all(
            b"CONNECT www.cloudflare.com:443 HTTP/1.1\r\nHost: www.cloudflare.com:443\r\n\r\n",
        )
        .is_err()
    {
        return false;
    }
    let mut buf = [0u8; 32];
    let Ok(n) = stream.read(&mut buf) else {
        return false;
    };
    let head = String::from_utf8_lossy(&buf[..n]);
    head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200")
}

fn read_log(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn tail_warp_log(path: &std::path::Path) -> String {
    let log = read_log(path);
    let lines: Vec<_> = log.trim().lines().map(clean_log_line).collect();
    let start = lines.len().saturating_sub(2);
    lines[start..].join(" / ")
}

fn clean_log_line(line: &str) -> &str {
    let line = line.strip_prefix("DEBUG: ").unwrap_or(line);
    let mut parts = line.splitn(3, ' ');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(date), Some(_time), Some(rest)) if date.len() == 10 && date.as_bytes()[4] == b'/' => {
            rest
        }
        _ => line,
    }
}

fn handshake_unanswered(log: &str) -> bool {
    log.contains("Handshake did not complete") && !log.contains("Received handshake response")
}

fn port_taken(log: &str) -> bool {
    log.contains("address already in use") || log.contains("Only one usage of each socket address")
}

fn hide_console(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    #[cfg(not(windows))]
    let _ = cmd;
}

#[cfg(windows)]
fn kill_lingering(port: u16, names: &[&str]) {
    let mut cmd = Command::new("netstat");
    cmd.args(["-ano", "-p", "tcp"]);
    hide_console(&mut cmd);
    let Ok(out) = cmd.output() else {
        return;
    };
    let needle = format!("127.0.0.1:{port}");
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if line.contains(&needle) && line.contains("LISTENING") {
            let Some(pid) = line.split_whitespace().last() else {
                continue;
            };
            if pid != "0"
                && process_image(pid)
                    .is_some_and(|image| names.iter().any(|name| image.contains(*name)))
            {
                let mut kill = Command::new("taskkill");
                kill.args(["/PID", pid, "/F", "/T"]);
                hide_console(&mut kill);
                let _ = kill.output();
            }
        }
    }
}

#[cfg(not(windows))]
fn kill_lingering(_port: u16, _names: &[&str]) {}

#[cfg(windows)]
fn process_image(pid: &str) -> Option<String> {
    let filter = format!("PID eq {pid}");
    let mut cmd = Command::new("tasklist");
    cmd.args(["/FI", filter.as_str(), "/FO", "CSV", "/NH"]);
    hide_console(&mut cmd);
    let out = cmd.output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let first = text
        .lines()
        .next()?
        .trim()
        .trim_start_matches('"')
        .to_string();
    let name = first.split('"').next()?.to_ascii_lowercase();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

fn iso_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };
    format!("{yr:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}.000Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_wireproxy_config() {
        let profile = serde_json::json!({
            "privateKey": "priv",
            "address": "172.16.0.2",
            "address6": "2606:4700::2",
            "peerKey": "peer",
            "endpoint": "162.159.192.1:2408"
        });
        let config = config(profile, 40001.0).unwrap();
        assert!(config.contains("BindAddress = 127.0.0.1:40001"));
        assert!(config.contains("2606:4700::2/128"));
        assert_eq!(port_of(40001.0).unwrap(), 40001.0);
    }

    #[test]
    fn rejects_invalid_ports() {
        assert!(config(serde_json::json!({}), 0.0).is_err());
        assert!(config(serde_json::json!({}), u16::MAX as f64 + 1.0).is_err());
    }

    #[test]
    fn clean_log_line_removes_wireproxy_prefixes() {
        assert_eq!(
            clean_log_line("DEBUG: 2026/12/04 15:49:53 peer - Handshake did not complete"),
            "peer - Handshake did not complete"
        );
    }
}
