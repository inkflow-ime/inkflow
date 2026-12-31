#pragma once
#include "../ipc/status.h"

namespace status {
inline HICON glyph(Mode value) {
    if (value == Idle)
        return static_cast<HICON>(LoadImageW(GetModuleHandleW(nullptr), MAKEINTRESOURCEW(101),
                                            IMAGE_ICON, 32, 32, 0));
    HDC dc = CreateCompatibleDC(nullptr);
    if (!dc) return nullptr;
    BITMAPINFO info{};
    info.bmiHeader = {sizeof(BITMAPINFOHEADER), 32, -32, 1, 32, BI_RGB, 0, 0, 0, 0, 0};
    DWORD *pixels{};
    auto color = CreateDIBSection(dc, &info, DIB_RGB_COLORS, reinterpret_cast<void **>(&pixels), nullptr, 0);
    if (!color) { DeleteDC(dc); return nullptr; }
    auto old = SelectObject(dc, color);
    bool priv = value == PrivateChinese || value == PrivateEnglish;
    SetBkColor(dc, value == Offline ? RGB(178,48,47) : priv ? RGB(105,54,169) : RGB(28,41,60));
    SetTextColor(dc, RGB(255,255,255));
    RECT r{0,0,32,32};
    ExtTextOutW(dc, 0, 0, ETO_OPAQUE, &r, nullptr, 0, nullptr);
    auto face = CreateFontW(-25,0,0,0,FW_BOLD,FALSE,FALSE,FALSE,DEFAULT_CHARSET,0,0,
                            ANTIALIASED_QUALITY,0,L"Microsoft YaHei UI");
    auto oldFace = SelectObject(dc, face);
    auto text = value == Offline ? L"!" : value == English || value == PrivateEnglish ? L"A" : L"中";
    DrawTextW(dc, text, -1, &r, DT_CENTER|DT_VCENTER|DT_SINGLELINE);
    GdiFlush();
    for (int i = 0; i < 1024; ++i)
        pixels[i] |= 0xff000000;
    SelectObject(dc, oldFace);
    SelectObject(dc, old);
    BYTE clear[128]{};
    auto mask = CreateBitmap(32,32,1,1,clear);
    ICONINFO data{TRUE,0,0,mask,color};
    auto result = CreateIconIndirect(&data);
    DeleteObject(mask);
    DeleteObject(face);
    DeleteObject(color);
    DeleteDC(dc);
    return result;
}
}
