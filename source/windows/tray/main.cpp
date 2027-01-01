#include "../tsf/mode_icon.h"
#include "../ipc/status.h"
#include "../ipc/client.h"
#include "../tsf/preferences.h"
#include <shellapi.h>
#include <algorithm>
#include <string>

namespace {
using namespace status;
constexpr UINT iconMsg = WM_APP + 63;
constexpr UINT refresh = 1, dismiss = 2;
constexpr wchar_t runKey[] = L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";
constexpr wchar_t runName[] = L"InkFlow Preview";
const UINT taskbar = RegisterWindowMessageW(L"TaskbarCreated");
std::wstring root, exe;
HWND window{}, badge{};
HFONT font{};
HANDLE host{}, job{};
Client feedback;
uint64_t announcedSource{};
bool privateTarget{};

void releaseFocus() {
    RemovePropW(window, L"InkFlow.ApplicationThread");
    RemovePropW(window, L"InkFlow.Focus");
    RemovePropW(window, L"InkFlow.Tip");
    if (!feedback.source) return;
    Frame unused;
    if (!privateTarget) feedback.key(nullptr, INK_PIPE_BLUR, unused);
    privateTarget = false;
    feedback.reset();
    feedback.source = 0;
}

bool bindFocus(uint64_t source, bool privacy) {
    DWORD pid{};
    if (!source || GetWindowThreadProcessId(GetForegroundWindow(), &pid) != DWORD(source))
        return false;
    if (source == feedback.source && privacy == privateTarget) return true;
    releaseFocus();
    if (privacy) {
        privateTarget = true;
        feedback.source = source;
        return true;
    }
    HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!process) return false;
    wchar_t path[4096]{};
    DWORD length = ARRAYSIZE(path);
    BOOL ok = QueryFullProcessImageNameW(process, 0, path, &length);
    CloseHandle(process);
    if (!ok || GetWindowThreadProcessId(GetForegroundWindow(), nullptr) != DWORD(source))
        return false;
    feedback.source = source;
    Frame unused;
    if (feedback.key(nullptr, INK_PIPE_FOCUS, unused, 0, 0, Preferences::applicationId(path)))
        return true;
    feedback.source = 0;
    return false;
}

void dropped(bool disconnected = false) {
    auto key = disconnected ? L"InkFlow.Disconnected" : L"InkFlow.Dropped";
    SetPropW(window, key, HANDLE(ULONG_PTR(GetPropW(window, key)) + 1));
}
void notifyHost(unsigned code, unsigned count = 0) {
    Frame unused;
    if (!feedback.key(nullptr, code, unused, 0, count)) {
        dropped(true);
        feedback.source = 0;
    }
}
Mode mode = Idle;
NOTIFYICONDATAW icon{};
bool registered{};
ULONGLONG retryAt{};
unsigned failures{};
std::string uiLanguage;

const wchar_t *tr(const wchar_t *cn, const wchar_t *tw, const wchar_t *en) {
    return uiLanguage == "zh-CN" ? cn : uiLanguage == "zh-TW" ? tw : en;
}

std::wstring startupCommand() { return L"\"" + exe + L"\" --login"; }
bool startupEnabled() {
    wchar_t value[2048]{};
    DWORD len = sizeof(value);
    return RegGetValueW(HKEY_CURRENT_USER, runKey, runName, RRF_RT_REG_SZ, nullptr, value, &len)
               == ERROR_SUCCESS && !_wcsicmp(value, startupCommand().c_str());
}
bool startup(bool enable) {
    if (!enable)
        return !startupEnabled() || RegDeleteKeyValueW(HKEY_CURRENT_USER, runKey, runName) == ERROR_SUCCESS;
    DWORD size{};
    auto rc = RegGetValueW(HKEY_CURRENT_USER, runKey, runName, RRF_RT_ANY, nullptr, nullptr, &size);
    if (rc != ERROR_FILE_NOT_FOUND && !startupEnabled()) return false;
    auto command = startupCommand();
    return RegSetKeyValueW(HKEY_CURRENT_USER, runKey, runName, REG_SZ, command.c_str(),
                           DWORD((command.size()+1) * sizeof(wchar_t))) == ERROR_SUCCESS;
}

