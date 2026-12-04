use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CLIENT_VERSION: &str = "45";
const PROPAGATION_CHANNEL_ID: &str = "92AACC5BABE0944C";
const SPONSOR_ID: &str = "1BC527D3D09985CF";
const REMOTE_SERVER_LIST_SIGNATURE_PUBLIC_KEY: &str = "MIICIDANBgkqhkiG9w0BAQEFAAOCAg0AMIICCAKCAgEAt7Ls+/39r+T6zNW7GiVpJfzq/xvL9SBH5rIFnk0RXYEYavax3WS6HOD35eTAqn8AniOwiH+DOkvgSKF2caqk/y1dfq47Pdymtwzp9ikpB1C5OfAysXzBiwVJlCdajBKvBZDerV1cMvRzCKvKwRmvDmHgphQQ7WfXIGbRbmmk6opMBh3roE42KcotLFtqp0RRwLtcBRNtCdsrVsjiI1Lqz/lH+T61sGjSjQ3CHMuZYSQJZo/KrvzgQXpkaCTdbObxHqb6/+i1qaVOfEsvjoiyzTxJADvSytVtcTjijhPEV6XskJVHE1Zgl+7rATr/pDQkw6DPCNBS1+Y6fy7GstZALQXwEDN/qhQI9kWkHijT8ns+i1vGg00Mk/6J75arLhqcodWsdeG/M/moWgqQAnlZAGVtJI1OgeF5fsPpXu4kctOfuZlGjVZXQNW34aOzm8r8S0eVZitPlbhcPiR4gT/aSMz/wd8lZlzZYsje/Jr8u/YtlwjjreZrGRmG8KMOzukV3lLmMppXFMvl4bxv6YFEmIuTsOhbLTwFgh7KYNjodLj/LsqRVfwz31PgWQFTEPICV7GCvgVlPRxnofqKSjgTWI4mxDhBpVcATvaoBl1L/6WLbFvBsoAUBItWwctO2xalKxF5szhGm8lccoc5MZr8kfE0uxMgsxz4er68iCID+rsCAQM=";
const SERVER_ENTRY_SIGNATURE_PUBLIC_KEY: &str = "sHuUVTWaRyh5pZwy4UguSgkwmBe0EHtJJkoF5WrxmvA=";
const PSIPHON_HTTP: u16 = 18121;
const TRACE_URL: &str = "https://www.cloudflare.com/cdn-cgi/trace";

const REMOTE_SERVER_LIST_URLS: &[(&str, i64, bool)] = &[
    ("aHR0cHM6Ly9zMy5hbWF6b25hd3MuY29tL3BzaXBob24vd2ViL21qcjQtcDIzci1wdXdsL3NlcnZlcl9saXN0X2NvbXByZXNzZWQ=", 0, false),
    ("aHR0cHM6Ly93d3cucmFjZWVnZ3V4ZGFzLmNvbS93ZWIvbWpyNC1wMjNyLXB1d2wvc2VydmVyX2xpc3RfY29tcHJlc3NlZA==", 2, true),
    ("aHR0cHM6Ly93d3cuc3lzdGVtc2FmYXJpdW5pdmVyc2l0eWRlYnQuY29tL3dlYi9tanI0LXAyM3ItcHV3bC9zZXJ2ZXJfbGlzdF9jb21wcmVzc2Vk", 2, true),
    ("aHR0cHM6Ly93d3cuYmxvZ3NmbWNhbmNlcmNpdGl6ZW4uY29tL3dlYi9tanI0LXAyM3ItcHV3bC9zZXJ2ZXJfbGlzdF9jb21wcmVzc2Vk", 2, true),
];

const OBFUSCATED_SERVER_LIST_ROOT_URLS: &[(&str, i64, bool)] = &[
    (
        "aHR0cHM6Ly9zMy5hbWF6b25hd3MuY29tL3BzaXBob24vd2ViL21qcjQtcDIzci1wdXdsL29zbA==",
        0,
        false,
    ),
    (
        "aHR0cHM6Ly93d3cucmFjZWVnZ3V4ZGFzLmNvbS93ZWIvbWpyNC1wMjNyLXB1d2wvb3Ns",
        2,
        true,
    ),
    (
        "aHR0cHM6Ly93d3cuc3lzdGVtc2FmYXJpdW5pdmVyc2l0eWRlYnQuY29tL3dlYi9tanI0LXAyM3ItcHV3bC9vc2w=",
        2,
        true,
    ),
    (
        "aHR0cHM6Ly93d3cuYmxvZ3NmbWNhbmNlcmNpdGl6ZW4uY29tL3dlYi9tanI0LXAyM3ItcHV3bC9vc2w=",
        2,
        true,
    ),
];

