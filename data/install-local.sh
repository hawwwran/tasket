#!/usr/bin/env bash
# Puts Tasket in the desktop's launcher when it was installed with cargo:
#
#   cargo install --locked --path crates/tasket-cli
#   cargo install --locked --path crates/tasket-app
#   data/install-local.sh              # data/install-local.sh --remove takes it out
#
# The Flatpak (plan, Phase 3b) brings its own entry and icon.
set -euo pipefail

id=com.hawwwran.tasket
here=$(dirname "$(readlink -f "$0")")
share=${XDG_DATA_HOME:-$HOME/.local/share}
entry=$share/applications/$id.desktop
icon=$share/icons/hicolor/scalable/apps/$id.svg

if [[ $# -gt 1 || ( $# -eq 1 && $1 != --remove ) ]]; then
    echo "usage: $0 [--remove]" >&2
    exit 2
fi

if [[ ${1:-} == --remove ]]; then
    rm -f "$entry" "$icon"
else
    # By its full path: the session's PATH may lack ~/.cargo/bin.
    app=$(command -v tasket-app) || {
        echo "tasket-app is not on PATH; install it first, as the top of $0 shows" >&2
        exit 1
    }
    # Written into the entry as it is, which other characters would need quoting for.
    if [[ ! $app =~ ^[A-Za-z0-9/._+-]+$ ]]; then
        echo "$app holds characters this script does not quote for a desktop entry" >&2
        exit 1
    fi
    mkdir -p "$(dirname "$entry")" "$(dirname "$icon")"
    sed "s|^Exec=tasket-app\$|Exec=$app|" "$here/$id.desktop" >"$entry"
    cp "$here/icons/$id.svg" "$icon"
fi
update-desktop-database "$share/applications" 2>/dev/null || true
