<p align="center"><img src="src-tauri/icons/app-icon.svg" width="112" alt="" /></p>

<h1 align="center">Huey Remote</h1>

<p align="center">Put your PC on the TV in one click.<br />A tray app for the Philips Hue Play HDMI Sync Box, for Windows, macOS and Linux.</p>

## Install

```powershell
irm https://raw.githubusercontent.com/tbc-productions/huey-remote/main/install.ps1 | iex   # Windows
```

```sh
curl -fsSL https://raw.githubusercontent.com/tbc-productions/huey-remote/main/install.sh | sh   # macOS, Linux
```

Or download an installer from [Releases](https://github.com/tbc-productions/huey-remote/releases).
Huey Remote keeps itself up to date.

## What it does

- **Switch to this PC** from the tray, or pick any input by name.
- **Power on the TV** when your PC starts or wakes, and **power it off** when the PC sleeps or shuts down.
- **Leaves other devices alone**: if someone's watching the Apple TV, your PC won't take over or switch it off.
- Light sync mode and brightness, and a fix for a lost picture on Windows.
- Finds the Sync Box on your network and pairs with a press of its button.

- **Controls the TV over the network** from its own TV tab, because the Sync Box can't send the TV to standby.

### TVs

Huey Remote finds TVs on your network and connects to them in the TV tab:

| Brand | Connecting | Status |
| --- | --- | --- |
| Sony Bravia | Set a Pre-Shared Key under Settings › Network & Internet › Home network › IP control, and turn on Remote start | Tested (XR-55X90J) |
| LG webOS | Accept the prompt on the TV | Untested |
| Samsung Tizen | Accept the prompt on the TV | Untested |
| Roku TV | Nothing; turn on Control by mobile apps if it refuses | Untested |

"Untested" means the brand's protocol is implemented but nobody has tried it on a real TV yet. Reports welcome.

Without a TV connected, only the Sync Box is turned on and off; the TV follows it through HDMI-CEC if at all, so turn CEC on for your TV and in the Hue Sync app.

## Build

You'll need [Rust](https://rustup.rs), the current [Node.js LTS](https://nodejs.org) and the [Tauri prerequisites](https://tauri.app/start/prerequisites/).

```sh
npm install
npm run dev      # run it
npm run build    # make installers
```

On Windows, `build-win.cmd` (`dev` / `build` / `test`) sets up the Visual Studio tools first.

## Release

Set the version in `src-tauri/tauri.conf.json`, `Cargo.toml` and `package.json`, then push a tag like `v0.2.0`.
GitHub Actions builds every platform, signs the updates and publishes the release.
The signing key is the `TAURI_SIGNING_PRIVATE_KEY` secret; keep its backup safe, because installed copies only accept updates signed with it.

---

Huey Remote is an independent project, not made by or affiliated with Philips or Signify.
"Philips Hue" and "Hue Sync" are their trademarks.
