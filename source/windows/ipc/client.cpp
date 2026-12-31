#include "client.h"
#include "reply.h"
#include "../../core/input.h"
#include <cstring>
#include <cwchar>

std::wstring installationRoot(HMODULE module) {
    wchar_t path[4096]{};
    DWORD n = GetModuleFileNameW(module, path, ARRAYSIZE(path));
    if (!n || n >= ARRAYSIZE(path)) return {};
    std::wstring base(path, n);
    base.resize(base.find_last_of(L'\\') + 1);
#ifndef _WIN64
    if (base.size() < 5 || _wcsicmp(base.c_str()+base.size()-5, L"\\x86\\")) return {};
    base.resize(base.size()-4);
#endif
    return base;
}

namespace {
// The TSF DLL and its server must be installed together. Verify before sending input.
bool sameInstallation(HMODULE module, HANDLE pipe, bool panel) {
    ULONG pid{};
    if (!GetNamedPipeServerProcessId(pipe, &pid))
        return false;
    HANDLE server = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!server)
        return false;
    wchar_t path[4096];
    DWORD length = ARRAYSIZE(path);
    BOOL ok = QueryFullProcessImageNameW(server, 0, path, &length);
    CloseHandle(server);
    const auto base = installationRoot(module);
    if (!ok || base.empty()) return false;
    return !_wcsicmp((base + (panel ? L"InkFlow-Panel.exe" : L"InkFlow-Host.exe")).c_str(), path);
}

bool decode(const unsigned char *p, size_t size, Frame &out) {
    static_assert(sizeof(wchar_t) == 2);
    if (size < 62) return false;
    uint32_t length{};
    std::memcpy(&out.generation,p,4);
    std::memcpy(&length,p+4,4);
    if (length>size-62) return false;
    out.routing.assign(reinterpret_cast<const char*>(p+8),length);
    if (out.routing.find('\0')!=std::string::npos) return false;
    p+=length+8;
    size-=length+8;
    if (size < 54 || size % 2)
        return false;
    auto end = p + size;
    auto read = [&] {
        uint16_t value;
        std::memcpy(&value, p, 2);
        p += 2;
        return value;
    };
    auto text = [&](std::wstring &dest) {
        if (end - p < 2)
            return false;
        auto units = read();
        if (end - p < 2 * units)
            return false;
        dest.resize(units);
        std::memcpy(dest.data(), p, 2 * units);
        p += 2 * units;
        return dest.find(L'\0') == std::wstring::npos;
    };
    std::memcpy(&out.token, p, 8);
    p += 8;
    std::memcpy(&out.receipt,p,8);
    p += 8;
    std::memcpy(out.continuation,p,16);
    p += 16;
    const auto flags = read();
    out.resuming = (flags & INK_PIPE_RESUMING) != 0;
    out.pending = (flags & INK_PIPE_PENDING) != 0;
    out.composing = (flags & INK_PIPE_COMPOSING) != 0;
    out.handled = (flags & INK_PIPE_HANDLED) != 0;
    out.trailing = read();
    out.hasNext = (flags & INK_PIPE_HAS_NEXT) != 0;
    out.tool = (flags & INK_PIPE_TOOL) != 0;
    out.url = (flags & INK_PIPE_URL) != 0;
    out.caret = read();
    out.anchor = read();
    out.buttons = read();
    if (out.buttons > PANEL_MAX_SHORTCUTS || !text(out.status)) return false;
    out.actions = flags >> INK_PIPE_ACTION_SHIFT;
    auto boundary = [&](size_t i) {
        return i <= out.display.size() && (i == out.display.size() ||
               out.display[i] < 0xdc00 || out.display[i] > 0xdfff);
    };
    if ((out.actions & ~(INK_CAN_REMOVE | INK_CAN_EDGE)) || !text(out.display) || !boundary(out.caret) || !boundary(out.anchor) ||
        !text(out.commit) || out.trailing > out.commit.size() || end - p < 10)
        return false;
    out.visual.assign(p, end);
    out.selected = read();
    auto count = read();
    uint32_t number;
    std::memcpy(&number, p, sizeof(number));
    p += sizeof(number);
    if (!number) return false;
    out.hasPrev = number > 1;
    std::wstring details;
    if (count > PANEL_MAX_CANDIDATES || (count && out.selected >= count) || !text(details))
        return false;
    out.words.resize(count);
    out.annotations.resize(count);
    for (unsigned i = 0; i < count; ++i)
        if (!text(out.words[i]) || !text(out.annotations[i]))
            return false;
    return p == end;
}
}

