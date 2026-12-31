#include "../../bindings/generated/panel.h"
#include "panel.h"
#include <commctrl.h>
#include <windowsx.h>
#include <algorithm>
#include <cmath>
#include <cstring>

namespace {
constexpr unsigned frameBytes = PANEL_COMMIT_BYTES;
// Render transparent pixels at the DPI of the editor, without changing its
// process-wide awareness. Interpolate premultiplied components, including alpha.
bool upload(HWND hwnd, POINT at, SIZE size, const unsigned char *pixels, int w, int h) {
    const int body = size.cx;
    if (body < 1) return false;
    BITMAPINFO info{};
    auto &header = info.bmiHeader;
    header.biSize = sizeof(header);
    header.biWidth = size.cx;
    header.biHeight = -size.cy;
    header.biPlanes = 1;
    header.biBitCount = 32;
    header.biCompression = BI_RGB;
    auto dc = CreateCompatibleDC(nullptr);
    if (!dc)
        return false;
    void *bits{};
    auto image = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &bits, nullptr, 0);
    if (!image) {
        DeleteDC(dc);
        return false;
    }
    auto dst = static_cast<unsigned char *>(bits);
    if (body == w && size.cy == h) {
        for (int y = 0; y < h; ++y)
            std::memcpy(dst + y*size.cx*4, pixels + y*w*4, size_t(w)*4);
    } else {
        for (int y = 0; y < size.cy; ++y) {
            dst = static_cast<unsigned char *>(bits) + y*size.cx*4;
            int sy = std::max(0, int((2LL*y + 1)*h*128 / size.cy) - 128);
            int top = sy >> 8, bottom = std::min(top + 1, h - 1), dy = sy & 255;
            for (int x = 0; x < body; ++x) {
                int sx = std::max(0, int((2LL*x + 1)*w*128 / body) - 128);
                int left = sx >> 8, right = std::min(left + 1, w - 1), dx = sx & 255;
                for (int i = 0; i < 4; ++i) {
                    auto line = [&](int row) {
                        return pixels[(row*w + left)*4+i]*(256-dx) + pixels[(row*w + right)*4+i]*dx;
                    };
                    *dst++ = static_cast<unsigned char>((line(top)*(256-dy)+line(bottom)*dy+32768)>>16);
                }
            }
        }
    }
    auto old = SelectObject(dc, image);
    POINT origin{};
    BLENDFUNCTION blend{AC_SRC_OVER, 0, 255, AC_SRC_ALPHA};
    BOOL ok = UpdateLayeredWindow(hwnd, nullptr, &at, &size, dc, &origin, 0, &blend, ULW_ALPHA);
    SelectObject(dc, old);
    DeleteObject(image);
    DeleteDC(dc);
    return ok;
}
}

void Panel::hide() {
    displayed(Display::Hidden);
    renderer.close();
    feedback.clear();
    celebrating = false;
    reading.hide();
    fallback.hide();
    visible = pressed = 0;
    pressedIndex = -1;
    wheel = 0;
    page = {};
    pick = {};
    bands.clear();
    if (window) {
        KillTimer(window, 1);
        if (IsWindowVisible(window))
            NotifyWinEvent(EVENT_OBJECT_IME_HIDE, window, OBJID_CLIENT, CHILDID_SELF);
        DestroyWindow(window);
        window = nullptr;
    }
    owner = nullptr;
}

// The old candidate window becomes a click-through decoration. No script,
// engine request or candidate text survives into the animation.
void Panel::commit() {
    reading.hide();
    RECT bounds{};
    unsigned body = width;
    if (!window || !visible || visible != page.token || feedback.empty() ||
        body < 74 || height < PANEL_COMMIT_SIDE || !GetWindowRect(window, &bounds)) {
        hide();
        return;
    }
    LONG w = bounds.right - bounds.left, h = bounds.bottom - bounds.top;
    feedbackPos = {bounds.left + MulDiv(int(body) - 74, w, width), bounds.top};
    feedbackSize = {MulDiv(PANEL_COMMIT_SIDE, w, width), MulDiv(PANEL_COMMIT_SIDE, h, height)};
    KillTimer(window, 1);
    renderer.close();
    visible = pressed = 0;
    pick = {};
    page = {};
    bands.clear();
    celebrating = true;
    since = GetTickCount64();
    advanceFeedback();
}

