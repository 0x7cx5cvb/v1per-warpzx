use anyhow::Result;
use std::sync::Mutex;
use tauri::State;

pub mod api;
pub mod proxy_gate;
pub mod psiphon;
pub mod warp_direct;
use api::*;

const WARP_DIRECT_PORT: u16 = 40001;

#[tauri::command]
async fn connect_api(api: State<'_, Mutex<Api>>) -> Result<bool, String> {
    if warp_direct::available().unwrap_or(false)
        && warp_direct::start(WARP_DIRECT_PORT as f64).await.is_ok()
    {
        return Ok(warp_direct::connected(WARP_DIRECT_PORT).await);
    }

    let api = api.lock().unwrap();
    Ok(api.connect().unwrap_or_else(|err| {
        eprintln!("Error connecting: {}", err);
        false
    }))
}

#[tauri::command]
async fn disconnect_api(api: State<'_, Mutex<Api>>) -> Result<bool, String> {
    let _ = warp_direct::stop().await;
    let _ = psiphon::stop_psiphon().await;
    proxy_gate::drop_gate_tunnels();

    let api = api.lock().unwrap();
    Ok(api.disconnect().unwrap_or_else(|err| {
        eprintln!("Error disconnecting: {}", err);
        false
    }))
}

#[tauri::command]
async fn status_api(api: State<'_, Mutex<Api>>) -> Result<Response, Response> {
    if warp_direct::connected(WARP_DIRECT_PORT).await {
        return Ok(Response::new(StatusCode::Success, "", "Connected"));
    }

    let api = api.lock().unwrap();
    match api.status() {
        Ok(resp) => Ok(resp),
        Err(err) => {
            eprintln!("Error getting status: {}", err);
            Err(err.into())
        }
    }
}

#[tauri::command]
async fn is_connected_api(api: State<'_, Mutex<Api>>) -> Result<bool, String> {
    if warp_direct::connected(WARP_DIRECT_PORT).await {
        return Ok(true);
    }

    let api = api.lock().unwrap();
    Ok(api.is_connected().unwrap_or_else(|err| {
        eprintln!("Error checking connection: {}", err);
        false
    }))
}

// #[tauri::command]
// fn get_mode_api(api: State<'_, Mutex<Api>>) -> i32 {
//     let api = api.lock().unwrap();
//     api.get_mode()
// }
//
// #[tauri::command]
// fn set_mode_api(api: State<'_, Mutex<Api>>, mode: String) {
//     let api = api.lock().unwrap();
//     api.set_mode(&mode);
// }
//
#[tauri::command]
async fn rotate_api(api: State<'_, Mutex<Api>>) -> Result<bool, String> {
    if warp_direct::available().unwrap_or(false) {
        match warp_direct::rotate(WARP_DIRECT_PORT as f64).await {
            Ok(_) if warp_direct::connected(WARP_DIRECT_PORT).await => return Ok(true),
            Ok(_) => eprintln!("Built-in WARP rotation did not verify warp=on"),
            Err(err) => eprintln!("Error rotating built-in WARP registration: {}", err),
        }
    }

    if psiphon::installed() {
        let result = psiphon::rotate_psiphon().await;
        if result["ok"].as_bool() == Some(true) {
            return Ok(true);
        }
    }

    let result = {
        let api = api.lock().unwrap();
        api.rotate()
    };

    Ok(result.unwrap_or_else(|err| {
        eprintln!("Error rotating WARP registration: {}", err);
        false
    }))
}

#[tauri::command]
fn proxy_gate_start_api(upstream: String) -> Result<serde_json::Value, String> {
    Ok(proxy_gate::proxy_env(upstream))
}

#[tauri::command]
fn proxy_gate_set_upstream_api(upstream: String) {
    proxy_gate::set_upstream(upstream);
}

#[tauri::command]
fn proxy_gate_drop_api() {
    proxy_gate::drop_gate_tunnels();
}

#[tauri::command]
fn psiphon_installed_api() -> bool {
    psiphon::installed()
}

#[tauri::command]
async fn psiphon_start_api(region: String) -> serde_json::Value {
    psiphon::start_psiphon(&region).await
}