void Client::reset() {
    if (routeWord) {
        UnmapViewOfFile(const_cast<const LONG*>(routeWord));
        routeWord=nullptr;
    }
    if (pipe != INVALID_HANDLE_VALUE)
        CloseHandle(pipe);
    pipe = INVALID_HANDLE_VALUE;
}

HANDLE openPipe(HMODULE module, bool panel) {
    DWORD session{};
    if (!ProcessIdToSessionId(GetCurrentProcessId(), &session))
        return INVALID_HANDLE_VALUE;
    auto name = (panel ? LR"(\\.\pipe\)" INK_PANEL_NAME : LR"(\\.\pipe\)" INK_PIPE_NAME) +
                std::to_wstring(session);
    for (int retry = 0; retry < 2; ++retry) {
        HANDLE pipe = CreateFileW(name.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr,
                                  OPEN_EXISTING, FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT |
                                  SECURITY_IDENTIFICATION, nullptr);
        if (pipe != INVALID_HANDLE_VALUE) {
            if (sameInstallation(module, pipe, panel))
                return pipe;
            CloseHandle(pipe);
            break;
        }
        if (panel || GetLastError() != ERROR_PIPE_BUSY || !WaitNamedPipeW(name.c_str(), 15))
            break;
    }
    return INVALID_HANDLE_VALUE;
}

// There is only one outstanding operation on a connection. Drain cancelled I/O
// before reusing the stack buffer, even when completion raced the timeout.
DWORD Client::transfer(bool writing, void *data, DWORD bytes, ULONGLONG deadline) {
    OVERLAPPED op{};
    DWORD n{};
    BOOL done = writing ? WriteFile(pipe, data, bytes, &n, &op) : ReadFile(pipe, data, bytes, &n, &op);
    if (!done) {
        if (GetLastError() != ERROR_IO_PENDING)
            return 0;
        auto now = GetTickCount64();
        if (now >= deadline || WaitForSingleObject(pipe, DWORD(deadline - now)) != WAIT_OBJECT_0) {
            CancelIoEx(pipe, &op);
            GetOverlappedResult(pipe, &op, &n, TRUE);
            return 0;
        }
        if (!GetOverlappedResult(pipe, &op, &n, FALSE))
            return 0;
    }
    return n <= bytes ? n : 0;
}

HANDLE Client::serverProcess() const {
    ULONG pid{};
    return GetNamedPipeServerProcessId(pipe, &pid) ? OpenProcess(SYNCHRONIZE, FALSE, pid) : nullptr;
}

