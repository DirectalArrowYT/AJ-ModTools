#!/usr/bin/env bash
# Install Moveset Studio as a desktop app (Linux): release build into AJ-ModTools/tools/bin, an app-menu entry
# and an icon. Re-run after pulling to update. Machine paths (FMCLI, MS_CACHE, where retoc/uatool live) go in
# ~/.config/moveset-studio/env, written on first install from the current environment; edit it freely.
set -euo pipefail
app="$(cd "$(dirname "$0")" && pwd)"
tools="$(cd "$app/../.." && pwd)"          # AJ-ModTools/tools
bin="$tools/bin"
mkdir -p "$bin"

echo "building release..."
(cd "$app" && cargo build --release -j "${JOBS:-4}")
target="${CARGO_TARGET_DIR:-$app/target}"
install -m755 "$target/release/moveset-studio" "$bin/moveset-studio"

# retoc and uatool, for timing/clip exports: copy them next to the app when they're only on PATH
if [ ! -x "$bin/retoc" ] && command -v retoc >/dev/null; then cp "$(command -v retoc)" "$bin/retoc"; fi
if [ ! -x "$bin/uatool/uatool" ] && command -v uatool >/dev/null; then
    cp -r "$(dirname "$(readlink -f "$(command -v uatool)")")" "$bin/uatool"
fi

cfg="${XDG_CONFIG_HOME:-$HOME/.config}/moveset-studio"
mkdir -p "$cfg"
if [ ! -f "$cfg/env" ]; then
    {
        echo "# sourced by the Moveset Studio launcher"
        [ -n "${FMCLI:-}" ] && echo "export FMCLI=\"$FMCLI\""
        [ -n "${MS_CACHE:-}" ] && echo "export MS_CACHE=\"$MS_CACHE\""
        echo "# export MS_PROJECT=/path/to/project   # project to open on start"
    } >"$cfg/env"
    echo "wrote $cfg/env (check FMCLI and MS_CACHE in it)"
fi

cat >"$bin/moveset-studio-launch" <<EOF
#!/usr/bin/env bash
cfg="\${XDG_CONFIG_HOME:-\$HOME/.config}/moveset-studio/env"
[ -f "\$cfg" ] && . "\$cfg"
exec "$bin/moveset-studio" "\$@"
EOF
chmod +x "$bin/moveset-studio-launch"

icons="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$icons" "$apps"
cp "$app/assets/moveset-studio.svg" "$icons/moveset-studio.svg"
cat >"$apps/moveset-studio.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Moveset Studio
Comment=Edit AJ movesets: hitboxes, damage, timing, effects
Exec=$bin/moveset-studio-launch
Icon=moveset-studio
Terminal=false
Categories=Development;
StartupWMClass=moveset-studio
EOF
command -v update-desktop-database >/dev/null && update-desktop-database "$apps" >/dev/null 2>&1 || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "${icons%/scalable/apps}" 2>/dev/null || true
echo "installed: app menu -> Moveset Studio ($bin/moveset-studio)"
