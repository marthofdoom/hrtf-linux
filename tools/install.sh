#!/bin/bash
# SPDX-License-Identifier: MIT
# install.sh - user-level install of hrtf-linux (no root, no units, no WirePlumber script, nothing enabled).
#
# usage: tools/install.sh [--prefix DIR] [--uninstall] [--dry-run] [--no-build] [--config-dir DIR]
#   --prefix DIR      default ~/.local  -> DIR/bin, DIR/share/hrtf-linux/...
#   --config-dir DIR  default ${XDG_CONFIG_HOME:-~/.config}/hrtf-linux (hrtf.toml is created ONLY if absent)
#   --uninstall       remove exactly what the manifest (DIR/share/hrtf-linux/install-manifest.txt) lists
#   --dry-run         print the plan, change nothing
#   --no-build        use the existing target/release binaries
# Lookup (D-064 + run.rs): `hrtfctl run` starts the sibling <exe dir>/hrtf-pw (else hrtf-pw from PATH); hrtf-pw finds the
# HRIR by name in <exe>/../share/hrtf-linux/hrtf, which is where this script puts it.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
PREFIX="$HOME/.local"
CFGDIR="${XDG_CONFIG_HOME:-$HOME/.config}/hrtf-linux"
UNINSTALL=0 DRY=0 BUILD=1
while [ $# -gt 0 ]; do
    case $1 in
    --prefix) PREFIX=${2:?--prefix DIR}; shift ;;
    --config-dir) CFGDIR=${2:?--config-dir DIR}; shift ;;
    --uninstall) UNINSTALL=1 ;;
    --dry-run) DRY=1 ;;
    --no-build) BUILD=0 ;;
    -h | --help) sed -n 3,12p "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
    shift
done
case $PREFIX in /*) ;; *) PREFIX=$(pwd)/$PREFIX ;; esac
case $CFGDIR in /*) ;; *) CFGDIR=$(pwd)/$CFGDIR ;; esac
BIN="$PREFIX/bin"
SHARE="$PREFIX/share/hrtf-linux"
MANIFEST="$SHARE/install-manifest.txt"
CFG="$CFGDIR/hrtf.toml"

run() { if [ $DRY -eq 1 ]; then echo "  [dry-run] $*"; else "$@"; fi; }

if [ $UNINSTALL -eq 1 ]; then
    echo "hrtf-linux uninstall (prefix $PREFIX)"
    [ -f "$MANIFEST" ] || { echo "no manifest at $MANIFEST: nothing recorded as installed, removing nothing."; exit 0; }
    echo "will remove (listed in $MANIFEST):"
    sed 's/^/  /' "$MANIFEST"
    while IFS= read -r f; do
        [ -n "$f" ] || continue
        case $f in "$PREFIX"/* | "$CFGDIR"/*) ;; *) echo "  refusing path outside prefix/config: $f" >&2; continue ;; esac
        run rm -f -- "$f"
    done <"$MANIFEST"
    run rm -f -- "$MANIFEST"
    for d in "$SHARE/hrtf" "$SHARE"; do run rmdir --ignore-fail-on-non-empty "$d" 2>/dev/null || true; done
    if [ -f "$CFG" ]; then echo "kept your config $CFG (delete it by hand if you want)."; fi
    echo "not touched: running nodes (hrtfctl off / they exit by themselves), Steam launch options, state/logs under \$XDG_STATE_HOME/hrtf-linux."
    exit 0
fi

HRIRS=("$ROOT"/data/hrtf/*.hrir)
[ -e "${HRIRS[0]}" ] || { echo "no data/hrtf/*.hrir in $ROOT" >&2; exit 2; }
echo "hrtf-linux install"
echo "  prefix:  $PREFIX    config dir: $CFGDIR    dry-run: $DRY"
echo "plan:"
[ $BUILD -eq 1 ] && echo "  1. cargo build --release -p hrtf-pw -p hrtf-cli" || echo "  1. (build skipped, using target/release)"
echo "  2. install  target/release/hrtfctl, hrtf-pw -> $BIN/"
for h in "${HRIRS[@]}"; do echo "  3. install  $(basename "$h") -> $SHARE/hrtf/"; done
if [ -e "$CFG" ]; then echo "  4. config $CFG exists: left untouched (diff hint printed)"
else echo "  4. create   $CFG from config/hrtf.toml"; fi
echo "  5. install  templates/hrtf-linux.service -> $SHARE/ (a template only: NOT installed as a unit, nothing enabled)"
echo "  6. write manifest $MANIFEST"
echo "NOT done: systemd units, WirePlumber script, default sink, any running PipeWire/Steam setting."
echo "NOTE: the bundled KEMAR HRIR has no stated licence (D-015): fine for your personal use, do not redistribute it."
[ $DRY -eq 1 ] && echo "(dry run: nothing below is executed)"

if [ $BUILD -eq 1 ]; then
    run cargo build --release -p hrtf-pw -p hrtf-cli --manifest-path "$ROOT/Cargo.toml"
fi
for b in hrtfctl hrtf-pw; do
    [ $DRY -eq 1 ] || [ -x "$ROOT/target/release/$b" ] || { echo "missing $ROOT/target/release/$b (build first)" >&2; exit 2; }
done
NEW=()
run mkdir -p "$BIN" "$SHARE/hrtf"
for b in hrtfctl hrtf-pw; do
    # install via temp + rename so a running binary is replaced safely (no ETXTBSY)
    run install -m 755 "$ROOT/target/release/$b" "$BIN/.$b.new.$$"
    run mv -f "$BIN/.$b.new.$$" "$BIN/$b"
    NEW+=("$BIN/$b")
done
for h in "${HRIRS[@]}"; do
    run install -m 644 "$h" "$SHARE/hrtf/$(basename "$h")"
    NEW+=("$SHARE/hrtf/$(basename "$h")")
done
run install -m 644 "$ROOT/templates/hrtf-linux.service" "$SHARE/hrtf-linux.service"
NEW+=("$SHARE/hrtf-linux.service")
if [ -e "$CFG" ]; then
    echo "config exists, not overwritten: $CFG"
    echo "  compare with the shipped one:  diff -u $CFG $ROOT/config/hrtf.toml"
else
    run mkdir -p "$CFGDIR"
    run install -m 644 "$ROOT/config/hrtf.toml" "$CFG" # deliberately not in the manifest: it is yours to edit, uninstall keeps it
fi
if [ $DRY -eq 0 ]; then
    # keep earlier manifest entries (e.g. a config created by a previous run), add new ones, dedupe
    { [ -f "$MANIFEST" ] && cat "$MANIFEST"; printf '%s\n' "${NEW[@]}" "$MANIFEST"; } | sort -u | grep -v "^$MANIFEST\$" >"$MANIFEST.tmp" || true
    mv -f "$MANIFEST.tmp" "$MANIFEST"
fi
echo
[ $DRY -eq 1 ] && echo "(dry run: nothing was changed)" || echo "installed."
echo "Steam launch option:  $BIN/hrtfctl run -- %command%"
case ":$PATH:" in *":$BIN:"*) ;; *) echo "($BIN is not on PATH: use the absolute path above)" ;; esac
echo "check:  $BIN/hrtfctl status    (before any game: 'node unreachable' is normal)    guide: docs/USING.md"
