## Install

**Windows** (PowerShell):

```powershell
irm https://raw.githubusercontent.com/tbc-productions/huey-remote/main/install.ps1 | iex
```

**macOS and Linux** (Terminal):

```sh
curl -fsSL https://raw.githubusercontent.com/tbc-productions/huey-remote/main/install.sh | sh
```

Already installed? Huey Remote updates itself (Settings → Updates).

## Or download

| | |
|---|---|
| Windows | `…_x64-setup.exe` |
| macOS (Apple silicon and Intel) | `…_universal.dmg` |
| Linux | `…_amd64.deb` (Debian, Ubuntu), `….x86_64.rpm` (Fedora), or `…_amd64.AppImage` |

The installers aren't signed by Microsoft or Apple yet:

- **Windows:** if SmartScreen stops the installer, choose **More info → Run anyway**.
- **macOS:** the first time, right-click Huey Remote in Applications and choose **Open**. (The install script doesn't need this.)

Updates are signed with the project's own key, and the app refuses any update that isn't.
