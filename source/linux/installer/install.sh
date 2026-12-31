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
exec /usr/bin/python3 -B ./scripts/manage.py install "$@"
