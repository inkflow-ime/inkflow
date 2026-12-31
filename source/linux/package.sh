#!/usr/bin/env bash
# Package only the application and its sources. Never include local settings or build caches.
set -euo pipefail
cd "$(dirname "$0")/../.."
version=$(/usr/bin/python3 -c 'import tomllib; print(tomllib.load(open("source/Cargo.toml", "rb"))["workspace"]["package"]["version"])')
name="InkFlow-$version-Ubuntu26.04-x86_64"
output=${INKFLOW_PACKAGE_DIR:-"$PWD/build/dist"}
mkdir -p "$output"
tmp=$(mktemp -d "$output/pack.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
dest="$tmp/$name"
mkdir "$dest"
source source/linux/artifacts.sh
cp --parents LICENSE NOTICE.md licenses/sherpa-deps.txt sdk/LICENSE README.md CONTRIBUTING.md evals/{*.md,*.py,cases.tsv,blind.tsv} build.sh source/linux/installer/{install,uninstall}.sh \
    app/shortcuts.conf source/linux/installer/manage.py \
    app/assets/inkflow.svg sdk/tsconfig.json docs/*.md docs/assets/*.png \
    sdk/ui/{README.md,eclipse.json,LICENSE} sdk/plugin/{README.md,examples/*.json,examples/LICENSE} sdk/{celadon,rescue}/LICENSE \
    source/linux/extension/{extension.js,placement.js,windows.js,bounds.js,metadata.json} \
    sdk/{README.md,native.json,shader.json,example.tsx.txt,graphics.ts,sdk.tsx,types.d.ts,celadon/index.tsx,celadon/manifest.json,rescue/index.tsx,rescue/manifest.json} \
    source/{Cargo.toml,Cargo.lock,README.md,build_paths.py,engine.py,voice_package.py,prepare.py,pins.json,themes.txt} source/windows/README.md source/linux/{README.md,artifacts.sh,cache.sh,kache.toml,build.sh,package.sh} \
    source/plugin-client/{Cargo.toml,client.h,src/*.rs} source/project-data/{Cargo.toml,src/*.rs} source/plugins/{Cargo.toml,project.rs,src/*.rs} source/voice/{Cargo.toml,bpe.vocab,build.rs,src/*.rs,recognizer.c,windows.cpp,README.md} \
    source/sound/{Cargo.toml,src/*.rs} source/desktop/{Cargo.toml,build.rs,src/routing.cpp,src/*.rs,src/registry.json,src/locale.json,src/bin/*.rs} \
    sdk/scheme/* sdk/editor/* source/lexicon/{Cargo.toml,src/*.rs} source/engine/{routing.h,probe.cpp,build.rs,prepare_lexicon.py,schemes.json,terms.txt,Cargo.toml,src/*.rs} source/services/{Cargo.toml,src/native.js,src/*.rs} source/core/{input.h,actions.h,Cargo.toml,src/*.rs,src/bin/*.rs} \
    source/linux/plugin/{Makefile,inkflow.cpp,health.h,lookup.cpp,review.h,shortcuts.h,applications.h,keymap.h} source/linux/ibus/{engine.cpp,keys.h} source/ui/{Cargo.toml,src/*.rs,examples/*.rs} source/rune-fonts/*.rs \
    source/bindings/{generate.py,spec/*,generated/*,tools/Cargo.toml,tools/Cargo.lock,tools/src/*.rs} \
    "$dest"
dest=$(realpath "$dest")
(cd build/linux && cp --parents "${artifacts[@]/#/lib/}" "$dest")
cp -r "$dest/source/linux/installer" "$dest/scripts"
cp -r "$dest/source/linux/extension" "$dest/extension"
cp licenses/GPL-3.txt "$dest/extension/COPYING"
# Keep the documented launch commands available in extracted packages.
for cmd in install uninstall; do
    # shellcheck disable=SC2016
    printf '%s\n' '#!/bin/sh' 'exec /bin/sh "$(dirname "$0")/scripts/'"$cmd"'.sh" "$@"' > "$dest/$cmd.sh"
    chmod 755 "$dest/$cmd.sh"
done
PYTHONPATH=source /usr/bin/python3 -B -c 'import sys; from pathlib import Path; from engine import copy_themes; copy_themes(Path(sys.argv[1]))' "$dest"
if python3 -c 'import json,sys; sys.exit(not json.load(open("source/engine/schemes.json"))["layouts"])'; then
test -s build/linux/resources/lexicon/licenses/rime-ice.tar.gz
test -s build/linux/resources/lexicon/licenses/opencc-1.1.9.tar.gz
python3 -B source/engine/prepare_lexicon.py --verify build/linux/resources/lexicon
(cd build/linux && cp --parents -r resources/lexicon "$dest/")
fi
mkdir -p "$dest/licenses"
cp -r licenses/{Fcitx5-copyright,IBus-copyright,renderer,rust-extra,GPL-3.txt,LGPL-2.1.txt,CC0-1.0.txt} "$dest/licenses/"
/usr/bin/python3 -B source/engine.py --notices "$dest/licenses/rust"
if [[ -n "$(find "$dest" -type l -print -quit)" ]]; then
    echo "Refusing to package symlinks" >&2
    exit 1
fi
(
    cd "$dest"
    find . -type f ! -path './SHA256SUMS' -print0 | LC_ALL=C sort -z | xargs -0 sha256sum > SHA256SUMS
    sha256sum --quiet --check SHA256SUMS
)
tar --owner=0 --group=0 --numeric-owner --sort=name -C "$tmp" -cf - "$name" | gzip -n -4 > "$tmp/$name.tar.gz"
mv "$tmp/$name.tar.gz" "$output/"
sha256sum "$output/$name.tar.gz"
