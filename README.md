# Warp Cloudflare GUI

A small Windows app for Cloudflare WARP, built with Rust, Tauri, and Svelte.

## What it does

- Switch WARP on and off.
- Show connection status.
- Register or delete your WARP account.
- Rotate WARP registrations with no app-level rotation limit.
- Use bundled wireproxy for a fast built-in WARP tunnel.

## Install

1. Download the latest installer from [Releases](https://github.com/0x7cx5cvb/v1per-warpzx/releases).
2. Optional fallback: install [Cloudflare WARP for Windows](https://developers.cloudflare.com/warp-client/get-started/windows/) and make sure `warp-cli.exe` is on `PATH`.

## Run locally

Requirements: Windows 11, Rust stable, Bun, and Microsoft Edge WebView2.

```powershell
git clone https://github.com/0x7cx5cvb/v1per-warpzx.git
cd v1per-warpzx
bun install
bun run tauri dev
```

## Build

```powershell
bun run check
bun run tauri build
```

## Release

Open **Actions** -> **Release** -> **Run workflow**. The workflow builds Windows installers and uploads them to GitHub Releases.

## License

MIT