// Only control the processes we started. The job closes the host and its
// renderer even if Explorer ends the tray during sign-out.
HANDLE launch(const wchar_t *name, const wchar_t *args, bool supervised = false) {
    std::wstring path = root + name;
    auto command = L"\"" + path + L"\" " + args;
    STARTUPINFOW si{};
    si.cb = sizeof(si);
    PROCESS_INFORMATION pi{};
    if (!CreateProcessW(path.c_str(), command.data(), nullptr, nullptr, FALSE,
                        CREATE_NO_WINDOW | (supervised ? CREATE_SUSPENDED : 0),
                        nullptr, root.c_str(), &si, &pi))
        return nullptr;
    if (supervised && (!AssignProcessToJobObject(job, pi.hProcess) ||
                       ResumeThread(pi.hThread) == DWORD(-1))) {
        TerminateProcess(pi.hProcess, 1);
        CloseHandle(pi.hProcess);
        pi.hProcess = nullptr;
    }
    CloseHandle(pi.hThread);
    return pi.hProcess;
}

void stop() {
    releaseFocus();
    for (auto key : {L"InkFlow.Panel", L"InkFlow.Frame", L"InkFlow.Backend", L"InkFlow.Recovery",
                     L"InkFlow.Queue", L"InkFlow.Timeout"})
        RemovePropW(window, key);
    if (job) {
        CloseHandle(job);
        job = nullptr;
    }
    if (host) {
        WaitForSingleObject(host, 2000);
        CloseHandle(host);
        host = nullptr;
    }
}

void start() {
    job = CreateJobObjectW(nullptr, nullptr);
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if (job && SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits, sizeof(limits)))
        host = launch(L"InkFlow-Host.exe", L"", true);
    if (!host)
        stop();
    retryAt = GetTickCount64() + 2000;
}

const wchar_t *label(Mode value) {
    switch (value) {
    case Chinese: return tr(L"中文", L"中文", L"Chinese");
    case English: return tr(L"英文", L"英文", L"English");
    case PrivateChinese: return tr(L"中文 · 无痕", L"中文 · 無痕", L"Chinese · Private");
    case PrivateEnglish: return tr(L"英文 · 无痕", L"英文 · 無痕", L"English · Private");
    case Offline: return tr(L"输入服务未连接", L"輸入服務未連線", L"Service offline");
    default: return tr(L"待命", L"待命", L"Standby");
    }
}

void update(Mode next) {
    static std::string shownLanguage;
    if (registered && mode == next && shownLanguage == uiLanguage) return;
    shownLanguage = uiLanguage;
    mode = next;
    auto previous = icon.hIcon;
    icon.hIcon = glyph(mode);
    swprintf_s(icon.szTip, L"InkFlow · %ls", label(mode));
    registered = Shell_NotifyIconW(registered ? NIM_MODIFY : NIM_ADD, &icon) != FALSE;
    if (previous) DestroyIcon(previous);
}

void notify(const wchar_t *text) {
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    HWND foreground = GetForegroundWindow();
    if (!GetMonitorInfoW(MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST), &mi))
        return;
    UINT dpi = foreground ? GetDpiForWindow(foreground) : 96;
    auto px = [dpi](int i) { return MulDiv(i, dpi ? dpi : 96, 96); };
    int w = px(uiLanguage == "en" ? 260 : 196), h = px(46);
    SetWindowTextW(badge, text);
    auto face = CreateFontW(-px(17),0,0,0,FW_SEMIBOLD,FALSE,FALSE,FALSE,DEFAULT_CHARSET,0,0,
                            ANTIALIASED_QUALITY,0,L"Microsoft YaHei UI");
    SendMessageW(badge, WM_SETFONT, WPARAM(face), TRUE);
    if (font) DeleteObject(font);
    font = face;
    auto region = CreateRoundRectRgn(0,0,w+1,h+1,px(24),px(24));
    if (!SetWindowRgn(badge, region, TRUE)) DeleteObject(region);
    SetWindowPos(badge, HWND_TOPMOST, (mi.rcWork.left+mi.rcWork.right-w)/2,
                 mi.rcWork.bottom-px(100), w, h, SWP_SHOWWINDOW|SWP_NOACTIVATE);
    SetTimer(window, dismiss, 1050, nullptr);
}

