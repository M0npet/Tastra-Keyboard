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
# The word lists (frequencies, word pairs, block list) and the emoji
# keywords: the program looks for them in ../share/tastra next to itself.
data="$HOME/.local/share/tastra"
for set in frequency bigrams blocklist; do
    mkdir -p "$data/$set"
    cp "$repo/data/$set/"*.txt "$data/$set/"
done
mkdir -p "$data/emoji"
cp "$repo/data/emoji/"*.tsv "$data/emoji/"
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

echo "Installed: $bin ($(du -h "$bin" | cut -f1)), word lists in $data"
if ! ls /usr/lib/libhunspell*.so* >/dev/null 2>&1; then
    echo "No libhunspell: words are not checked and typos not corrected. sudo pacman -S --needed hunspell"
fi
if ! ls /usr/share/hunspell/*.dic "$data/dictionaries/"*.dic >/dev/null 2>&1; then
    echo "No Hunspell dictionaries found: $repo/scripts/tastra-dictionaries.sh fetches them"
fi
if [ ! -e /usr/share/unicode/emoji/emoji-test.txt ]; then
    echo "No Unicode emoji list: the emoji panel has only ~55 emoji. sudo pacman -S --needed unicode-emoji"
fi
if ! fc-list ':charset=1f600' file 2>/dev/null | grep -qi emoji; then
    echo "No colour emoji font: sudo pacman -S --needed noto-fonts-emoji"
fi
echo "Now: kcmshell6 kcm_virtualkeyboard  ->  Tastra (Rust)  ->  Apply"
echo "Back to the Qt version: the same window  ->  Tastra  ->  Apply"
