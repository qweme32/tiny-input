#!/bin/sh
# Installs or updates tiny-input for the current user.
# Usage: install.sh [path to a locally built binary]
set -eu

url=https://github.com/qweme32/tiny-input/releases/latest/download/tiny-input-linux-x86_64
bin=$HOME/.local/bin/tiny-input
unit=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/tiny-input.service

die() { echo "error: $*" >&2; exit 1; }

[ "$(id -u)" != 0 ] || die "run it as your user, not root"
for cmd in curl sha256sum pw-record pw-dump; do
    command -v "$cmd" >/dev/null || die "$cmd not found (pw-record and pw-dump come with PipeWire)"
done

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

if [ $# -gt 0 ]; then
    cp "$1" "$tmp/tiny-input"
else
    [ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || die "releases are for x86_64 Linux only; build from source instead"
    echo "Downloading tiny-input..."
    curl -fsSL -o "$tmp/tiny-input" "$url"
    sum=$(curl -fsSL "$url.sha256" | cut -d ' ' -f 1)
    echo "$sum  $tmp/tiny-input" | sha256sum -c - >/dev/null || die "checksum mismatch"
fi
install -Dm755 "$tmp/tiny-input" "$bin"

# "curl | sh" takes stdin, so the setup menu needs the terminal itself
if (: </dev/tty) 2>/dev/null; then
    "$bin" setup </dev/tty
else
    "$bin" setup
fi

if command -v systemctl >/dev/null; then
    mkdir -p "$(dirname "$unit")"
    cat >"$unit" <<EOF
[Unit]
Description=tiny-input voice typing
PartOf=graphical-session.target
After=graphical-session.target pipewire.service

[Service]
ExecStart=$bin daemon
Restart=on-failure
RestartSec=2

[Install]
WantedBy=graphical-session.target
EOF
    systemctl --user daemon-reload
    systemctl --user enable tiny-input
    systemctl --user restart tiny-input
else
    echo "No systemd: start \"$bin daemon\" with your session."
fi

echo
echo "Done. Now bind a key to: $bin toggle"