void menu() {
    uiLanguage = Preferences().uiLanguage();
    enum { Login = 1, Restart, Quit };
    HMENU m = CreatePopupMenu();
    auto caption = std::wstring(L"InkFlow    ") + label(mode);
    AppendMenuW(m, MF_GRAYED, 0, caption.c_str());
    AppendMenuW(m, MF_SEPARATOR, 0, nullptr);
    AppendMenuW(m, startupEnabled() ? MF_CHECKED : 0, Login, tr(L"登录时自动启动", L"登入時自動啟動", L"Start at sign-in"));
    AppendMenuW(m, 0, Restart, tr(L"重启输入服务", L"重新啟動輸入服務", L"Restart input service"));
    AppendMenuW(m, MF_SEPARATOR, 0, nullptr);
    AppendMenuW(m, 0, Quit, tr(L"退出 InkFlow", L"結束 InkFlow", L"Quit InkFlow"));
    POINT p{};
    GetCursorPos(&p);
    SetForegroundWindow(window);
    int choice = TrackPopupMenu(m, TPM_RETURNCMD|TPM_NONOTIFY|TPM_RIGHTBUTTON,
                                p.x, p.y, 0, window, nullptr);
    PostMessageW(window, WM_NULL, 0, 0);
    DestroyMenu(m);
    switch (choice) {
    case Login:
        if (startup(!startupEnabled()))
            notify(startupEnabled() ? tr(L"已开启登录启动", L"已啟用登入時啟動", L"Start at sign-in enabled") : tr(L"已关闭登录启动", L"已停用登入時啟動", L"Start at sign-in disabled"));
        else notify(tr(L"无法修改登录启动", L"無法變更登入時啟動", L"Cannot change startup"));
        break;
    case Restart:
        stop(); failures = 0; start(); update(host ? Idle : Offline);
        notify(host ? tr(L"正在重启输入服务", L"正在重新啟動輸入服務", L"Restarting input service") : tr(L"重启失败", L"重新啟動失敗", L"Restart failed"));
        break;
    case Quit: PostMessageW(window, WM_CLOSE, 0, 0); break;
    }
}