void Panel::advanceFeedback() {
    auto index = (GetTickCount64() - since) / 65;
    if (index >= feedback.size() / frameBytes || GetForegroundWindow() != owner ||
        !upload(window, feedbackPos, feedbackSize, feedback.data() + index * frameBytes, PANEL_COMMIT_SIDE, PANEL_COMMIT_SIDE) ||
        !SetTimer(window, 1, 65, nullptr))
        hide();
}

void Panel::basic() {
    if (window && IsWindowVisible(window)) {
        ShowWindow(window, SW_HIDE);
        NotifyWinEvent(EVENT_OBJECT_IME_HIDE, window, OBJID_CLIENT, CHILDID_SELF);
    }
    visible = pressed = 0;
    bands.clear();
    reading.hide();
    fallback.show(owner, anchor, page);
    displayed(fallback.visible() ? Display::Native : Display::Hidden);
}

void Panel::show(HWND parent, RECT rect, const Frame &input, HMODULE library, Pick action) {
    if (!parent || (input.words.empty() && input.display.empty())) {
        hide();
        return;
    }
    auto target = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
    MONITORINFO info{};
    info.cbSize = sizeof(info);
    if (!GetMonitorInfoW(target, &info)) { hide(); return; }
    const auto scale = anchorDpi(parent, rect);
    bool sameSpace = target == screen && ownerDpi == scale && EqualRect(&work, &info.rcWork);
    if (sameSpace && parent == owner && visible && visible == input.token &&
        rect.top == anchor.top && rect.bottom == anchor.bottom &&
        std::abs(rect.left-anchor.left) <= 1 && std::abs(rect.right-anchor.right) <= 1) rect = anchor;
    if (input.native || (input.panelPreedit && input.words.empty())) {
        if (window) hide();
        fallback.show(parent, rect, input);
        displayed(fallback.visible() ? Display::Native : Display::Hidden);
        return;
    }
    if (celebrating || parent != owner || !window)
        hide();
    // Layout notifications often repeat while typing or scrolling. A move
    // within one DPI can reuse the uploaded surface and its hit regions.
    if (window && visible && visible == input.token && visible == page.token &&
        sameSpace) {
        pick = std::move(action);
        if (EqualRect(&anchor, &rect)) return;
        anchor = rect;
        pressed = 0;
        RECT bounds{};
        POINT pos{};
        if (GetWindowRect(window, &bounds) &&
            position({bounds.right - bounds.left, bounds.bottom - bounds.top}, pos) &&
            SetWindowPos(window, nullptr, pos.x, pos.y, 0, 0,
                         SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)) {
            if (GetWindowRect(window, &bounds)) reading.showReading(owner, bounds, input);
            return;
        }
        action = std::move(pick);
    }
    module = library;
    owner = parent;
    if (!sameSpace) {
        bands.clear();
        renderer.events.clear();
        pressed = 0;
        if (window && IsWindowVisible(window)) ShowWindow(window, SW_HIDE);
        reading.hide();
        screen = target;
        work = info.rcWork;
    }
    if (!EqualRect(&anchor, &rect) || !sameSpace ||
        visible == input.token) visible = 0;
    anchor = rect;
    pick = std::move(action);
    if (page.token != input.token) renderer.events.clear();
    page = input;
    page.commit.clear();
    pressed = 0;
    since = GetTickCount64();
    if (!window) {
        window = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            L"STATIC", L"", WS_POPUP | SS_NOTIFY, 0, 0, 0, 0, owner, nullptr,
            GetModuleHandleW(nullptr), nullptr);
        if (!window || !SetWindowSubclass(window, events, 1, reinterpret_cast<DWORD_PTR>(this))) {
            if (window)
                DestroyWindow(window);
            window = nullptr;
            basic();
            return;
        }
    }
    tick();
}

bool Panel::position(SIZE size, POINT &pos) const {
    MONITORINFO monitor{};
    monitor.cbSize = sizeof(monitor);
    if (!GetMonitorInfoW(MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST), &monitor))
        return false;
    const auto &r = monitor.rcWork;
    if (size.cx > r.right - r.left || size.cy > r.bottom - r.top)
        return false;
    LONG gap = MulDiv(3, ownerDpi ? int(ownerDpi) : 96, 96);
    LONG x = anchor.left - (centered ? size.cx / 2 : 0);
    LONG extra = page.panelPreedit ? MulDiv(40, ownerDpi, 96) : 0;
    LONG y = anchor.bottom + gap;
    if (y + size.cy + extra > r.bottom)
        y = anchor.top - gap - size.cy - extra;
    pos = {std::clamp(x, r.left, r.right - size.cx), std::clamp(y, r.top, r.bottom - size.cy)};
    return true;
}

