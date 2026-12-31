# Relative to the Linux staging directory and the installed lib directory.
desktop_tools=(inkflow-panel inkflow-cli)
core_outputs=(libinkflow_core.so inkflow-dict inkflow-plugins)
caps=glibc-hwcaps/x86-64-v3
artifacts=(
    "${core_outputs[@]}" "$caps/libinkflow_core.so"
    libinkflow.so inkflow-lookup "${desktop_tools[@]}"
)
if [[ -x $(dirname "${BASH_SOURCE[0]}")/../../build/linux/stage/inkflow-ibus ]]; then
    artifacts+=(inkflow-ibus)
fi