LRESULT CALLBACK events(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == taskbar && taskbar) {
        registered = false;
        update(mode);
        return 0;
    }
    switch (msg) {
    case INK_SAMPLE_PANEL_PID: // host announces the lifetime of one panel process
    case INK_SAMPLE_RECOVERY:
    case INK_SAMPLE_QUEUE_FULL:
    case INK_SAMPLE_TIMEOUT:
        if (!host || GetProcessId(host) != wp) return 0;
        if (msg == INK_SAMPLE_PANEL_PID) {
            RemovePropW(hwnd, L"InkFlow.Backend");
            RemovePropW(hwnd, L"InkFlow.Frame");
            SetPropW(hwnd, L"InkFlow.Panel", HANDLE(ULONG_PTR(DWORD(lp))));
        } else if (msg == INK_SAMPLE_RECOVERY) {
            SetPropW(hwnd, L"InkFlow.Recovery", HANDLE(ULONG_PTR(DWORD(lp))));
        } else {
            auto key = msg == INK_SAMPLE_QUEUE_FULL ? L"InkFlow.Queue" : L"InkFlow.Timeout";
            SetPropW(hwnd, key, HANDLE(ULONG_PTR(GetPropW(hwnd, key)) + 1));
        }
        return 0;
    case INK_SAMPLE_FRAME:
        if (wp && wp == ULONG_PTR(GetPropW(hwnd, L"InkFlow.Panel")) && lp >= 1 && lp <= 3) {
            SetPropW(hwnd, L"InkFlow.Backend", HANDLE(lp));
            SetPropW(hwnd, L"InkFlow.Frame", HANDLE(ULONG_PTR(GetTickCount())));
        }
        return 0;
    case iconMsg:
        if (lp == WM_LBUTTONUP || lp == WM_RBUTTONUP || lp == WM_CONTEXTMENU)
            menu();
        return 0;
    case bindMessage:
        // The following mode message tells us whether a feedback connection
        // is permitted. Never bind a private field even for a heartbeat.
        announcedSource = 0;
        if (host && wp && DWORD(lp) &&
            GetWindowThreadProcessId(GetForegroundWindow(), nullptr) == DWORD(wp))
            announcedSource = (uint64_t(DWORD(lp)) << 32) | DWORD(wp);
        return 0;
    case sampleMessage:
    case commitMessage:
    case pressMessage:
    case message: {
        if (msg == message && host && wp && lp != Idle) {
            const auto source = announcedSource;
            if (wp != DWORD(source >> 32)) return 0;
            announcedSource = 0;
            const auto next = lp & ~(flash | sound);
            if (next >= Chinese && next <= PrivateEnglish) {
                const bool privacy = next == PrivateChinese || next == PrivateEnglish;
                if (!bindFocus(source, privacy)) return 0;
                const auto thread = HANDLE(ULONG_PTR(DWORD(source)));
                SetPropW(hwnd, L"InkFlow.Focus", thread);
                if (!privacy) SetPropW(hwnd, L"InkFlow.ApplicationThread", thread);
            }
        }
        if (privateTarget && (msg == pressMessage || msg == commitMessage)) return 0;
        if (!host || !wp || wp != DWORD(feedback.source >> 32) ||
            ((msg != message || lp != Idle) &&
             GetWindowThreadProcessId(GetForegroundWindow(), nullptr) != DWORD(feedback.source))) {
            dropped();
            return 0;
        }
        if (msg == sampleMessage) {
            SetPropW(hwnd, L"InkFlow.Tip", HANDLE(ULONG_PTR(DWORD(lp))));
            return 0;
        }
        if (msg == commitMessage) {
            if (lp <= 0 || lp > 65536 || (mode != Chinese && mode != English)) {
                dropped();
                return 0;
            }
            MSG next{};
            // Never skip a bind, blur or mode change while batching.
            while (PeekMessageW(&next, nullptr, 0, 0, PM_NOREMOVE) && next.hwnd == hwnd &&
                   next.message == msg && next.wParam == wp && next.lParam > 0 && next.lParam <= 65536-lp) {
                if (!PeekMessageW(&next, hwnd, msg, msg, PM_REMOVE)) break;
                lp += next.lParam;
                auto key = L"InkFlow.Merged";
                SetPropW(hwnd, key, HANDLE(ULONG_PTR(GetPropW(hwnd, key)) + 1));
            }
            notifyHost(INK_PIPE_COMMITTED, unsigned(lp));
            return 0;
        }
        if (msg == pressMessage) {
        if (lp < LPARAM(Press::Text) || lp > LPARAM(Press::Enter))
            return 0;
        // Keep the application thread out of the pipe round trip.
        const auto code = lp == LPARAM(Press::Enter) ? INK_PIPE_ENTER_PRESS :
                          lp == LPARAM(Press::Erase) ? INK_PIPE_DELETE_PRESS : INK_PIPE_TEXT_PRESS;
        notifyHost(code);
        return 0;
    }
        if (!host || (lp & ~(flash | sound)) < Idle || (lp & ~(flash | sound)) > PrivateEnglish) return 0;
        auto next = Mode(lp & ~(flash | sound));
        if (next == Idle) {
            releaseFocus();
        }
        update(next);
        if ((lp & flash) && next != Idle) notify(label(next));
        if ((lp & sound) && (next == Chinese || next == English)) {
            // Run IPC outside the application's TSF key handler.
            notifyHost(next == Chinese ? INK_PIPE_MODE_ZH : INK_PIPE_MODE_EN);
        }
        return 0;
    }
    case WM_TIMER:
        if (wp == dismiss) {
            ShowWindow(badge, SW_HIDE);
            KillTimer(hwnd, dismiss);
        } else if (wp == refresh) {
            if (host && WaitForSingleObject(host, 0) == WAIT_OBJECT_0) {
                if (GetTickCount64() > retryAt + 10000) failures = 0;
                ++failures;
                RemovePropW(hwnd, L"InkFlow.ApplicationThread");
                feedback.reset();
                privateTarget=false;
                feedback.source = 0;
                stop();
                update(Offline);
                if (failures == 1) notify(label(Offline));
            }
            if (!host && failures < 4 && GetTickCount64() >= retryAt) {
                start();
                if (!host) ++failures;
                update(host ? Idle : Offline);
            }
            if (feedback.source && GetWindowThreadProcessId(GetForegroundWindow(), nullptr) != DWORD(feedback.source)) {
                releaseFocus();
                if (host) update(Idle);
            }
            static Preferences preferences;
            uiLanguage = preferences.uiLanguage();
            update(mode);
        }
        return 0;
    case WM_CTLCOLORSTATIC:
        SetTextColor(HDC(wp), RGB(255,255,255));
        SetBkColor(HDC(wp), RGB(0,0,0));
        return LRESULT(GetStockObject(BLACK_BRUSH));
    case WM_ENDSESSION:
        if (!wp) break;
        [[fallthrough]];
    case WM_CLOSE:
        DestroyWindow(hwnd);
        return 0;
    case WM_DESTROY:
        Shell_NotifyIconW(NIM_DELETE, &icon);
        if (icon.hIcon) DestroyIcon(icon.hIcon);
        stop();
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

int quit() {
    HWND other = FindWindowW(trayClass, nullptr);
    if (!other) return 0;
    DWORD pid{};
    GetWindowThreadProcessId(other, &pid);
    HANDLE p = OpenProcess(SYNCHRONIZE|PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!p) return 1;
    wchar_t path[4096]{};
    DWORD n = ARRAYSIZE(path);
    bool ok = QueryFullProcessImageNameW(p, 0, path, &n) && !_wcsicmp(path, exe.c_str()) &&
              PostMessageW(other, WM_CLOSE, 0, 0) && WaitForSingleObject(p, 5000) == WAIT_OBJECT_0;
    CloseHandle(p);
    return ok ? 0 : 1;
}
}

