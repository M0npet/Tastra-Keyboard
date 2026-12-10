#!/usr/bin/env bash
# Update the pacman package of Tastra from GitHub (until it is on the AUR).
# makepkg writes the version into PKGBUILD, so it runs on a copy, and the
# repo stays clean for the next git pull.
set -euo pipefail
repo="$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)"
work="${XDG_CACHE_HOME:-$HOME/.cache}/tastra-pkg"
git -C "$repo" checkout -q -- packaging/aur/tastra-git/PKGBUILD
git -C "$repo" pull --ff-only
mkdir -p "$work"
cp "$repo/packaging/aur/tastra-git/PKGBUILD" "$work/PKGBUILD"
cd "$work"
rm -f -- *.pkg.tar.*
makepkg -si "$@"
