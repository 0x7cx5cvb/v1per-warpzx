use base64::{engine::general_purpose::STANDARD, Engine};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const GATE_WAIT_MS: u64 = 75_000;
pub const GATE_PORT: u16 = 18120;

struct GateState {
    gates: std::collections::HashSet<u16>,
    upstream: Option<String>,
    streams: Vec<TcpStream>,
}

static STATE: OnceLock<Mutex<GateState>> = OnceLock::new();

fn state() -> &'static Mutex<GateState> {
    STATE.get_or_init(|| {
        Mutex::new(GateState {
            gates: std::collections::HashSet::new(),
            upstream: None,
            streams: Vec::new(),
        })
    })
}

pub fn spawn_proxy_gate(listen: u16, upstream: String) {
    {
        let Ok(mut current) = state().lock() else {
            return;
        };
        current.upstream = Some(upstream);
        if !current.gates.insert(listen) {
            return;
        }
    }

    std::thread::spawn(move || {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", listen)) else {
            if let Ok(mut current) = state().lock() {
                current.gates.remove(&listen);
            }
            return;
        };
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || handle_gate_client(stream));
        }
    });
}

pub fn set_upstream(upstream: String) {
    if let Ok(mut current) = state().lock() {
        current.upstream = Some(upstream);
    }
}

pub fn drop_gate_tunnels() {
    let streams = if let Ok(mut current) = state().lock() {
        std::mem::take(&mut current.streams)
    } else {
        Vec::new()
    };
    for stream in streams {
        let _ = stream.shutdown(Shutdown::Both);
    }
}

fn upstream_url() -> Option<String> {
    state()
        .lock()
        .ok()
        .and_then(|current| current.upstream.clone())
}

fn handle_gate_client(mut client: TcpStream) {
    let _ = client.set_read_timeout(Some(Duration::from_secs(10)));
    let mut head = [0u8; 8192];
    let Ok(n) = client.read(&mut head) else {
        return;
    };
    if n == 0 {
        return;
    }
    let _ = client.set_read_timeout(None);
    let req_head = &head[..n];
    let deadline = Instant::now() + Duration::from_millis(GATE_WAIT_MS);

    while Instant::now() < deadline {
        let Some(target) = upstream_url().and_then(|url| url::Url::parse(&url).ok()) else {
            std::thread::sleep(Duration::from_millis(400));
            continue;
        };
        let Some(port) = target.port_or_known_default() else {
            std::thread::sleep(Duration::from_millis(400));
            continue;
        };
        let host = target.host_str().unwrap_or("127.0.0.1");
        let Some(mut upstream) = connect_with_timeout(host, port, Duration::from_secs(5)) else {
            std::thread::sleep(Duration::from_millis(400));
            continue;
        };
        let _ = upstream.set_write_timeout(Some(Duration::from_secs(10)));
        let _ = upstream.set_read_timeout(Some(Duration::from_secs(10)));
        let payload = with_proxy_auth(req_head, &target);
        if upstream.write_all(&payload).is_err() {
            std::thread::sleep(Duration::from_millis(400));
            continue;
        }
        let mut reply = [0u8; 4096];
        let Ok(reply_len) = upstream.read(&mut reply) else {
            std::thread::sleep(Duration::from_millis(400));
            continue;
        };
        if reply_len == 0 {
            std::thread::sleep(Duration::from_millis(400));
            continue;
        }
        let head_str = String::from_utf8_lossy(&reply[..reply_len.min(12)]);
        if head_str.starts_with("HTTP/1.") && head_str.as_bytes().get(9) == Some(&b'5') {
            std::thread::sleep(Duration::from_millis(400));
            continue;
        }
        let _ = upstream.set_read_timeout(None);
        let _ = upstream.set_write_timeout(None);
        if client.write_all(&reply[..reply_len]).is_err() {
            return;
        }
        if let (Ok(client_keep), Ok(upstream_keep)) = (client.try_clone(), upstream.try_clone()) {
            if let Ok(mut current) = state().lock() {
                if current.streams.len() > 512 {
                    current.streams.clear();
                }
                current.streams.push(client_keep);
                current.streams.push(upstream_keep);
            }
        }
        let (Ok(mut client_read), Ok(mut upstream_write)) =
            (client.try_clone(), upstream.try_clone())
        else {
            return;
        };
        let t1 = std::thread::spawn(move || {
            let _ = std::io::copy(&mut client_read, &mut upstream_write);
            let _ = upstream_write.shutdown(Shutdown::Write);
        });
        let _ = std::io::copy(&mut upstream, &mut client);
        let _ = client.shutdown(Shutdown::Both);
        let _ = upstream.shutdown(Shutdown::Both);
        let _ = t1.join();
        return;
    }
}

fn connect_with_timeout(host: &str, port: u16, timeout: Duration) -> Option<TcpStream> {
    let addrs: Vec<_> = (host, port).to_socket_addrs().ok()?.collect();
    for addr in addrs {
        if let Ok(stream) = TcpStream::connect_timeout(&addr, timeout) {
            return Some(stream);
        }
    }
    None
}

fn with_proxy_auth(head: &[u8], url: &url::Url) -> Vec<u8> {
    if url.username().is_empty() {
        return head.to_vec();
    }
    let text = String::from_utf8_lossy(head);
    let Some(end) = text.find("\r\n\r\n") else {
        return head.to_vec();
    };
    let username = percent_decode(url.username());
    let password = percent_decode(url.password().unwrap_or(""));
    let auth = STANDARD.encode(format!("{username}:{password}").as_bytes());
    let head_prefix_bytes = text[..end].len();
    let mut out = Vec::with_capacity(head.len() + auth.len() + 32);
    out.extend_from_slice(&head[..head_prefix_bytes]);
    out.extend_from_slice(format!("\r\nProxy-Authorization: Basic {auth}").as_bytes());
    out.extend_from_slice(&head[head_prefix_bytes..]);
    out
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((high << 4) | low) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn proxy_env(upstream: String) -> serde_json::Value {
    spawn_proxy_gate(GATE_PORT, upstream);
    let url = format!("http://127.0.0.1:{GATE_PORT}");
    serde_json::json!({
        "HTTP_PROXY": url,
        "HTTPS_PROXY": url,
        "http_proxy": url,
        "https_proxy": url,
        "NO_PROXY": "127.0.0.1,localhost,::1",
        "no_proxy": "127.0.0.1,localhost,::1",
    })
}
