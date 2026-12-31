#pragma once
#include <windows.h>
#include <cstdint>
#include "../../bindings/generated/pipe.h"

// One desktop-local, asynchronous notification. No pointers, keys or strings
// cross the process boundary. Only the foreground thread can set a mode.
namespace status {
inline constexpr wchar_t trayClass[] = INK_TRAY_CLASS;
inline constexpr UINT message = WM_APP + 62;
inline constexpr UINT pressMessage = WM_APP + 64;
enum class Press : LPARAM { Text, Erase, Enter };
inline constexpr UINT bindMessage = WM_APP + 65, commitMessage = WM_APP + 66, sampleMessage = WM_APP + 67;
enum Mode : unsigned { Idle, Chinese, English, PrivateChinese, PrivateEnglish, Offline };
inline constexpr LPARAM flash = 0x100, sound = 0x200;
inline uint64_t newSource() {
    LARGE_INTEGER ticks{};
    QueryPerformanceCounter(&ticks);
    return (uint64_t(ticks.LowPart | 1) << 32) | GetCurrentThreadId();
}
inline void post(uint64_t source, UINT type, DWORD data) {
    if (!source) return;
    if (HWND tray = FindWindowW(trayClass, nullptr)) {
        // Both parameters survive WOW64. Rebind on a heartbeat after a tray restart.
        if (type == message && data != Idle)
            PostMessageW(tray, bindMessage, DWORD(source), DWORD(source >> 32));
        PostMessageW(tray, type, DWORD(source >> 32), data);
    }
}
inline void press(uint64_t source, Press kind) { post(source, pressMessage, DWORD(kind)); }
inline void publish(uint64_t source, Mode mode, bool show = false, bool play = false) {
    post(source, message, mode | (show ? flash : 0) | (play ? sound : 0));
}
}