int WINAPI wWinMain(HINSTANCE module, HINSTANCE, PWSTR args, int) {
    wchar_t path[4096]{};
    DWORD n = GetModuleFileNameW(nullptr, path, ARRAYSIZE(path));
    if (!n || n >= ARRAYSIZE(path)) return 1;
    exe = path;
    root = exe.substr(0, exe.find_last_of(L'\\')+1);
    if (!wcscmp(args, L"--quit")) return quit();
    if (!wcscmp(args, L"--startup-off")) return startup(false) ? 0 : 1;
    if (!wcscmp(args, L"--startup-on")) return startup(true) ? 0 : 1;
    uiLanguage = Preferences().uiLanguage();
    bool login = !wcscmp(args, L"--login");
    HANDLE mutex = CreateMutexW(nullptr, FALSE, L"Local\\" INK_TRAY_CLASS);
    if (!mutex) return 1;
    if (GetLastError() == ERROR_ALREADY_EXISTS) {
        CloseHandle(mutex);
        return 0;
    }
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    WNDCLASSW wc{};
    wc.hInstance = module;
    wc.lpfnWndProc = events;
    wc.lpszClassName = trayClass;
    if (!RegisterClassW(&wc)) return 1;
    window = CreateWindowExW(WS_EX_TOOLWINDOW, trayClass, L"InkFlow", WS_POPUP,
                             0,0,0,0,nullptr,nullptr,module,nullptr);
    if (!window) return 1;
    badge = CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_TOPMOST|WS_EX_NOACTIVATE|WS_EX_TRANSPARENT|WS_EX_LAYERED,
                            L"STATIC", L"", WS_POPUP|SS_CENTER|SS_CENTERIMAGE|SS_NOPREFIX,
                            0,0,0,0,window,nullptr,module,nullptr);
    if (!badge) return 1;
    SetLayeredWindowAttributes(badge, 0, 235, LWA_ALPHA);
    HANDLE init = launch(L"InkFlow-CLI.exe", L"--initialize");
    DWORD code{};
    bool ready = init && WaitForSingleObject(init, 15000) == WAIT_OBJECT_0 &&
                 GetExitCodeProcess(init, &code) && !code;
    if (init) CloseHandle(init);
    if (!ready) {
        if (!login) MessageBoxW(nullptr, tr(
            L"InkFlow 初始化失败。请保留个人资料，用匹配的版本导出方案和按键设置。",
            L"InkFlow 初始化失敗。請保留個人資料，用相符的版本匯出方案和按鍵設定。",
            L"InkFlow could not initialize. Keep your data and use the matching version to export projects and bindings."),
            L"InkFlow", MB_OK | MB_ICONERROR);
        return 1;
    }
    start();
    icon.cbSize = sizeof(icon);
    icon.hWnd = window;
    icon.uID = 1;
    icon.uFlags = NIF_ICON|NIF_TIP|NIF_MESSAGE;
    icon.uCallbackMessage = iconMsg;
    update(host ? Idle : Offline);
    if (!login) notify(host ? tr(L"InkFlow 已启动", L"InkFlow 已啟動", L"InkFlow started") : label(Offline));
    SetTimer(window, refresh, 1000, nullptr);
    MSG msg{};
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    if (font) DeleteObject(font);
    CloseHandle(mutex);
    return 0;
}
