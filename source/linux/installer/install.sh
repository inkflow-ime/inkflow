#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
error() {
    case "${LANGUAGE:-${LC_ALL:-${LC_MESSAGES:-${LANG:-}}}}" in
        zh_TW*|zh_HK*|zh_MO*|zh_Hant*|zh-TW*|zh-HK*|zh-MO*|zh-Hant*) echo "$2" >&2 ;;
        zh*) echo "$1" >&2 ;;
        *) echo "$3" >&2 ;;
    esac
    exit 1
}
if [ ! -f SHA256SUMS ]; then
    error "请先执行 bash build.sh，再从 build/ 目录中解压 InkFlow 安装包并运行安装脚本。" \
          "請先執行 bash build.sh，再解壓縮 build/ 目錄中的 InkFlow 安裝包並執行安裝指令碼。" \
          "Run bash build.sh, extract the InkFlow package from build/ and run the installer there."
fi
sha256sum --check --quiet SHA256SUMS || error "安装包文件校验失败，请重新解压完整安装包。" \
    "安裝包驗證失敗，請重新解壓縮完整安裝包。" "Checksum mismatch. Extract the entire package again."
if [ "$(id -u)" = 0 ]; then echo 'Run the installer as your desktop user.' >&2; exit 2; fi
# Package installation is a distinct, explicitly authorized foreground operation.
case " $* " in
    *" --auto "*) ;;
    *)
        missing=
        for pkg in python3 python3-gi libxkbcommon0 libasound2t64 bubblewrap util-linux; do
            if ! dpkg-query -W -f='${Status}' "$pkg" 2>/dev/null | grep -q 'install ok installed'; then
                missing="$missing $pkg"
            fi
        done
        case " $* " in
            *" --ibus "*) command -v ibus-daemon >/dev/null || missing="$missing ibus ibus-gtk4" ;;
            *) if [ ! -e "${XDG_DATA_HOME:-$HOME/.local/share}/inkflow/ibus/inkflow.xml" ]; then
                   command -v fcitx5-remote >/dev/null || missing="$missing fcitx5 fcitx5-config-qt fcitx5-frontend-gtk4"
               fi ;;
        esac
        if [ -n "$missing" ]; then
            echo "Missing dependencies. Run sudo apt-get install$missing" >&2
            if [ ! -t 0 ]; then exit 2; fi
            printf 'Install these packages now? [y/N] ' >&2
            read -r consent
            [ "$consent" = y ] || exit 2
            # shellcheck disable=SC2086
            sudo /usr/bin/apt-get install $missing
        fi ;;
esac
if ! /usr/bin/python3 -I -c 'import gi,tomllib' 2>/dev/null; then
    echo 'Install python3 and python3-gi, then repeat the installation.' >&2
    exit 2
fi
exec /usr/bin/python3 -I -B ./scripts/manage.py install "$@"
