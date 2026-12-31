#include "panel.h"
#include <algorithm>

void NativePanel::hide() {
    if (window && IsWindow(window)) {
        NotifyWinEvent(EVENT_OBJECT_IME_HIDE, window, OBJID_CLIENT, CHILDID_SELF);
        DestroyWindow(window);
    }
    window = nullptr;
    if (font)
        DeleteObject(font);
    font = nullptr;
}

// Frame.caret is already a UTF-16 offset, converted by the input service.
static std::wstring readingText(const Frame &page) {
    auto text = page.display;
    if (page.caret < text.size()) text.insert(page.caret, 1, L'│');
    return L"  " + text + L"  ";
}

void NativePanel::showReading(HWND owner, RECT anchor, const Frame &page) {
    if (page.panelPreedit) showText(owner, anchor, readingText(page));
    else hide();
}

void NativePanel::show(HWND owner, RECT anchor, const Frame &page) {
    if (!owner || (page.words.empty() && page.display.empty())) {
        hide();
        return;
    }
    if (page.words.empty()) {
        showText(owner, anchor, page.panelPreedit ? readingText(page) : page.display);
        return;
    }
    std::wstring text = page.panelPreedit ? readingText(page) + page.status : page.status;
    for (size_t i = 0; i < page.words.size(); ++i) {
        text += i == page.selected ? L"  【" : L"   ";
        text += std::to_wstring(i + 1) + L". " + page.words[i];
        if (!page.annotations[i].empty()) text += L"  " + page.annotations[i];
        if (i == page.selected)
            text += L"】";
    }
    text += L"   ";
    showText(owner, anchor, std::move(text));
}

void NativePanel::showText(HWND owner, RECT anchor, std::wstring text) {
    auto scale = anchorDpi(owner, anchor);
    if (!IsWindow(window) || GetWindow(window, GW_OWNER) != owner || scale != dpi) {
        hide();
        dpi = scale ? scale : 96;
        window = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
            L"STATIC", L"", WS_POPUP | WS_BORDER | SS_LEFTNOWORDWRAP | SS_NOPREFIX | SS_CENTERIMAGE,
            0, 0, 0, 0, owner, nullptr, GetModuleHandleW(nullptr), nullptr);
        if (!window)
            return;
        font = CreateFontW(-MulDiv(18, dpi, 96), 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            DEFAULT_PITCH, L"Microsoft YaHei UI");
        SendMessageW(window, WM_SETFONT, WPARAM(font), FALSE);
    }
    for (auto &c : text)
        if (c < 32)
            c = L' ';
    HDC dc = GetDC(window);
    auto old = SelectObject(dc, font);
    SIZE extent{};
    GetTextExtentPoint32W(dc, text.c_str(), int(text.size()), &extent);
    SelectObject(dc, old);
    ReleaseDC(window, dc);
    MONITORINFO info{};
    info.cbSize = sizeof(info);
    if (!GetMonitorInfoW(MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST), &info)) {
        hide();
        return;
    }
    auto &work = info.rcWork;
    LONG w = std::min(extent.cx + 8, work.right - work.left);
    LONG h = std::min(extent.cy + MulDiv(14, dpi, 96), work.bottom - work.top);
    LONG x = std::clamp(anchor.left, work.left, work.right - w);
    LONG y = anchor.bottom + 3;
    if (y + h > work.bottom)
        y = anchor.top - h - 3;
    y = std::clamp(y, work.top, work.bottom - h);
    bool shown = IsWindowVisible(window);
    SetWindowTextW(window, text.c_str());
    SetWindowPos(window, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    NotifyWinEvent(shown ? EVENT_OBJECT_IME_CHANGE : EVENT_OBJECT_IME_SHOW, window, OBJID_CLIENT, CHILDID_SELF);
}
