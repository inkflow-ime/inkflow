#!/usr/bin/env bash
# Build the release locally. No changes to the user's input methods or desktop.
set -euo pipefail
cd "$(dirname "$0")"
[[ "$(uname -sm)" == "Linux x86_64" ]] || { echo "InkFlow requires Linux x86_64." >&2; exit 1; }
bash source/linux/build.sh
source source/linux/artifacts.sh
for name in "${artifacts[@]}"; do
    install -D -m755 "build/linux/stage/$name" "build/linux/lib/$name"
done
if [[ ! -x build/linux/stage/inkflow-ibus ]]; then
    rm -f build/linux/lib/inkflow-ibus
fi
for dir in app themes sdk; do
    ln -sfnT "../../$dir" "build/linux/$dir"
done
bash source/linux/package.sh
