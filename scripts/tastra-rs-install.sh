#!/bin/sh
# Builds the Rust version of Tastra (branch `rust`) and installs it for this
# user next to the Qt package: ~/.local/bin/tastra-rs and a desktop file, so
# that it can be chosen in System Settings > Keyboard > Virtual Keyboard as
# "Tastra (Rust)". Needs: sudo pacman -S --needed rust
set -eu

repo=$(cd "$(dirname "$0")/.." && pwd)
bin="$HOME/.local/bin/tastra-rs"
desktop="$HOME/.local/share/applications/io.github.m0npet.TastraRust.desktop"

cargo build --release --locked --manifest-path "$repo/Cargo.toml"
install -Dm755 "$repo/target/release/tastra" "$bin"
mkdir -p "$(dirname "$desktop")"
cat > "$desktop" <<DESKTOP
[Desktop Entry]
Name=Tastra (Rust)
Comment=Privacy-first virtual keyboard for Wayland (Rust version, in development)
Exec=$bin
Type=Application
X-KDE-Wayland-VirtualKeyboard=true
Icon=input-keyboard-virtual
NoDisplay=true
DESKTOP
command -v kbuildsycoca6 >/dev/null 2>&1 && kbuildsycoca6 >/dev/null 2>&1 || true

echo "Installed: $bin ($(du -h "$bin" | cut -f1))"
echo "Now: kcmshell6 kcm_virtualkeyboard  ->  Tastra (Rust)  ->  Apply"
echo "Back to the Qt version: the same window  ->  Tastra  ->  Apply"
