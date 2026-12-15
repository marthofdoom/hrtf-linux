#!/bin/bash
# SPDX-License-Identifier: MIT
# install.sh - user-level install of hrtf-linux (no root, no WirePlumber script; the tray autostart entry is the only thing that runs at login;
#   the systemd user unit file is copied but never enabled or started).
#
# usage: tools/install.sh [--prefix DIR] [--uninstall] [--dry-run] [--no-build] [--config-dir DIR] [--no-daemon-reload]
#   --prefix DIR      default ~/.local  -> DIR/bin, DIR/share/hrtf-linux/...
#   --config-dir DIR  default ${XDG_CONFIG_HOME:-~/.config}/hrtf-linux (hrtf.toml is created ONLY if absent)
#   --uninstall       remove exactly what the manifest (DIR/share/hrtf-linux/install-manifest.txt) lists
#   --dry-run         print the plan, change nothing
#   --no-build        use the existing target/release binaries
#   --no-daemon-reload  do not run `systemctl --user daemon-reload` after installing the unit file
#   Tray (D-210): hrtf-tray -> DIR/bin, icons -> DIR/share/icons/hicolor/scalable/status, .desktop -> DIR/share/applications
#   and ${XDG_CONFIG_HOME:-~/.config}/autostart (autostart only: nothing is started now). The unit file goes to
#   ${XDG_CONFIG_HOME:-~/.config}/systemd/user/hrtf-linux.service (needed by the tray/`hrtfctl on`); an existing differing one is saved as .bak first;
#   a launcher/autostart file you disabled (Hidden=true) is kept untouched, a modified one is saved as .bak first.
# Lookup (D-064 + run.rs): `hrtfctl run` starts the sibling <exe dir>/hrtf-pw (else hrtf-pw from PATH); hrtf-pw finds the
# HRIR by name in <exe>/../share/hrtf-linux/hrtf, which is where this script puts it.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
PREFIX="$HOME/.local"
CFGDIR="${XDG_CONFIG_HOME:-$HOME/.config}/hrtf-linux"
UNINSTALL=0 DRY=0 BUILD=1 RELOAD=1
while [ $# -gt 0 ]; do
    case $1 in
    --prefix) PREFIX=${2:?--prefix DIR}; shift ;;
    --config-dir) CFGDIR=${2:?--config-dir DIR}; shift ;;
    --uninstall) UNINSTALL=1 ;;
    --dry-run) DRY=1 ;;
    --no-build) BUILD=0 ;;
    --no-daemon-reload) RELOAD=0 ;;
    -h | --help) sed -n "3,/^set -eu/p" "$0" | sed "\$d"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
    shift
