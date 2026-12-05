#!/bin/sh
# Install Marathon: the menu bar app in ~/Applications and the `marathon`
# command in ~/.local/bin.
#
#   curl -fsSL https://marathon.abediaz.ai/install.sh | sh
#
# Set MARATHON_VERSION=0.1.3 to pin a version, or MARATHON_APP_DIR to put the
# app somewhere else (`marathon update` uses it to update the app where it is).
set -eu

appdir="${MARATHON_APP_DIR:-$HOME/Applications}"
app="$appdir/Marathon.app"

repo="abe238/marathon"
asset="Marathon-macos-arm64.tar.gz"
if [ -n "${MARATHON_VERSION:-}" ]; then
  url="https://github.com/$repo/releases/download/v$MARATHON_VERSION/$asset"
else
  url="https://github.com/$repo/releases/latest/download/$asset"
fi

say() { printf '%s\n' "$*"; }
die() { printf 'marathon install: %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = Darwin ] || die "Marathon is a Mac app. Nice try."
[ "$(uname -m)" = arm64 ] || die "Marathon needs an Apple Silicon Mac (for now)."
major=$(sw_vers -productVersion | cut -d. -f1)
[ "$major" -ge 14 ] || die "Marathon needs macOS 14 or later. You have $(sw_vers -productVersion)."

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

say "Downloading Marathon..."
curl -fsSL "$url" -o "$tmp/$asset" || die "download failed: $url"
curl -fsSL "$url.sha256" -o "$tmp/$asset.sha256" || die "checksum download failed"
want=$(tr -d ' \n' < "$tmp/$asset.sha256")
got=$(shasum -a 256 "$tmp/$asset" | cut -d' ' -f1)
[ "$want" = "$got" ] || die "checksum mismatch (expected $want, got $got)"

tar -xzf "$tmp/$asset" -C "$tmp"
[ -d "$tmp/Marathon.app" ] || die "the download did not contain Marathon.app"

# Updating? Note any running session, so quitting the old app doesn't end it.
resume=""
old="$app/Contents/Helpers/marathon"
[ -x "$old" ] || old="$HOME/.local/bin/marathon"
if [ -x "$old" ] && st=$("$old" status --json 2>/dev/null); then
  field() { printf '%s' "$st" | plutil -extract "$1" raw -o - - 2>/dev/null || true; }
  mode=$(field session.mode)
  if [ -n "$mode" ]; then
    left=$(field remaining_secs)
    case "$left" in ''|*[!0-9]*) resume="on" ;; *) resume="on ${left}s" ;; esac
    [ "$mode" = system ] && resume="$resume --display-sleep-ok"
  fi
fi

osascript -e 'quit app id "com.github.abe238.marathon"' >/dev/null 2>&1 || true
pkill -x Marathon >/dev/null 2>&1 || true

mkdir -p "$appdir" "$HOME/.local/bin"
rm -rf "$app"
mv "$tmp/Marathon.app" "$app"
# curl does not mark downloads as quarantined, but clear it anyway so the app opens with no prompt.
xattr -dr com.apple.quarantine "$app" 2>/dev/null || true
ln -sf "$app/Contents/Helpers/marathon" "$HOME/.local/bin/marathon"
# A helper holds the session until the new app takes it over.
# shellcheck disable=SC2086
[ -n "$resume" ] && "$HOME/.local/bin/marathon" $resume >/dev/null 2>&1 || true
open "$app"

# `marathon update` says its own goodbye.
[ -n "${MARATHON_UPDATING:-}" ] && exit 0
say "Installed. Look for the shoe in your menu bar."
case ":$PATH:" in
  *":$HOME/.local/bin:"*) say "Try: marathon ai on" ;;
  *) say "Add ~/.local/bin to your PATH to use the command:"
     say "  echo 'export PATH=\"\$HOME/.local/bin:\$PATH\"' >> ~/.zshrc" ;;
esac