const REGIONS: &[&str] = &[
    "AT", "AU", "BE", "BR", "CA", "CH", "CZ", "DE", "DK", "ES", "FI", "FR", "GB", "HK", "IE", "IN",
    "IT", "JP", "KR", "MX", "NL", "NO", "NZ", "PL", "RO", "RS", "SE", "SG", "SK", "US", "ZA",
];

static PSIPHON_CHILD: OnceLock<Mutex<Option<Child>>> = OnceLock::new();
static LAST_REGION: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn child_lock() -> &'static Mutex<Option<Child>> {
    PSIPHON_CHILD.get_or_init(|| Mutex::new(None))
}

fn last_region_lock() -> &'static Mutex<Option<String>> {
    LAST_REGION.get_or_init(|| Mutex::new(None))
}

fn user_data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join("AppData")
                .join("Local")
        })
        .join("warp-cloudflare-gui")
}

fn data_dir() -> PathBuf {
    user_data_dir().join("psiphon")
}

fn config_path() -> PathBuf {
    user_data_dir().join("psiphon.config.json")
}

fn url_entries(list: &[(&str, i64, bool)]) -> Value {
    Value::Array(
        list.iter()
            .map(|(url, after, skip)| json!({ "URL": url, "OnlyAfterAttempts": after, "SkipVerify": skip }))
            .collect(),
    )
}

pub fn installed() -> bool {
    core_exe().is_file()
}

fn core_exe() -> PathBuf {
    if let Some(path) = std::env::var_os("WARP_PSIPHON_CORE").map(PathBuf::from) {
        if path.is_file() {
            return path;
        }
    }
    if let Some(path) = std::env::var_os("OPENCODE_PSIPHON_CORE").map(PathBuf::from) {
        if path.is_file() {
            return path;
        }
    }

    let app = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    let resource = app
        .join("resources")
        .join("bin")
        .join("psiphon-tunnel-core.exe");
    if resource.is_file() {
        return resource;
    }

    for base in [
        r"C:\Program Files\Psiphon3\psiphon-tunnel-core.exe",
        r"C:\Program Files (x86)\Psiphon3\psiphon-tunnel-core.exe",
    ] {
        let path = PathBuf::from(base);
        if path.is_file() {
            return path;
        }
    }

    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        let path = local
            .join("Programs")
            .join("Psiphon3")
            .join("psiphon-tunnel-core.exe");
        if path.is_file() {
            return path;
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let path = dir.join("psiphon-tunnel-core.exe");
            if path.is_file() {
                return path;
            }
        }
    }

    PathBuf::from("psiphon-tunnel-core.exe")
}

fn write_config(region: &str) -> Result<PathBuf, String> {
    let data = data_dir();
    std::fs::create_dir_all(&data).map_err(|e| format!("Psiphon data directory: {e}"))?;
    let mut config = json!({
        "ClientPlatform": "Windows",
        "ClientVersion": CLIENT_VERSION,
        "PropagationChannelId": PROPAGATION_CHANNEL_ID,
        "SponsorId": SPONSOR_ID,
        "RemoteServerListURLs": url_entries(REMOTE_SERVER_LIST_URLS),
        "ObfuscatedServerListRootURLs": url_entries(OBFUSCATED_SERVER_LIST_ROOT_URLS),
        "RemoteServerListSignaturePublicKey": REMOTE_SERVER_LIST_SIGNATURE_PUBLIC_KEY,
        "ServerEntrySignaturePublicKey": SERVER_ENTRY_SIGNATURE_PUBLIC_KEY,
        "DataRootDirectory": data.to_string_lossy(),
        "EmitDiagnosticNotices": true,
        "UseIndistinguishableTLS": true,
        "DisableTactics": false,
        "LocalHttpProxyPort": PSIPHON_HTTP,
        "DisableLocalHttpProxy": false,
        "LocalSocksProxyPort": 0,
        "DisableLocalSocksProxy": true,
    });
    if !region.is_empty() {
        config["EgressRegion"] = Value::String(region.to_string());
    }
    let path = config_path();
    let text = serde_json::to_string(&config).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("Psiphon config: {e}"))?;
    Ok(path)
}

fn spawn_core(exe: &Path, config: &Path) -> Result<Child, String> {
    let mut cmd = Command::new(exe);
    cmd.args(["-config", &config.to_string_lossy(), "-formatNotices"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_console(&mut cmd);
    cmd.spawn()
        .map_err(|e| format!("Psiphon could not start: {e}"))
}

fn child_running(child: &mut Child) -> bool {
    child.try_wait().ok().flatten().is_none()
}

fn listening() -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], PSIPHON_HTTP)),
        Duration::from_millis(150),
    )
    .is_ok()
}

