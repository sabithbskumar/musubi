#!/bin/sh
# Installs Musubi for the current user: the icon and a desktop entry, so launchers, taskbars
# and Wayland compositors show the app with its icon.
#
# From a release download (the binary sits next to this assets folder), it also copies the binary
# to ~/.local/bin. From a source checkout, the entry runs target/release/musubi. Or pass the
# binary to use as the first argument.
set -e
here=$(cd "$(dirname "$0")" && pwd)
top=$(cd "$here/.." && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
if [ -n "$1" ]; then
    bin=$1
elif [ -x "$top/musubi" ]; then
    install -Dm755 "$top/musubi" "$HOME/.local/bin/musubi"
    bin=$HOME/.local/bin/musubi
    echo "Installed: $bin"
else
    bin=$top/target/release/musubi
fi
for s in 16 32 48 64 128 256 512; do
    install -Dm644 "$here/icons/musubi-$s.png" "$data/icons/hicolor/${s}x${s}/apps/musubi.png"
done
install -Dm644 "$here/icons/musubi.svg" "$data/icons/hicolor/scalable/apps/musubi.svg"
mkdir -p "$data/applications"
sed "s|^Exec=.*|Exec=\"$bin\"|" "$here/musubi.desktop" > "$data/applications/musubi.desktop"
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$data/icons/hicolor" || true
command -v update-desktop-database >/dev/null && update-desktop-database -q "$data/applications" || true
echo "Installed: $data/applications/musubi.desktop"
