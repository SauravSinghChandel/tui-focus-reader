#!/usr/bin/env bash
# Per-user Linux install. No sudo or desktop configuration required.
set -euo pipefail
cd "$(dirname "$0")"
config="${XDG_CONFIG_HOME:-$HOME/.config}"
dest="$config/reader"
bin="$HOME/.local/bin/reader"
tmux_conf="$config/tmux/tmux.conf"
if [[ -f "$HOME/.tmux.conf" ]]; then tmux_conf="$HOME/.tmux.conf"; fi
hypr_conf="$config/hypr/UserConfigs/WindowRules.conf"
tmux_line="source-file \"$dest/reader.tmux.conf\""
hypr_line="source = $dest/reader.hypr.conf"

check=false
standalone=false
for opt in "$@"; do
    case "$opt" in
        --check) check=true ;;
        --standalone) standalone=true ;;
        *) echo "Usage: ./install.sh [--check] [--standalone]" >&2; exit 1 ;;
    esac
done
if [[ ! -x target/release/reader || Cargo.toml -nt target/release/reader || Cargo.lock -nt target/release/reader ]] || find src -name '*.rs' -newer target/release/reader -print -quit | grep -q .; then
    cargo build --release --locked
fi
target/release/reader --version
if [[ -e "$bin" ]] && ! cmp -s "$bin" target/release/reader; then
    if [[ ! -f "$dest/installed.sha256" || -L "$bin" ]] || ! sha256sum --status -c "$dest/installed.sha256"; then
        echo "Existing executable differs at $bin. No changes made." >&2
        exit 1
    fi
fi

use_tmux=false
use_hypr=false
live=false
if ! $standalone && command -v tmux >/dev/null; then
    use_tmux=true
    if tmux list-sessions >/dev/null 2>&1; then
        live=true
        binding=$(tmux list-keys -T prefix v 2>/dev/null || true)
        if [[ -n "$binding" && "$binding" != *".local/bin/reader"* ]]; then
            echo "Prefix + v is occupied. Try ./install.sh --standalone" >&2
            exit 1
        fi
        tmux source-file -n "$PWD/integration/reader.tmux.conf"
    fi
    if [[ -f "$tmux_conf" ]] && grep -Eq '^[[:space:]]*bind(-key)?[[:space:]]+(-T[[:space:]]+prefix[[:space:]]+)?v[[:space:]]' "$tmux_conf"; then
        echo "Prefix + v is already configured in $tmux_conf. Try ./install.sh --standalone" >&2
        exit 1
    fi
fi
if ! $standalone && [[ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" && -f "$hypr_conf" ]] && command -v Hyprland >/dev/null; then
    Hyprland --verify-config --config "$PWD/integration/reader.hypr.conf" 2>&1 | grep -F 'config ok'
    use_hypr=true
fi
for f in reader.tmux.conf reader.hypr.conf; do
    if [[ -e "$dest/$f" ]] && ! cmp -s "$dest/$f" "integration/$f" && ! $standalone; then
        echo "Custom integration at $dest/$f. Try ./install.sh --standalone" >&2
        exit 1
    fi
done
if $check; then
    echo "Preflight passed. tmux=$use_tmux, live=$live, Hyprland rules=$use_hypr"
    exit 0
fi
mkdir -p "$dest" "$(dirname "$bin")"
if ! cmp -s target/release/reader "$bin"; then
    install -m 755 --backup=numbered target/release/reader "$bin"
fi
sha256sum "$bin" > "$dest/installed.sha256"
if [[ ! -e "$dest/config.toml" ]]; then install -m 644 integration/config.toml "$dest/config.toml"; fi
append_once(){
    if [[ ! -e "$1" ]]; then mkdir -p "$(dirname "$1")"; touch "$1"; fi
    if ! grep -Fqx "$2" "$1"; then
        if [[ -s "$1" ]]; then
            backup="$1.before-reader-$(date +%s)-$$"
            cp -p "$1" "$backup"
            echo "Saved $backup"
        fi
        printf '\n%s\n' "$2" >> "$1"
    fi
}
if $use_tmux; then
    if [[ ! -e "$dest/reader.tmux.conf" ]]; then install -m 644 integration/reader.tmux.conf "$dest/reader.tmux.conf"; fi
    append_once "$tmux_conf" "$tmux_line"
    if $live; then
        tmux source-file "$dest/reader.tmux.conf"
        tmux list-keys -T prefix v
    fi
    echo "In tmux, press your prefix then v."
fi
if $use_hypr; then
    if [[ ! -e "$dest/reader.hypr.conf" ]]; then install -m 644 integration/reader.hypr.conf "$dest/reader.hypr.conf"; fi
    append_once "$hypr_conf" "$hypr_line"
fi
echo "Installed $bin"
echo "Try: $bin README.md"