async fn exit_ip() -> Option<String> {
    let proxy = reqwest::Proxy::all(format!("http://127.0.0.1:{PSIPHON_HTTP}")).ok()?;
    let client = reqwest::Client::builder()
        .proxy(proxy)
        .timeout(Duration::from_secs(10))
        .build()
        .ok()?;
    let resp = client.get(TRACE_URL).send().await.ok()?;
    let out = resp.text().await.unwrap_or_default();
    parse_trace_field(&out, "ip")
}

fn parse_trace_field(out: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    out.lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub async fn start_psiphon(region: &str) -> Value {
    let region = region.trim().to_ascii_uppercase();
    if listening() {
        if let Some(ip) = exit_ip().await {
            return json!({ "ok": true, "ip": ip, "message": "Psiphon already active" });
        }
    }

    let _ = stop_psiphon().await;
    let exe = core_exe();
    if !exe.is_file() {
        return json!({ "ok": false, "message": "Psiphon is not installed: place psiphon-tunnel-core.exe in resources/bin or install Psiphon." });
    }
    let config = match write_config(&region) {
        Ok(path) => path,
        Err(message) => return json!({ "ok": false, "message": message }),
    };
    let child = match spawn_core(&exe, &config) {
        Ok(child) => child,
        Err(message) => return json!({ "ok": false, "message": message }),
    };
    if let Ok(mut current) = child_lock().lock() {
        *current = Some(child);
    }

    let deadline = Instant::now() + Duration::from_secs(60);
    let mut last_probe = Instant::now()
        .checked_sub(Duration::from_secs(2))
        .unwrap_or_else(Instant::now);
    loop {
        if Instant::now() >= deadline {
            let _ = stop_psiphon().await;
            return json!({ "ok": false, "message": "Psiphon did not connect in 60 s." });
        }
        let exited = child_lock()
            .lock()
            .ok()
            .and_then(|mut current| current.as_mut().map(|child| !child_running(child)))
            .unwrap_or(false);
        if exited {
            let _ = stop_psiphon().await;
            return json!({ "ok": false, "message": "Psiphon exited before connecting." });
        }
        if listening() && last_probe.elapsed() >= Duration::from_secs(2) {
            last_probe = Instant::now();
            if let Some(ip) = exit_ip().await {
                let suffix = if region.is_empty() {
                    String::new()
                } else {
                    format!(" ({region})")
                };
                return json!({ "ok": true, "ip": ip, "message": format!("Psiphon connected{suffix}") });
            }
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}

pub async fn stop_psiphon() -> Result<(), String> {
    let child = child_lock()
        .lock()
        .ok()
        .and_then(|mut current| current.take());
    tokio::task::spawn_blocking(move || {
        if let Some(mut child) = child {
            if child_running(&mut child) {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        kill_lingering(PSIPHON_HTTP, &["psiphon"]);
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn next_region(previous: &str) -> String {
    let previous = previous.trim().to_ascii_uppercase();
    let pool: Vec<&str> = REGIONS
        .iter()
        .copied()
        .filter(|region| *region != previous)
        .collect();
    if pool.is_empty() {
        return String::new();
    }
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos() as usize)
        .unwrap_or(0);
    pool[seed % pool.len()].to_string()
}

pub async fn rotate_psiphon() -> Value {
    let previous = last_region_lock()
        .lock()
        .ok()
        .and_then(|last| last.clone())
        .unwrap_or_default();
    let region = next_region(&previous);
    let _ = stop_psiphon().await;
    let res = start_psiphon(&region).await;
    if res["ok"].as_bool() == Some(true) {
        if let Ok(mut last) = last_region_lock().lock() {
            *last = if region.is_empty() {
                None
            } else {
                Some(region.clone())
            };
        }
        return res;
    }
    if !region.is_empty() {
        let fallback = start_psiphon("").await;
        if fallback["ok"].as_bool() == Some(true) {
            if let Ok(mut last) = last_region_lock().lock() {
                *last = None;
            }
            return fallback;
        }
    }
    res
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
    let Ok(out) = cmd.output() else { return };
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

#[cfg(test)]
mod tests {
    #[test]
    fn regions_are_windows_psiphon_regions() {
        assert!(super::REGIONS.contains(&"US"));
        assert!(super::REGIONS.contains(&"DE"));
        assert_eq!(super::REGIONS.len(), 31);
    }
}
