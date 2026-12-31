#!/bin/sh
# Baut Hindsight und installiert es nur für den eigenen Benutzer nach ~/.local.
# "./install.sh --remove" macht das rückgängig; Clips und Einstellungen bleiben.
set -eu
cd "$(dirname "$0")"
bin="$HOME/.local/bin"
share="${XDG_DATA_HOME:-$HOME/.local/share}"
desktop="$share/applications/dev.hindsight.Hindsight.desktop"
icon="$share/icons/hicolor/scalable/apps/hindsight.svg"

[ -x "$bin/hindsight" ] && "$bin/hindsight" quit >/dev/null 2>&1 || true

if [ "${1:-}" = "--remove" ]; then
    systemctl --user disable hindsight.service 2>/dev/null || true
    rm -f "$bin/hindsight" "$bin/hindsight-gui" "$desktop" "$icon" "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/hindsight.service"
    echo "Hindsight ist entfernt."
    exit 0
fi

for t in cargo ffmpeg ffprobe gpu-screen-recorder; do
    command -v "$t" >/dev/null || { echo "Es fehlt: $t" >&2; exit 1; }
done
cargo build --release
out="${CARGO_TARGET_DIR:-target}/release"
install -Dm755 "$out/hindsight" "$bin/hindsight"
install -Dm755 "$out/hindsight-gui" "$bin/hindsight-gui"
install -Dm644 assets/hindsight.svg "$icon"
# Die grafische Sitzung hat ~/.local/bin oft nicht im Suchpfad.
mkdir -p "$(dirname "$desktop")"
# Sonderzeichen zuerst für Desktop Entry/Exec, dann für den sed-Ersatz schützen.
gui=$(printf '%s' "$bin/hindsight-gui" | sed 's/[\\`"$]/\\&/g; s/\\/\\\\/g; s/%/%%/g; s/[\\&|]/\\&/g')
sed "s|^Exec=.*|Exec=\"$gui\"|" assets/dev.hindsight.Hindsight.desktop > "$desktop"
chmod 644 "$desktop"
echo "Fertig. Hindsight steht im App-Menü, oder im Terminal: hindsight-gui"
