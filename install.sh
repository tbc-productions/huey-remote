#!/bin/sh
# Installs or updates Huey Remote on macOS or Linux.
#
#   curl -fsSL https://raw.githubusercontent.com/tbc-productions/huey-remote/main/install.sh | sh
#
# macOS: the app goes in /Applications (or ~/Applications if that isn't writable).
# Linux: the .deb (apt) or .rpm (dnf, zypper) package, which asks for your password;
#        otherwise, or with HUEY_REMOTE_FORMAT=appimage, the AppImage in ~/.local/bin.
#
# Optional, set before running (put them after `| ` as `| HUEY_REMOTE_VERSION=1.2.0 sh`):
#   HUEY_REMOTE_VERSION=1.2.0    a specific release instead of the latest
#   HUEY_REMOTE_FORMAT=appimage  Linux: skip the system package (no sudo)

set -eu

API="${HUEY_REMOTE_API:-https://api.github.com/repos/tbc-productions/huey-remote/releases}"

say() { printf '%s\n' "$*"; }
fail() { printf 'Huey Remote: %s\n' "$*" >&2; exit 1; }

fetch() { # fetch URL [OUTPUT]
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL -A huey-remote-install -o "${2:--}" "$1"
  elif command -v wget >/dev/null 2>&1; then
    wget -q -U huey-remote-install -O "${2:--}" "$1"
  else
    fail "needs curl or wget."
  fi
}

# The download URL of the release asset whose name ends in $1 (no jq needed).
asset_url() {
  printf '%s' "$RELEASE" | tr ',' '\n' | sed -n 's/.*"browser_download_url" *: *"\([^"]*\)".*/\1/p' |
    grep -- "$1\$" | head -n 1
}

if [ -n "${HUEY_REMOTE_VERSION:-}" ]; then
  URL="${API%/}/tags/v${HUEY_REMOTE_VERSION#v}"
else
  URL="${API%/}/latest"
fi
RELEASE="$(fetch "$URL")" || fail "couldn't find a release at $URL."
TAG="$(printf '%s' "$RELEASE" | tr ',' '\n' | sed -n 's/.*"tag_name" *: *"\([^"]*\)".*/\1/p' | head -n 1)"
VERSION="${TAG#v}"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT INT TERM

sudo_run() {
  if [ "$(id -u)" = 0 ]; then "$@"; else sudo "$@"; fi
}

case "$(uname -s)" in
  Darwin)
    URL="$(asset_url _universal.app.tar.gz)"
    [ -n "$URL" ] || fail "release $TAG has no macOS app."
    say "Downloading Huey Remote $VERSION..."
    fetch "$URL" "$TMP/huey-remote.app.tar.gz"
    tar -xzf "$TMP/huey-remote.app.tar.gz" -C "$TMP"
    DEST=/Applications
    [ -w "$DEST" ] || { DEST="$HOME/Applications"; mkdir -p "$DEST"; }
    pkill -x "Huey Remote" 2>/dev/null || pkill -x huey-remote 2>/dev/null || true
    rm -rf "$DEST/Huey Remote.app"
    ditto "$TMP/Huey Remote.app" "$DEST/Huey Remote.app"
    # Downloaded by a script, not a browser, but clear the flag in case.
    xattr -dr com.apple.quarantine "$DEST/Huey Remote.app" 2>/dev/null || true
    open "$DEST/Huey Remote.app"
    say "Huey Remote $VERSION is installed in $DEST. It's in the menu bar, and keeps itself up to date."
    ;;

  Linux)
    case "$(uname -m)" in
      x86_64 | amd64) ;;
      *) fail "there's no Linux build for $(uname -m) yet (x86_64 only)." ;;
    esac
    FORMAT="${HUEY_REMOTE_FORMAT:-}"
    if [ -z "$FORMAT" ]; then
      if command -v apt-get >/dev/null 2>&1; then FORMAT=deb
      elif command -v dnf >/dev/null 2>&1 || command -v zypper >/dev/null 2>&1; then FORMAT=rpm
      else FORMAT=appimage
      fi
    fi
    pkill -x huey-remote 2>/dev/null || true
    case "$FORMAT" in
      deb)
        URL="$(asset_url _amd64.deb)"
        [ -n "$URL" ] || fail "release $TAG has no .deb package."
        say "Downloading Huey Remote $VERSION..."
        fetch "$URL" "$TMP/huey-remote.deb"
        chmod 644 "$TMP/huey-remote.deb"; chmod 755 "$TMP"   # apt reads it as the _apt user
        say "Installing (this asks for your password)..."
        sudo_run apt-get install -y "$TMP/huey-remote.deb"
        ;;
      rpm)
        URL="$(asset_url .x86_64.rpm)"
        [ -n "$URL" ] || fail "release $TAG has no .rpm package."
        say "Downloading Huey Remote $VERSION..."
        fetch "$URL" "$TMP/huey-remote.rpm"
        say "Installing (this asks for your password)..."
        if command -v dnf >/dev/null 2>&1; then
          sudo_run dnf install -y "$TMP/huey-remote.rpm"
        else
          sudo_run zypper --non-interactive install --allow-unsigned-rpm "$TMP/huey-remote.rpm"
        fi
        ;;
      appimage)
        URL="$(asset_url _amd64.AppImage)"
        [ -n "$URL" ] || fail "release $TAG has no AppImage."
        say "Downloading Huey Remote $VERSION..."
        BIN="$HOME/.local/bin"
        mkdir -p "$BIN" "$HOME/.local/share/applications"
        fetch "$URL" "$TMP/huey-remote"
        chmod +x "$TMP/huey-remote"
        mv -f "$TMP/huey-remote" "$BIN/huey-remote"
        cat > "$HOME/.local/share/applications/huey-remote.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Huey Remote
Comment=Switch your Hue Sync Box to this computer
Exec=$BIN/huey-remote
Categories=Utility;
EOF
        case ":$PATH:" in *":$BIN:"*) ;; *) say "Note: $BIN isn't on your PATH." ;; esac
        ;;
      *) fail "HUEY_REMOTE_FORMAT must be deb, rpm or appimage." ;;
    esac
    say "Huey Remote $VERSION is installed. Open it from your app menu."
    ;;

  *)
    fail "this script is for macOS and Linux. On Windows, run in PowerShell:
  irm https://raw.githubusercontent.com/tbc-productions/huey-remote/main/install.ps1 | iex"
    ;;
esac
