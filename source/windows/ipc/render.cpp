#include "../../bindings/generated/panel.h"
#include "render.h"
#include <cstring>

void RenderPipe::close() {
    if (pipe != INVALID_HANDLE_VALUE) {
        if (waiting) {
            DWORD ignored{};
            CancelIoEx(pipe, &op);
            GetOverlappedResult(pipe, &op, &ignored, TRUE);
        }
        CloseHandle(pipe);
    }
    pipe = INVALID_HANDLE_VALUE;
    waiting = false;
    offset = 0;
    stage = Idle;
    events.clear();
    command.clear();
    request.clear();
    output.clear();
}

RenderPipe::Result RenderPipe::poll(HMODULE module, const Frame &page) {
    if (stage == Idle) {
        if (pipe == INVALID_HANDLE_VALUE)
            pipe = openPipe(module, true);
        if (pipe == INVALID_HANDLE_VALUE || page.visual.empty() || page.visual.size() > INK_MAX_BYTES)
            return Failed;
        token = page.token;
        stage = Write;
        static_assert(sizeof(Event) == 20);
        Event event{10,0,0,0,0};
        if (!events.empty()) {
            event = events.front();
            events.pop_front();
        }
        command.clear();
        length = DWORD(page.visual.size() + sizeof(token) + sizeof(event));
        request.resize(4 + length);
        std::memcpy(request.data(), &length, 4);
        std::memcpy(request.data() + 4, &token, sizeof(token));
        std::memcpy(request.data() + 12, &event, sizeof(event));
        std::memcpy(request.data() + 32, page.visual.data(), page.visual.size());
        deadline = GetTickCount64() + 1500;
    }
    if (GetTickCount64() >= deadline)
        return Failed;

    while (stage != Idle) {
        DWORD done{};
        auto data = stage == Header ? reinterpret_cast<unsigned char *>(&length) :
                    stage == Pixels ? output.data() : request.data();
        DWORD total = stage == Header ? 4 : stage == Pixels ? length : DWORD(request.size());
        if (waiting) {
            if (!GetOverlappedResult(pipe, &op, &done, FALSE))
                return GetLastError() == ERROR_IO_INCOMPLETE ? Pending : Failed;
            waiting = false;
        } else {
            op = {};
            BOOL ok = stage == Write ?
                WriteFile(pipe, data + offset, total - offset, &done, &op) :
                ReadFile(pipe, data + offset, total - offset, &done, &op);
            if (!ok) {
                waiting = GetLastError() == ERROR_IO_PENDING;
                return waiting ? Pending : Failed;
            }
        }
        if (!done || done > total - offset)
            return Failed;
        offset += done;
        if (offset < total)
            continue;
        offset = 0;
        if (stage == Write) {
            stage = Header;
        } else if (stage == Header) {
            if (!length && !output.empty()) {
                stage = Idle;
                return Unchanged;
            }
            if (length < 14 || length > 14 + PANEL_COMMAND_BYTES + PANEL_BANDS * 10 + PANEL_W * PANEL_H * 4)
                return Failed;
            output.resize(length);
            stage = Pixels;
        } else {
            stage = Idle;
        }
    }
    size_t n = output[0] | (unsigned(output[1]) << 8);
    if (n > PANEL_COMMAND_BYTES || n + 14 > output.size()) return Failed;
    command.assign(reinterpret_cast<const char *>(output.data()+2), n);
    output.erase(output.begin(), output.begin()+2+n);
    return Ready;
}