bool Panel::draw() {
    const auto &data = renderer.output;
    if (data.size() < 12)
        return false;
    auto field = [&](size_t n) { return unsigned(data[n*2]) | (unsigned(data[n*2+1]) << 8); };
    unsigned w = field(0), h = field(1), count = field(5);
    const unsigned frames = field(4) >> 8;
    if (frames > PANEL_COMMIT_FRAMES || (field(4) & 255) > 1 ||
        !w || !h || w > PANEL_W || h > PANEL_H || field(2) > PANEL_MAX_FPS || field(3) > 1 ||
        count > PANEL_BANDS || data.size() != 12 + count*10 + w*h*4 + frames*frameBytes)
        return false;
    std::vector<Band> regions;
    regions.reserve(count);
    for (unsigned i = 6; i < 6 + count*5; i += 5) {
        Band area{field(i), field(i+1), field(i+2), field(i+3), field(i+4)};
        if (area.left >= area.right || area.right > w || area.top >= area.bottom ||
            area.bottom > h || (area.index >= page.words.size() && area.index != PANEL_REGION))
            return false;
        regions.push_back(area);
    }
    MONITORINFO monitor{};
    monitor.cbSize = sizeof(monitor);
    if (!GetMonitorInfoW(MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST), &monitor))
        return false;
    const auto &r = monitor.rcWork;
    LONG dpi = LONG(anchorDpi(owner, anchor));
    dpi = std::min({dpi, 480L, (r.right-r.left)*96/LONG(w), (r.bottom-r.top)*96/LONG(h)});
    SIZE size{MulDiv(w,dpi,96), MulDiv(h,dpi,96)};
    if (size.cx < 1 || size.cy < 1)
        return false;
    ownerDpi = UINT(anchorDpi(owner, anchor));
    centered = field(3) != 0;
    POINT pos{};
    if (!position(size, pos)) return false;
    if (!upload(window, pos, size, data.data()+12+count*10, int(w), int(h)))
        return false;
    feedback.assign(data.end() - frames * frameBytes, data.end());
    width = w;
    height = h;
    fps = field(2);
    bands = std::move(regions);
    bool newPage = visible != page.token;
    visible = page.token;
    fallback.hide();
    bool shown = IsWindowVisible(window);
    SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0,
                 SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    displayed(Display::Rune);
    if (newPage)
        reading.showReading(owner, {pos.x, pos.y, pos.x + size.cx, pos.y + size.cy}, page);
    NotifyWinEvent(shown ? EVENT_OBJECT_IME_CHANGE : EVENT_OBJECT_IME_SHOW,
                   window, OBJID_CLIENT, CHILDID_SELF);
    return true;
}

void Panel::tick() {
    // Requests are serialized. A new key replaces the queued page, never an
    // in-flight buffer. Only a reply for the current engine revision can paint.
    UINT delay = 10;
    try {
        auto result = renderer.poll(module, page);
        if ((result == RenderPipe::Ready || result == RenderPipe::Unchanged) &&
            renderer.token == page.token) {
            if (result == RenderPipe::Unchanged && visible == page.token)
                delay = 350;
            else if (draw()) {
                if (!renderer.command.empty() && pick) {
                    auto callback = pick;
                    auto command = std::move(renderer.command);
                    SetTimer(window, 1, 16, nullptr);
                    callback(visible, PANEL_REGION, std::move(command));
                    return;
                }
                delay = fps ? std::max(4u, 1000 / fps) : 350;
            }
            else
                result = RenderPipe::Failed;
        }
        if (result == RenderPipe::Failed) {
            renderer.close();
            basic();
            delay = 500;
        } else if (visible != page.token && GetTickCount64() - since >= 80) {
            basic();
        }
    } catch (...) {
        renderer.close();
        basic();
        delay = 500;
    }
    if (!renderer.events.empty()) delay = 1;
    if (window && !SetTimer(window, 1, delay, nullptr))
        basic();
}

int Panel::hit(POINT p) const {
    RECT rc{};
    if (!visible || visible != page.token || !GetClientRect(window, &rc) || !PtInRect(&rc,p))
        return -1;
    unsigned x = (2*p.x+1)*width/(2*rc.right), y = (2*p.y+1)*height/(2*rc.bottom);
    for (auto it = bands.rbegin(); it != bands.rend(); ++it)
        if (x >= it->left && x < it->right && y >= it->top && y < it->bottom)
            return int(it->index);
    return -1;
}