#[tauri::command]
async fn psiphon_stop_api() -> Result<(), String> {
    psiphon::stop_psiphon().await
}

#[tauri::command]
async fn psiphon_rotate_api() -> serde_json::Value {
    psiphon::rotate_psiphon().await
}

#[tauri::command]
fn warp_direct_tunnel_path_api() -> Result<String, String> {
    warp_direct::tunnel_path()
}

#[tauri::command]
fn warp_direct_available_api() -> Result<bool, String> {
    warp_direct::available()
}

#[tauri::command]
async fn warp_direct_trace_api(port: u16) -> Result<Option<warp_direct::WarpTrace>, String> {
    warp_direct::trace_warp(port).await
}

#[tauri::command]
async fn warp_direct_connected_api(port: u16) -> Result<bool, String> {
    Ok(warp_direct::connected(port).await)
}

#[tauri::command]
async fn warp_direct_ipv6_connected_api(port: u16) -> Result<bool, String> {
    Ok(warp_direct::ipv6_connected(port).await)
}

#[tauri::command]
fn warp_direct_port_of_api(value: f64) -> Result<f64, String> {
    warp_direct::port_of(value)
}

#[tauri::command]
async fn warp_direct_register_api() -> Result<serde_json::Value, String> {
    warp_direct::register().await
}

#[tauri::command]
fn warp_direct_config_api(profile: serde_json::Value, port: f64) -> Result<String, String> {
    warp_direct::config(profile, port)
}

#[tauri::command]
fn warp_direct_forget_api() -> Result<(), String> {
    warp_direct::forget()
}

#[tauri::command]
fn warp_direct_profile_api() -> Result<serde_json::Value, String> {
    warp_direct::profile()
}

#[tauri::command]
async fn warp_direct_stop_api() -> Result<(), String> {
    warp_direct::stop().await
}

#[tauri::command]
async fn warp_direct_start_api(port: f64) -> Result<serde_json::Value, String> {
    warp_direct::start(port).await
}

#[tauri::command]
async fn warp_direct_start_force_api(port: f64, force_new: bool) -> Result<(), String> {
    let port = if port.is_finite() && port >= 1.0 && port <= u16::MAX as f64 {
        port as u16
    } else {
        return Err(format!("Invalid local proxy port: {port}"));
    };
    warp_direct::warp_direct_start(port, force_new).await
}

#[tauri::command]
async fn warp_direct_rotate_api(port: f64) -> Result<serde_json::Value, String> {
    warp_direct::rotate(port).await
}

#[tauri::command]
fn register_account_api(api: State<Mutex<Api>>) -> Result<Response, Response> {
    let api = api.lock().unwrap();
    match api.register_account() {
        Ok(resp) => Ok(resp),
        Err(err) => {
            eprintln!("Error register account: {}", err);
            Err(err.into())
        }
    }
}

#[tauri::command]
fn delete_account_api(api: State<Mutex<Api>>) -> Result<Response, Response> {
    let api = api.lock().unwrap();
    match api.delete_account() {
        Ok(resp) => Ok(resp),
        Err(err) => {
            eprintln!("Error delete account: {}", err);
            Err(err.into())
        }
    }
}

// Основная точка запуска приложения Tauri
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .manage(Mutex::new(Api::new()))
        .invoke_handler(tauri::generate_handler![
            connect_api,
            disconnect_api,
            status_api,
            is_connected_api,
            // get_mode_api,
            // set_mode_api,
            rotate_api,
            warp_direct_tunnel_path_api,
            warp_direct_available_api,
            warp_direct_trace_api,
            warp_direct_connected_api,
            warp_direct_ipv6_connected_api,
            warp_direct_port_of_api,
            warp_direct_register_api,
            warp_direct_config_api,
            warp_direct_forget_api,
            warp_direct_profile_api,
            warp_direct_stop_api,
            warp_direct_start_api,
            warp_direct_start_force_api,
            warp_direct_rotate_api,
            proxy_gate_start_api,
            proxy_gate_set_upstream_api,
            proxy_gate_drop_api,
            psiphon_installed_api,
            psiphon_start_api,
            psiphon_stop_api,
            psiphon_rotate_api,
            register_account_api,
            delete_account_api,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
