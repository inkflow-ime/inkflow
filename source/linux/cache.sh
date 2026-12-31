#!/usr/bin/env bash
# Project-private cache. Never sweep a user-supplied global Cargo directory.
set -euo pipefail
source_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
tool_root="${XDG_DATA_HOME:-$HOME/.local/share}/inkflow-build"
export PATH="$tool_root/bin:$PATH"
export INKFLOW_BUILD_CACHE="${INKFLOW_BUILD_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/inkflow-build}"
cache=$INKFLOW_BUILD_CACHE
[[ $cache = /* && $cache != / ]] || { echo "INKFLOW_BUILD_CACHE 需要绝对路径" >&2; exit 2; }
(umask 077; mkdir -p "$cache")
[[ -O $cache && ! -L $cache ]] || { echo "请使用自己的独立构建目录" >&2; exit 2; }
target_limit=${INKFLOW_TARGET_LIMIT:-4GiB}
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$cache/target}"
if [[ $CARGO_TARGET_DIR != /* ]]; then
    CARGO_TARGET_DIR=$(realpath -m "$CARGO_TARGET_DIR")
fi
export KACHE_CACHE_DIR="$cache/kache" KACHE_SOCKET_PATH="$cache/kache.sock"
export KACHE_CONFIG="$source_dir/linux/kache.toml" KACHE_MAX_SIZE="${INKFLOW_KACHE_LIMIT:-1GiB}"
RUSTUP_TOOLCHAIN=$(/usr/bin/python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["rust"])' "$source_dir/pins.json")
export RUSTUP_TOOLCHAIN
if [[ ${INKFLOW_KACHE:-auto} != off && -z ${RUSTC_WRAPPER:-} ]]; then
    if command -v kache >/dev/null; then
        RUSTC_WRAPPER=$(command -v kache)
        export RUSTC_WRAPPER
    elif [[ ${INKFLOW_KACHE:-auto} == on ]]; then
        echo "请先运行 bash source/linux/cache.sh install" >&2
        exit 1
    fi
fi

inkflow_lock_cache() {
    exec 9>"$cache/build.lock"
    flock 9
}
inkflow_prepare() {
    if [[ ${INKFLOW_LOCAL_SOURCES:-0} == 1 ]]; then
        [[ -f "$source_dir/rune/Cargo.toml" && -f "$source_dir/psychoscript/rust/crates/psychoscript/Cargo.toml" ]] || return 1
        return
    fi
    /usr/bin/python3 -B "$source_dir/prepare.py"
}
inkflow_sweep() {
    # A dry run and a real sweep resolve the same workspace and target directory.
    if [[ ! $target_limit =~ ^[1-9][0-9]*(MiB|GiB)$ ]]; then
        echo "INKFLOW_TARGET_LIMIT 请使用整数 MiB 或 GiB" >&2
        return 1
    fi
    if [[ $CARGO_TARGET_DIR != "$cache/target" || -L $CARGO_TARGET_DIR || ! -f $CARGO_TARGET_DIR/CACHEDIR.TAG ]]; then
        echo "跳过非托管或尚未生成的 target" >&2
        return 0
    fi
    command -v cargo-sweep >/dev/null || { echo "未安装 cargo-sweep，跳过回收" >&2; return 0; }
    local actual
    actual=$(cargo metadata --manifest-path "$source_dir/Cargo.toml" --locked --offline --no-deps --format-version 1 | /usr/bin/python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])') || return 1
    [[ $actual == "$cache/target" ]] || { echo "Cargo 目录不匹配，跳过回收" >&2; return 1; }
    cargo sweep "$@" --maxsize "$target_limit" "$source_dir"
}
inkflow_tools_install() (
    set -e
    [[ $(uname -sm) == "Linux x86_64" ]]
    mkdir -p "$tool_root/bin"
    tmp=$(mktemp -d)
    trap 'rm -r -- "$tmp"' EXIT
    cd "$tmp"
    curl -fsSL --retry 2 -o kache.tar.gz https://github.com/kunobi-ninja/kache/releases/download/v2.6.0/kache-x86_64-unknown-linux-musl.tar.gz
    echo '8777f1ed84f04a5951e1d556599e5ab5fbd25ce7f547e324a9392b7c82db958f  kache.tar.gz' | sha256sum -c -
    tar xzf kache.tar.gz kache kache-engine
    install -m755 kache kache-engine "$tool_root/bin/"
    unset RUSTC_WRAPPER CARGO_TARGET_DIR
    cargo install --locked --root "$tool_root" --version 0.8.0 cargo-sweep
)
if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
    case ${1:-status} in
        install) inkflow_lock_cache; inkflow_tools_install ;;
        status)
            # Count hardlinks only once across Cargo and Kache.
            paths=()
            for path in "$CARGO_TARGET_DIR" "$KACHE_CACHE_DIR"; do
                if [[ -d $path ]]; then paths+=("$path"); fi
            done
            if (( ${#paths[@]} )); then du -sch "${paths[@]}"; fi
            echo "含依赖源码、词库归档的缓存总量"
            du -sh "$cache"
            if command -v kache >/dev/null; then kache stats; fi
            ;;
        plan|prune)
            inkflow_lock_cache
            if [[ $1 == plan ]]; then
                inkflow_sweep --dry-run
            else
                inkflow_sweep
                if command -v kache >/dev/null; then kache gc; fi
            fi
            ;;
        *) echo "usage: bash source/linux/cache.sh [install|status|plan|prune]" >&2;exit 2 ;;
    esac
fi
