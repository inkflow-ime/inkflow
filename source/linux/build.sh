#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
# shellcheck source=source/linux/cache.sh
source ./cache.sh
source ./artifacts.sh
mode=${1:-both}
case "$mode" in
  plugin|ui|voice|both) ;;
  *) echo 'build.sh [plugin|ui|voice|both]' >&2; exit 2 ;;
esac
inkflow_lock_cache
inkflow_prepare
if [[ $mode == both ]]; then
    /usr/bin/python3 -B ../engine.py
fi
stage=../../build/linux/stage
mkdir -p "$stage"
staged=$(mktemp -d "$stage/staged.XXXXXXXX")
trap 'rm -rf -- "$staged"' EXIT
# Keep timestamps stable for the native link step, even when Cargo was already fresh.
inkflow_stage() {
    local from=$1 name=$2
    if [[ $name == *.so || $name == inkflow-dict ]]; then
        strip -o "$staged/output" "$from"
    else
        cp "$from" "$staged/output"
    fi
    if ! cmp -s "$staged/output" "$stage/$name"; then
        chmod 755 "$staged/output"
        mv "$staged/output" "$stage/$name"
    fi
}
cargo_build=(cargo build --locked -j "${INKFLOW_JOBS:-6}")
if [[ $mode == voice ]]; then
    (cd .. && /usr/bin/python3 -B -c 'import engine; engine.prepare_voice("linux")')
    "${cargo_build[@]}" -p inkflow-voice --release
    python3 -B ../voice_package.py linux "$CARGO_TARGET_DIR/release"
    exit
fi
if [[ $mode != ui ]]; then
    "${cargo_build[@]}" -p inkflow-core -p inkflow-plugins --release
    for name in "${core_outputs[@]}"; do
        inkflow_stage "$CARGO_TARGET_DIR/release/${name##*/}" "$name"
    done
    # glibc selects this build only on compatible CPUs. Keep host tools portable.
    mkdir -p "$stage/$caps"
    RUSTFLAGS="-Ctarget-cpu=x86-64-v3" "${cargo_build[@]}" -p inkflow-core \
        --target x86_64-unknown-linux-gnu --lib --release
    inkflow_stage "$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/release/libinkflow_core.so" "$caps/libinkflow_core.so"
    make --no-print-directory -f plugin/Makefile
fi
if [[ $mode != plugin ]]; then
    "${cargo_build[@]}" --profile desktop -p inkflow-panel
    "${cargo_build[@]}" --profile desktop -p inkflow-desktop
    for name in "${desktop_tools[@]}"; do
        inkflow_stage "$CARGO_TARGET_DIR/desktop/$name" "$name"
    done
fi
if [[ ${INKFLOW_SWEEP:-auto} != off && $CARGO_TARGET_DIR == "$cache/target" ]]; then
    inkflow_sweep || echo "缓存维护失败，请检查 bash source/linux/cache.sh plan" >&2
fi