done
case $PREFIX in /*) ;; *) PREFIX=$(pwd)/$PREFIX ;; esac
case $CFGDIR in /*) ;; *) CFGDIR=$(pwd)/$CFGDIR ;; esac
if [ -n "${XDG_CONFIG_HOME:-}" ]; then
    case $XDG_CONFIG_HOME in /*) ;; *) echo "XDG_CONFIG_HOME must be an absolute path (got '$XDG_CONFIG_HOME')" >&2; exit 2 ;; esac
    case $XDG_CONFIG_HOME in *$'\n'*) echo "newline in XDG_CONFIG_HOME is not supported" >&2; exit 2 ;; esac
fi
BIN="$PREFIX/bin"
SHARE="$PREFIX/share/hrtf-linux"
MANIFEST="$SHARE/install-manifest.txt"
CFG="$CFGDIR/hrtf.toml"
XCFG="${XDG_CONFIG_HOME:-$HOME/.config}"
UNITDIR="$XCFG/systemd/user"
UNIT="$UNITDIR/hrtf-linux.service"
AUTODIR="$XCFG/autostart"
AUTOSTART="$AUTODIR/hrtf-linux-tray.desktop"
APPDIR="$PREFIX/share/applications"
ICONDIR="$PREFIX/share/icons/hicolor/scalable/status"
ICONS=("$ROOT"/assets/icons/*.svg)

run() { if [ $DRY -eq 1 ]; then echo "  [dry-run] $*"; else "$@"; fi; }

# --- quoting helpers (no sed/pattern substitution: paths may contain spaces, & | \ % $ " ` ...)
case $PREFIX$CFGDIR$HOME in *$'\n'*) echo "newline in prefix/config dir/HOME is not supported" >&2; exit 2 ;; esac
# desktop-entry Exec argument: double-quoted; \ " ` $ escaped with a backslash, and the backslash itself doubled for the
# string-value layer (4 backslashes in the file mean one); % -> %%.
desktop_quote() {
    local s=$1 out="" c i
    for ((i = 0; i < ${#s}; i++)); do
        c=${s:i:1}
        case $c in
        '\') out+='\\\\' ;;
        '"') out+='\\"' ;;
        '`') out+='\\`' ;;
        '$') out+='\\$' ;;
        '%') out+='%%' ;;
        *) out+=$c ;;
        esac
    done
    printf '"%s"' "$out"
}
# systemd command-line word: double-quoted, \ and " backslash-escaped, % -> %%, $ -> $$ (not for the executable word $2=exe:
# systemd does no variable substitution there, so a literal $ stays single).
systemd_quote() {
    local s=$1 exe=${2:-} out="" c i
    for ((i = 0; i < ${#s}; i++)); do
        c=${s:i:1}
        case $c in
        '\') out+='\\' ;;
        '"') out+='\"' ;;
        '%') out+='%%' ;;
        '$') if [ -n "$exe" ]; then out+='$'; else out+='$$'; fi ;;
        *) out+=$c ;;
        esac
    done
    printf '"%s"' "$out"
}
# desktop file text: the template with its Exec= line replaced; extra lines appended ($2...)
gen_desktop() {
    local line
    while IFS= read -r line || [ -n "$line" ]; do
        case $line in Exec=*) printf 'Exec=%s\n' "$(desktop_quote "$BIN/hrtf-tray")" ;; *) printf '%s\n' "$line" ;; esac
    done <"$ROOT/assets/desktop/hrtf-linux-tray.desktop"
    for line in "$@"; do printf '%s\n' "$line"; done
}
# unit text from template $1: the raw template when HOME/prefix are plain (keeps %h), else ExecStart regenerated with quoted absolute paths.
gen_unit() {
    local src=$1 line
    if [ "$BIN" = "$HOME/.local/bin" ] && [ "$CFG" = "$HOME/.config/hrtf-linux/hrtf.toml" ] && [[ $HOME =~ ^[A-Za-z0-9_./-]+$ ]]; then
        cat "$src"
        return
    fi
    while IFS= read -r line || [ -n "$line" ]; do
        case $line in
        ExecStart=*) printf 'ExecStart=%s --config %s --target @previous\n' "$(systemd_quote "$BIN/hrtf-pw" exe)" "$(systemd_quote "$CFG")" ;;
        *) printf '%s\n' "$line" ;;
        esac
    done <"$src"
}
# atomically write stdin-less text $2 to file $1 (temp file next to it)
TMPS=()
cleanup() { [ ${#TMPS[@]} -eq 0 ] || rm -f -- "${TMPS[@]}"; }
trap cleanup EXIT
write_file() {
    local dest=$1 t
    # never write through a symlink (that would overwrite the user's dotfiles file): backup_file moved a link away first
    if [ -L "$dest" ]; then echo "refusing to write through symlink $dest" >&2; return 1; fi
    t=$(mktemp "$dest.XXXXXX") || return 1
    TMPS+=("$t")
    printf '%s' "$2" >"$t" || return 1
    if [ -e "$dest" ]; then chmod --reference="$dest" -- "$t" || return 1; else chmod 644 -- "$t" || return 1; fi
    mv -f -- "$t" "$dest"
}
# timestamp-named backup: keep the first plain .bak (the original) and only the newest 3 of OUR .bak.<YYYYmmdd>-<HHMMSS>-<pid> files
# (pruned by name; any other .bak.* is the user's and is never touched). A symlink is moved as a link (it survives as the .bak).
backup_file() {
    local f=$1 b="$1.bak" x
    [ ! -e "$b" ] && [ ! -L "$b" ] || b="$f.bak.$(date +%Y%m%d-%H%M%S)-$$"
    echo "existing different file saved as $b"
    if [ -L "$f" ]; then run mv -- "$f" "$b"; else run cp -p -- "$f" "$b"; fi
    if [ $DRY -eq 0 ]; then
        local olds=()
        for x in "$f".bak.[0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]-[0-9][0-9][0-9][0-9][0-9][0-9]-*; do [ -e "$x" ] && olds+=("$x"); done
        if [ ${#olds[@]} -gt 3 ]; then
            printf '%s\n' "${olds[@]}" | LC_ALL=C sort | head -n $((${#olds[@]} - 3)) | while IFS= read -r x; do rm -f -- "$x"; done
        fi
    fi
}
# restore "$1.bak" over "$1" after we removed our file, but only a genuinely foreign one (a symlink is always the user's)
restore_foreign_bak() {
    local f=$1 b="$1.bak" ours=0
    [ -e "$b" ] || [ -L "$b" ] || return 0
    if [ ! -L "$b" ]; then
        if [ "$f" = "$UNIT" ]; then is_our_unit "$b" && ours=1; else grep -qF 'HRTF Linux tray' -- "$b" 2>/dev/null && ours=1; fi
    fi
    if [ $ours -eq 0 ]; then echo "restoring your original from $b -> $f"; run mv -- "$b" "$f"; fi
}
# true when the file is (an older version of) our own unit
is_our_unit() { grep -qF -e 'hrtf-linux systemd --user unit' -e 'hrtf-pw' -- "$1" 2>/dev/null; }
# user-disabled launcher (KDE/GNOME write these into the same file)
user_disabled() { grep -qE '^(Hidden=true|X-GNOME-Autostart-enabled=false|NoDisplay=true)' -- "$1" 2>/dev/null; }
desktop_text() { if [ "$1" = "$AUTOSTART" ]; then gen_desktop "X-KDE-autostart-after=panel" "X-GNOME-Autostart-enabled=true"; else gen_desktop; fi; }

if [ $UNINSTALL -eq 1 ]; then
    echo "hrtf-linux uninstall (prefix $PREFIX)"
    [ -f "$MANIFEST" ] || { echo "no manifest at $MANIFEST: nothing recorded as installed, removing nothing."; exit 0; }
    echo "will remove (listed in $MANIFEST):"
    sed 's/^/  /' "$MANIFEST"
    # the unit file is yours to edit: remove it only if it is still byte-identical to what we installed
    # (compared with the text we would generate for this prefix/HOME, not with the raw template)
    UNIT_SAME=0
    if [ -f "$UNIT" ] && [ -f "$SHARE/hrtf-linux.service" ] && cmp -s "$UNIT" <(gen_unit "$SHARE/hrtf-linux.service"); then
        UNIT_SAME=1
    fi
    while IFS= read -r f; do
        [ -n "$f" ] || continue
        case $f in "$PREFIX"/* | "$CFGDIR"/* | "$UNITDIR"/* | "$AUTODIR"/*) ;; *) echo "  refusing path outside prefix/config/unit/autostart dirs: $f" >&2; continue ;; esac
        if [ "$f" = "$UNIT" ] && [ $UNIT_SAME -eq 0 ]; then
            echo "  kept $f (differs from the installed template: remove it by hand if you want)"; continue
        fi
        case $f in
        "$AUTOSTART" | "$APPDIR/hrtf-linux-tray.desktop")
            if [ -f "$f" ] && ! cmp -s "$f" <(desktop_text "$f"); then
                echo "  kept $f (modified since install, e.g. disabled by you: remove it by hand if you want)"; continue
            fi ;;
        esac
        run rm -f -- "$f"
        case $f in "$UNIT" | "$AUTOSTART" | "$APPDIR/hrtf-linux-tray.desktop") restore_foreign_bak "$f" ;; esac
    done <"$MANIFEST"
    run rm -f -- "$MANIFEST"
    for d in "$SHARE/docs" "$SHARE/hrtf" "$SHARE"; do run rmdir --ignore-fail-on-non-empty "$d" 2>/dev/null || true; done
    if [ -f "$CFG" ]; then echo "kept your config $CFG (delete it by hand if you want)."; fi
    if [ $RELOAD -eq 1 ] && [ $DRY -eq 0 ] && [ $UNIT_SAME -eq 1 ] && command -v systemctl >/dev/null 2>&1; then
        systemctl --user daemon-reload || echo "(systemctl --user daemon-reload failed: harmless, run it by hand)" >&2
    fi
    echo "tray: stop a running one with 'pkill -x hrtf-tray'; other $UNIT.bak* files were left in place."
    echo "NOTE: uninstall must be run with the same --prefix / --config-dir / XDG_CONFIG_HOME as the install (it looks for the manifest and the unit/autostart files there)."
    echo "not touched: running nodes (hrtfctl off / they exit by themselves), Steam launch options, state/logs under \$XDG_STATE_HOME/hrtf-linux."
    exit 0
fi

HRIRS=("$ROOT"/data/hrtf/*.hrir)
[ -e "${ICONS[0]}" ] || { echo "no assets/icons/*.svg in $ROOT" >&2; exit 2; }
[ -f "$ROOT/assets/desktop/hrtf-linux-tray.desktop" ] || { echo "missing assets/desktop/hrtf-linux-tray.desktop in $ROOT" >&2; exit 2; }
[ -e "${HRIRS[0]}" ] || { echo "no data/hrtf/*.hrir in $ROOT" >&2; exit 2; }
echo "hrtf-linux install"
echo "  prefix:  $PREFIX    config dir: $CFGDIR    dry-run: $DRY"
echo "plan:"
[ $BUILD -eq 1 ] && echo "  1. cargo build --release -p hrtf-pw -p hrtf-cli -p hrtf-tray" || echo "  1. (build skipped, using target/release)"
echo "  2. install  target/release/hrtfctl, hrtf-pw, hrtf-tray -> $BIN/"
for h in "${HRIRS[@]}"; do echo "  3. install  $(basename "$h") -> $SHARE/hrtf/"; done
if [ -e "$CFG" ]; then echo "  4. config $CFG exists: left untouched (diff hint printed)"
else echo "  4. create   $CFG from config/hrtf.toml"; fi
echo "  5. install  templates/hrtf-linux.service -> $SHARE/ (template copy; step 7 installs the unit file from it)"
echo "  6. tray: install ${#ICONS[@]} icons -> $ICONDIR/, hrtf-linux-tray.desktop -> $APPDIR/, guide -> $SHARE/docs/USING.md"
echo "     autostart entry $AUTOSTART (starts the tray at your next login only; nothing is started now)"
echo "  7. systemd user unit FILE -> $UNIT (copy of the template; NOT enabled, NOT started; an existing different file is saved as .bak)"
echo "  8. write manifest $MANIFEST"
echo "NOT done: enabling/starting any systemd unit, WirePlumber script, default sink, any running PipeWire/Steam setting."
echo "NOTE: the bundled KEMAR HRIR has no stated licence (D-015): fine for your personal use, do not redistribute it."
[ $DRY -eq 1 ] && echo "(dry run: nothing below is executed)"

if [ $BUILD -eq 1 ]; then
    # rustup reads rust-toolchain.toml from the current directory, not from --manifest-path.
    run env -C "$ROOT" cargo build --release -p hrtf-pw -p hrtf-cli -p hrtf-tray
fi
for b in hrtfctl hrtf-pw hrtf-tray; do
    [ $DRY -eq 1 ] || [ -x "$ROOT/target/release/$b" ] || { echo "missing $ROOT/target/release/$b (build first)" >&2; exit 2; }
done
NEW=()
run mkdir -p "$BIN" "$SHARE/hrtf"
for b in hrtfctl hrtf-pw hrtf-tray; do
    # install via temp + rename so a running binary is replaced safely (no ETXTBSY)
    TMPS+=("$BIN/.$b.new.$$")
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
# ---- tray assets (D-210)
run mkdir -p "$ICONDIR" "$APPDIR" "$AUTODIR" "$SHARE/docs"
for i in "${ICONS[@]}"; do
    run install -m 644 "$i" "$ICONDIR/$(basename "$i")"
    NEW+=("$ICONDIR/$(basename "$i")")
done
run install -m 644 "$ROOT/docs/USING.md" "$SHARE/docs/USING.md"
NEW+=("$SHARE/docs/USING.md")
for d in "$APPDIR/hrtf-linux-tray.desktop" "$AUTOSTART"; do
    DTXT=$(desktop_text "$d")
    if [ -e "$d" ] && cmp -s <(printf '%s\n' "$DTXT") "$d"; then :
    elif [ -e "$d" ] && user_disabled "$d"; then
        echo "kept $d: it is disabled/hidden by you (Hidden=true or similar). Our version was NOT written; remove the file and rerun to reset."
    elif [ $DRY -eq 1 ]; then echo "  [dry-run] write $d (Exec=$(desktop_quote "$BIN/hrtf-tray"))"
    else
        { [ ! -e "$d" ] && [ ! -L "$d" ]; } || backup_file "$d"
        write_file "$d" "$DTXT
"
    fi
    NEW+=("$d")
done
if command -v gtk-update-icon-cache >/dev/null 2>&1 && [ -f "$PREFIX/share/icons/hicolor/index.theme" ] && [ $DRY -eq 0 ]; then
    gtk-update-icon-cache -q -t "$PREFIX/share/icons/hicolor" 2>/dev/null || true
fi
# ---- systemd user unit FILE (never enabled/started here)
UNIT_TXT=$(gen_unit "$ROOT/templates/hrtf-linux.service")
UNIT_CHANGED=0 UNIT_OK=1
case $BIN in *\\* | *'"'*) UNIT_OK=0; echo "NOT installing the unit file: systemd cannot take a backslash or double quote in the hrtf-pw path ($BIN). Use another --prefix." >&2 ;; esac
if [ $UNIT_OK -eq 0 ]; then :
elif [ -e "$UNIT" ] && cmp -s <(printf '%s\n' "$UNIT_TXT") "$UNIT"; then echo "unit file already up to date: $UNIT"
else
    if [ -e "$UNIT" ] || [ -L "$UNIT" ]; then
        backup_file "$UNIT"
    fi
    run mkdir -p "$UNITDIR"
    if [ $DRY -eq 1 ]; then echo "  [dry-run] write $UNIT"; else write_file "$UNIT" "$UNIT_TXT
"; fi
    UNIT_CHANGED=1
fi
[ $UNIT_OK -eq 0 ] || NEW+=("$UNIT")
if [ $UNIT_CHANGED -eq 1 ] && [ $RELOAD -eq 1 ] && [ $DRY -eq 0 ] && command -v systemctl >/dev/null 2>&1; then
    systemctl --user daemon-reload || echo "(systemctl --user daemon-reload failed: harmless, run it by hand)" >&2
fi
if [ -e "$CFG" ]; then
    echo "config exists, not overwritten: $CFG"
    echo "  compare with the shipped one:  diff -u $CFG $ROOT/config/hrtf.toml"
    # Automatic input detection (D-250) is opt-in for an existing config: print the change, never make it.
    if grep -q '^layout *= *"auto"' "$CFG" 2>/dev/null; then
        echo "  [node] layout is already \"auto\" (7.1 sink, stereo / 5.1 / 7.1 detected from the signal)."
    elif grep -q '^layout *= *"' "$CFG" 2>/dev/null; then
        echo "  automatic stereo / 5.1 / 7.1 detection (games see a 7.1 device; docs/SURROUND.md) is ONE line, yours to make:"
        echo "    sed -i 's/^layout *= *\"[^\"]*\"/layout = \"auto\"/' '$CFG'    # then Disable + Enable in the tray (or: hrtfctl off; hrtfctl on)"
    else
        echo "  automatic stereo / 5.1 / 7.1 detection: add  layout = \"auto\"  under [node] in $CFG (docs/SURROUND.md)."
    fi
else
    run mkdir -p "$CFGDIR"
    run install -m 644 "$ROOT/config/hrtf.toml" "$CFG" # deliberately not in the manifest: it is yours to edit, uninstall keeps it
fi
if [ $DRY -eq 0 ]; then
    # keep earlier manifest entries (e.g. a config created by a previous run), add new ones, dedupe; the manifest never lists itself.
    # Exact string compare (ENVIRON, no regex, no -v escape processing): prefixes may contain [ ] \ & etc.
    MT=$(mktemp "$MANIFEST.XXXXXX"); TMPS+=("$MT")
    { [ -f "$MANIFEST" ] && cat "$MANIFEST"; printf '%s\n' "${NEW[@]}"; } | LC_ALL=C sort -u | M="$MANIFEST" awk 'NF && $0 != ENVIRON["M"]' >"$MT"
    # never replace an existing manifest with an empty one
    [ -s "$MT" ] || { echo "ERROR: computed an empty manifest; keeping the old one at $MANIFEST" >&2; exit 1; }
    mv -f "$MT" "$MANIFEST"
fi
echo
[ $DRY -eq 1 ] && echo "(dry run: nothing was changed)" || echo "installed."
echo "tray: $BIN/hrtf-tray (starts at next login via $AUTOSTART; start it now with: $BIN/hrtf-tray &)"
echo "  remove the autostart: rm '$AUTOSTART'     remove everything: tools/install.sh --uninstall"
echo "  the unit $UNIT is installed but NOT enabled or started (the tray's Enable / 'hrtfctl on' starts it)."
echo "Steam launch option:  $BIN/hrtfctl run -- %command%"
case ":$PATH:" in *":$BIN:"*) ;; *) echo "($BIN is not on PATH: use the absolute path above)" ;; esac
echo "check:  $BIN/hrtfctl status    (before any game: 'node unreachable' is normal)    guide: docs/USING.md"
