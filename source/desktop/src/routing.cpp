#include "../../engine/routing.h"

// A synthetic field needs no window or keyboard state. The caller supplies
// the memory value for one application, never an operating system handle.
struct ProbeMemory {
    unsigned value;
    bool preferred(const ModeRule &rule, const std::string &) const {
        return value ? value == 2 : rule.passthrough;
    }
};
extern "C" unsigned inkflow_mode(const char *policy, unsigned field, unsigned memory,
                                  bool smart, bool remember, bool direct) {
    const auto choice = chooseMode("probe", static_cast<InputField>(field), policy,
                                   smart, remember, direct, ProbeMemory{memory});
    return unsigned(choice.passthrough) | (unsigned(choice.remember) << 1);
}

#ifdef _WIN32
#include "../../core/application.h"
#include <windows.h>

// Only sample a thread that the tray has bound to a non-private TSF source.
extern "C" unsigned inkflow_application(HWND tray, char *output) {
    auto current = [tray](DWORD *pid) {
        DWORD tid = GetWindowThreadProcessId(GetForegroundWindow(), pid);
        return tid && tid == ULONG_PTR(GetPropW(tray, L"InkFlow.ApplicationThread"));
    };
    DWORD pid{}, again{};
    if (!tray || !current(&pid)) return 0;
    HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!process) return 0;
    wchar_t path[4096]{};
    DWORD size = ARRAYSIZE(path);
    BOOL ok = QueryFullProcessImageNameW(process, 0, path, &size);
    CloseHandle(process);
    if (!ok || !current(&again) || again != pid) return 0;
    std::wstring_view name(path, size);
    name.remove_prefix(name.find_last_of(L'\\') + 1);
    char utf8[132];
    int n = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, name.data(), int(name.size()),
                                utf8, sizeof(utf8), nullptr, nullptr);
    auto id = applicationId(std::string_view(utf8, n));
    std::copy(id.begin(), id.end(), output);
    return unsigned(id.size());
}
#endif