void Panel::pointer(unsigned kind, POINT pt, float dx, float dy) {
    RECT rc{};
    if (!visible || visible != page.token || !GetClientRect(window,&rc) || !rc.right || !rc.bottom)
        return;
    RenderPipe::Event event{kind, (pt.x+0.5f)*width/rc.right, (pt.y+0.5f)*height/rc.bottom, dx,dy};
    auto &queue = renderer.events;
    if (!kind && !queue.empty() && !queue.back().kind) queue.back() = event;
    else if (queue.size() < 64) queue.push_back(event);
    else { queue.clear(); queue.push_back({7,0,0,0,0}); }
    SetTimer(window,1,1,nullptr);
}

LRESULT CALLBACK Panel::events(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR ref) {
    auto &self = *reinterpret_cast<Panel *>(ref);
    POINT point{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
    switch (msg) {
    case WM_DPICHANGED:
    case WM_DISPLAYCHANGE:
        self.visible = self.pressed = 0;
        self.ownerDpi = 0;
        self.bands.clear();
        self.renderer.events.clear();
        if (!self.celebrating) SetTimer(hwnd, 1, 1, nullptr);
        return 0;
    case WM_NCDESTROY:
        RemoveWindowSubclass(hwnd, events, 1);
        self.window = nullptr;
        break;
    case WM_MOUSEACTIVATE:
        return MA_NOACTIVATE;
    case WM_NCHITTEST:
        ScreenToClient(hwnd, &point);
        return self.hit(point) < 0 ? HTTRANSPARENT : HTCLIENT;
    case WM_MOUSEMOVE: {
        TRACKMOUSEEVENT track{sizeof(TRACKMOUSEEVENT), TME_LEAVE, hwnd, 0};
        TrackMouseEvent(&track);
        self.pointer(0, point);
        return 0;
    }
    case WM_MOUSELEAVE: self.pointer(3,point); return 0;
    case WM_RBUTTONDOWN: self.pointer(5,point); return 0;
    case WM_RBUTTONUP: self.pointer(6,point); return 0;
    case WM_MBUTTONDOWN: self.pointer(8,point); return 0;
    case WM_MBUTTONUP: self.pointer(9,point); return 0;
    case WM_CANCELMODE:
    case WM_CAPTURECHANGED:
        if (self.pressed) self.pointer(7,point);
        self.pressed=0;
        break;
    case WM_MOUSEHWHEEL:
    case WM_MOUSEWHEEL: {
        ScreenToClient(hwnd, &point);
        if (self.hit(point) < 0 || !self.pick) break;
        if (self.hit(point)==PANEL_REGION) {
            const float amount=40.f*GET_WHEEL_DELTA_WPARAM(wp)/WHEEL_DELTA;
            self.pointer(4,point,msg==WM_MOUSEHWHEEL ? amount : 0,msg==WM_MOUSEWHEEL ? -amount : 0);
            return 0;
        }
        self.pressed = 0;
        int delta = GET_WHEEL_DELTA_WPARAM(wp);
        if (delta * self.wheel < 0) self.wheel = 0;
        self.wheel += delta;
        if (std::abs(self.wheel) >= WHEEL_DELTA) {
            bool prev = self.wheel > 0;
            self.wheel %= WHEEL_DELTA;
            if (prev ? self.page.hasPrev : self.page.hasNext) {
                auto callback = self.pick;
                callback(self.visible, prev ? Previous : Next, {});
            }
        }
        return 0;
    }
    case WM_LBUTTONDOWN:
        self.pressedIndex = self.hit(point);
        self.pressed = self.visible;
        if (self.pressedIndex >= 0 && self.pressedIndex < int(Previous)) {
            SetCapture(hwnd);
            self.pointer(1,point);
        }
        return 0;
    case WM_LBUTTONUP: {
        int row = self.hit(point);
        auto token = self.pressed;
        self.pressed = 0;
        if (GetCapture()==hwnd) ReleaseCapture();
        if (self.pressedIndex >= 0 && self.pressedIndex < int(Previous)) {
            self.pointer(token == self.visible && (self.pressedIndex == PANEL_REGION || row==self.pressedIndex) ? 2 : 7,point);
            return 0;
        }
        return 0;
    }
    case WM_TIMER:
        if (wp == 1) {
            if (self.celebrating) self.advanceFeedback();
            else self.tick();
            return 0;
        }
        break;
    }
    return DefSubclassProc(hwnd, msg, wp, lp);
}
