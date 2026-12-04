use anyhow::Error as AnyhowError;
use anyhow::{anyhow, Result};
use serde::Serialize;
use std::borrow::Cow;
use std::ffi::OsStr;
use std::fmt;
use std::process::{Command, Output};

const WARP_CLI_PROGRAM: &str = "warp-cli.exe";

fn warp_cli<I, S>(args: I) -> Command
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut command = Command::new(WARP_CLI_PROGRAM);
    command.arg("--accept-tos").args(args);
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        command.env_remove(key);
    }
    command
}

fn is_success(output: &str) -> bool {
    output.lines().next().map(str::trim) == Some("Success")
}

#[derive(Serialize, Debug)]
pub enum StatusCode {
    UnknownError,
    UnexpectedError,
    ParsingError,
    DaemonError,
    RegisterAccountError,
    Success,
}

#[derive(Serialize, Debug)]
pub struct Response {
    pub message: String,
    pub details: String,
    pub code: StatusCode,
}

impl fmt::Display for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.details)
    }
}
impl From<AnyhowError> for Response {
    fn from(err: AnyhowError) -> Self {
        Response::new(
            StatusCode::UnknownError,
            "An error occurred",
            &format!("{:?}", err),
        )
    }
}

impl Response {
    pub fn new(code: StatusCode, message: &str, details: &str) -> Self {
        Self {
            message: message.to_string(),
            details: details.to_string(),
            code,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Api {}

impl Api {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn connect(&self) -> Result<bool> {
        let result = warp_cli(["connect"])
            .output()
            .map_err(|e| anyhow!("Failed to execute warp-cli connect command: {}", e))?;
        if result.status.success() {
            let stdout = String::from_utf8_lossy(&result.stdout);
            if is_success(&stdout) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn disconnect(&self) -> Result<bool> {
        let result: Output = warp_cli(["disconnect"])
            .output()
            .map_err(|e| anyhow!("Failed to execute warp-cli disconnect command: {}", e))?;

        if result.status.success() {
            let stdout = String::from_utf8_lossy(&result.stdout);
            if is_success(&stdout) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn status(&self) -> Result<Response> {
        let result: Output = warp_cli(["status"])
            .output()
            .map_err(|e| anyhow!("Failed to execute warp-cli command: {}", e))?;

        if result.status.success() {
            let stdout: Cow<str> = String::from_utf8_lossy(&result.stdout);
            let parts: Vec<&str> = stdout.split(':').collect();

            if parts.len() > 2 {
                let lines: Vec<&str> = parts[2].split('\n').collect();
                return Ok(Response::new(StatusCode::Success, "", lines[0].trim()));
            } else if parts.len() > 1 {
                let lines: Vec<&str> = parts[1].split('\n').collect();
                return Ok(Response::new(StatusCode::Success, "", lines[0].trim()));
            }
        } else {
            let stderr: Cow<str> = String::from_utf8_lossy(&result.stderr);

            if stderr.contains("Connection refused") {
                return Err(anyhow!(Response::new(
                    StatusCode::DaemonError,
                    "Unable to connect to the CloudflareWARP daemon. Maybe the daemon is not running?",
                    stderr.as_ref(),
                )));
            } else {
                return Err(anyhow!(Response::new(
                    StatusCode::UnknownError,
                    "Check the logs for details",
                    stderr.as_ref(),
                )));
            }
        }

        Err(anyhow!(Response::new(
            StatusCode::ParsingError,
            "Unexpected error while parsing warp-cli output",
            "No details available",
        )
        .to_string()))
    }
    pub fn is_connected(&self) -> Result<bool> {
        let status = self.status()?; // Обрабатываем возможные ошибки
        Ok(status.details == "Connecting" || status.details == "Connected")
    }

    pub fn rotate(&self) -> Result<bool> {
        let _ = self.disconnect();
        let _ = self.delete_account();

        for _ in 0..15 {
            if !self.registration_exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }

        self.register_account_with_retry()?;
        self.connect()
    }

    fn registration_exists(&self) -> bool {
        warp_cli(["registration", "show"])
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    // pub fn get_mode(&self) -> i32 {
    //     let result: Output = warp_cli(["settings"])
    //         .output()
    //         .expect("failed to execute process");
    //
    //     if result.status.success() {
    //         let stdout: Cow<str> = String::from_utf8_lossy(&result.stdout);
    //         let parts: Vec<&str> = stdout.split('\n').collect();
    //         let parts: Vec<&str> = parts[3].split(':').collect();
    //         let mode: &str = parts[1].trim();
    //
    //         match mode {
    //             "Warp" => return 0, // warp
    //             "DnsOverHttps" => return 1, // https
    //             "WarpWithDnsOverHttps" => return 2, // warp+doh
    //             "DnsOverTls" => return 3, // dot
    //             "WarpWithDnsOverTls" => 4, // warp+dot
    //             "WarpProxy on port 40000" => 5, // proxy
    //             "TunnelOnly" => 6, // tunnel_only
    //             _ => return 0
    //         }
    //     } else {
    //         0
    //     }
    // }
    // pub fn set_mode(&self, mode: &str) {
    //     warp_cli(["set-mode", mode])
    //         .output()
    //         .expect("failed to execute process");
    // }

    fn register_account_with_retry(&self) -> Result<Response> {
        let mut last_error: Option<AnyhowError> = None;

        for wait_ms in [0, 2000, 4000, 8000, 12000, 16000] {
            if wait_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(wait_ms));
            }

            match self.register_account() {
                Ok(response) => return Ok(response),
                Err(err) => last_error = Some(err),
            }
        }

        Err(last_error.unwrap_or_else(|| anyhow!("WARP registration failed")))
    }

    pub fn register_account(&self) -> Result<Response> {
        let result: Output = warp_cli(["registration", "new"])
            .output()
            .map_err(|e| anyhow!("Failed to execute warp-cli registration new command: {}", e))?;

        if result.status.success() {
            let result: Cow<str> = String::from_utf8_lossy(&result.stdout);

            if is_success(&result) {
                Ok(Response::new(
                    StatusCode::Success,
                    "Register account",
                    "Successful account registration",
                ))
            } else {
                Err(anyhow!(Response::new(
                    StatusCode::RegisterAccountError,
                    "Register account failed",
                    result.to_string().as_ref(),
                )))
            }
        } else {
            let error: Cow<str> = String::from_utf8_lossy(&result.stderr);
            Err(anyhow!(Response::new(
                StatusCode::UnknownError,
                "Error",
                error.to_string().as_ref()
            )))
        }
    }
    pub fn delete_account(&self) -> Result<Response> {
        let result: Output = warp_cli(["registration", "delete"]).output().map_err(|e| {
            anyhow!(
                "Failed to execute warp-cli registration delete command: {}",
                e
            )
        })?;

        if result.status.success() {
            let result: Cow<str> = String::from_utf8_lossy(&result.stdout);

            if is_success(&result) {
                Ok(Response::new(
                    StatusCode::Success,
                    "Account deletion",
                    "Successful account deletion",
                ))
            } else {
                Err(anyhow!(Response::new(
                    StatusCode::RegisterAccountError,
                    "Deletion account failed",
                    result.to_string().as_ref(),
                )))
            }
        } else {
            let error: Cow<str> = String::from_utf8_lossy(&result.stderr);
            Err(anyhow!(Response::new(
                StatusCode::UnknownError,
                "Error",
                error.to_string().as_ref()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn windows_crlf_success_output_is_accepted() {
        assert!(is_success("Success\r\n"));
    }

    #[test]
    fn warp_cli_runs_windows_binary_directly_without_shell() {
        let command = warp_cli(["connect"]);

        assert_eq!(command.get_program(), OsStr::new("warp-cli.exe"));
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec![OsStr::new("--accept-tos"), OsStr::new("connect")]
        );
    }
}