bool Client::key(HMODULE module, uint32_t key, Frame &frame, uint64_t token, uint32_t row,
                 std::string_view app, std::string_view command, uint32_t physical, std::string_view before) {
    // A click must never start a new input session.
    if (pipe == INVALID_HANDLE_VALUE && (token || key == INK_PIPE_EDIT_CONTROL))
        return false;
    // Bind once per connection. Keyboard, feedback and plugin streams have
    // disjoint request sets. Only a keyboard stream owns an input session.
    if (!source) return false;
    const bool feedback = module == nullptr;
    const bool plugin = key == INK_PIPE_PLUGIN_OFFERS || key == INK_PIPE_PLUGIN_COMMAND ||
                        key == INK_PIPE_EDIT_ATTACH || key == INK_PIPE_EDIT_CONTROL;
    const bool attach = key == INK_PIPE_EDIT_ATTACH;
    if (plugin && (feedback || privateMode || ((token != 0) != attach) ||
                   (command.empty() != (key == INK_PIPE_PLUGIN_OFFERS || attach)) ||
                   command.size() > 512)) return false;
    if (command.size() > PANEL_COMMAND_BYTES) return false;
    if (!before.empty() && (feedback || plugin || privateMode || token || row ||
                            !command.empty() || before.size() > 1024)) return false;
    if (!command.empty()) row = uint32_t(command.size());
    unsigned char message[14 + 128 + INK_REQUEST_BYTES + PANEL_COMMAND_BYTES];
    DWORD start = 0;
    if (pipe == INVALID_HANDLE_VALUE) {
        pipe = openPipe(module, false);
        if (app.size() > 128) app = {};
        std::memcpy(message, INK_CONTEXT, 4);
        message[4] = static_cast<unsigned char>(app.size());
        message[5] = plugin ? INK_ROLE_PLUGIN : feedback ? INK_ROLE_FEEDBACK : INK_ROLE_INPUT;
        std::memcpy(message + 6, &source, sizeof source);
        if (!app.empty()) std::memcpy(message + 14, app.data(), app.size());
        start = 14 + message[4];
    }
    if (pipe == INVALID_HANDLE_VALUE)
        return false;
    if (!plugin && !feedback && !routeWord) {
        ULONG pid{};
        if (GetNamedPipeServerProcessId(pipe,&pid)) {
            auto name=L"Local\\InkFlowRoutes-"+std::to_wstring(pid);
            HANDLE mapping=OpenFileMappingW(FILE_MAP_READ,FALSE,name.c_str());
            if (mapping) {
                routeWord=static_cast<const LONG*>(MapViewOfFile(mapping,FILE_MAP_READ,0,0,4));
                CloseHandle(mapping);
            }
        }
    }
    uint32_t prefix[] = {0, key, uint32_t(token), uint32_t(token >> 32), row};
    static_assert(sizeof(prefix) + 7 == INK_REQUEST_BYTES);
    const auto beforeBytes = uint16_t(before.size());
    std::memcpy(message + start + sizeof(prefix) + 5, &beforeBytes, 2);
    std::memcpy(message + start + sizeof(prefix) + 1, &physical, 4);
    std::memcpy(prefix, INK_REPLY, 4);
    std::memcpy(message + start, prefix, sizeof(prefix));
    message[start + sizeof(prefix)] = (feedback || plugin) ? 0 : (privateMode ? 1 : 0) | (shift ? 2 : 0) | (paired ? 4 : 0);
    auto deadline = GetTickCount64() + 200;
    auto payload = before.empty() ? command : before;
    if (!payload.empty()) std::memcpy(message + start + INK_REQUEST_BYTES, payload.data(), payload.size());
    DWORD size = start + INK_REQUEST_BYTES + DWORD(payload.size());
    for (DWORD sent = 0; sent < size;) {
        auto n = transfer(true, message + sent, size - sent, deadline);
        if (!n) {
            reset();
            return false;
        }
        sent += n;
    }
    auto read = [&](unsigned char *data, DWORD size) {
        return transfer(false, data, size, deadline);
    };
    auto consume = [&](const unsigned char *data, uint32_t size) {
        if (plugin) {
            if (!size || data[0] > 1) return false;
            if (data[0] && (key == INK_PIPE_PLUGIN_OFFERS ||
                (key == INK_PIPE_EDIT_CONTROL && command == "V" && size == 65) ||
                (key == INK_PIPE_EDIT_CONTROL && command == "P" && size <= 4 * 8192 + 7 + 64)))
                frame.update.assign(reinterpret_cast<const char *>(data + 1), size - 1);
            else if (size != 1) return false;
            frame.handled = data[0] != 0;
            return true;
        }
        if (!size && (token || feedback)) {
            frame = {}; // stale click or mode notification
            return true;
        }
        return size && decode(data, size, frame);
    };
    if (inkflow::readReply(read, consume))
        return true;
    reset();
    return false;
}
