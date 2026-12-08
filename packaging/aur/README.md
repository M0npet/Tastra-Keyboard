# AUR package

`tastra-git/PKGBUILD` builds Tastra from the main branch into a normal pacman
package (`/usr/bin/tastra`, the desktop file KWin lists, `tastra-dictionaries`,
`tastra-voice-setup`). CI builds and installs it on Arch for every push.

Try it locally, without the AUR:

    cd packaging/aur/tastra-git
    makepkg -si

Publish it (once; needs an account on https://aur.archlinux.org with an SSH
public key in its profile):

    git clone ssh://aur@aur.archlinux.org/tastra-git.git ~/aur-tastra-git
    cp packaging/aur/tastra-git/PKGBUILD ~/aur-tastra-git/
    cd ~/aur-tastra-git
    makepkg --printsrcinfo > .SRCINFO
    git add PKGBUILD .SRCINFO
    git commit -m "tastra-git: initial package"
    git push origin master

After that: `yay -S tastra-git`. The AUR copy only needs a new commit when the
PKGBUILD itself changes (dependencies, build steps); `pkgver` is worked out
from the source at build time.

Before switching from the `~/.local` install, remove it (settings and learned
words stay): `~/.local/bin/tastra-uninstall`, then install the package and
choose Tastra again in `kcmshell6 kcm_virtualkeyboard`.

After a system upgrade that brings a new Qt, rebuild:
`yay -S --rebuild tastra-git`.
