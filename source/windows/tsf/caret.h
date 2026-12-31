#pragma once
#include "com.h"
#include <imm.h>
#include <textstor.h>
#include "../third_party/windinput/CaretDefaultPosPolicy.h"
#include "../third_party/windinput/ImmCandidateFormPolicy.h"

namespace caret {
enum Kind { Hidden, Waiting, Text, Composition, Imm, System };
struct Sample {
    Kind kind = Hidden;
    HWND owner{};
    RECT rect{};
    explicit operator bool() const { return kind >= Text && owner; }
};

inline Sample read(ITfContext *ctx, TfEditCookie ec, ITfRange *range, ITfComposition *composition) {
    ComPtr<ITfContextView> view;
    if (ctx->GetActiveView(view.GetAddressOf()) != S_OK || !view) return {};
    HWND window{};
    view->GetWnd(&window);
    if (!window) window = GetFocus();
    HWND owner = GetAncestor(window, GA_ROOT);
    if (!owner || !IsWindowVisible(owner) || GetAncestor(GetFocus(), GA_ROOT) != owner) return {};
    RECT pos{};
    BOOL clipped{};
    auto hr = view->GetTextExt(ec, range, &pos, &clipped);
    if (hr == TS_E_NOLAYOUT) return {Waiting};
    if (hr != S_OK) {
        GUITHREADINFO info{};
        info.cbSize = sizeof(info);
        if (GetGUIThreadInfo(GetCurrentThreadId(), &info) && info.hwndCaret &&
            GetAncestor(info.hwndCaret, GA_ROOT) == owner && info.rcCaret.bottom > info.rcCaret.top) {
            pos = info.rcCaret;
            SetLastError(0);
            if (MapWindowPoints(info.hwndCaret, nullptr, reinterpret_cast<POINT *>(&pos), 2) || !GetLastError())
                return {System, owner, pos};
        }
        return {Waiting};
    }
    if (clipped || wind::caret::SameRect(pos, RECT{})) return {};
    if (pos.bottom > pos.top && MonitorFromRect(&pos, MONITOR_DEFAULTTONULL))
        return {Text, owner, pos};
    ComPtr<ITfRange> whole, start;
    RECT bounds{}, first{}, all{};
    if (!composition || composition->GetRange(whole.GetAddressOf()) != S_OK || !whole ||
        whole->Clone(start.GetAddressOf()) != S_OK || !start ||
        start->Collapse(ec, TF_ANCHOR_START) != S_OK ||
        view->GetScreenExt(&bounds) != S_OK || IsRectEmpty(&bounds)) return {Waiting};
    auto extent = [&](ITfRange *r, RECT &rect) {
        BOOL cut{};
        return view->GetTextExt(ec, r, &rect, &cut) == S_OK && !cut && !wind::caret::SameRect(rect, RECT{});
    };
    if (!extent(start.Get(), first) || !extent(whole.Get(), all)) return {Waiting};
    const auto inside = [&](RECT r) {
        return r.left >= bounds.left && r.right <= bounds.right && r.top >= bounds.top &&
               r.bottom <= bounds.bottom && r.bottom >= r.top && r.right >= r.left;
    };
    if (inside(first) && first.bottom > first.top) return {Composition, owner, first};
    const bool missing = wind::caret::IsHostDefaultPosition(pos, true, first, true, all);
    if (wind::caret::AllowCompositionRectFallback(missing, true, true, all.right-all.left, inside(all))) {
        if (all.bottom == all.top) ++all.bottom;
        return {Composition, owner, all};
    }
    if (!missing) return {Waiting};
    static_assert(CFS_CANDIDATEPOS == wind::caret::kCfsCandidatePos && CFS_POINT == wind::caret::kCfsPoint &&
                  CFS_EXCLUDE == wind::caret::kCfsExclude);
    auto imc = ImmGetContext(window);
    if (!imc) return {Waiting};
    CANDIDATEFORM form{};
    const bool got = ImmGetCandidateWindow(imc, 0, &form);
    ImmReleaseContext(window, imc);
    auto p = form.ptCurrentPos;
    if (got && ClientToScreen(window, &p) &&
        wind::caret::AcceptCandidateFormPoint(missing, got, form.dwStyle, p.x, p.y, true, bounds))
        return {Imm, owner, {p.x, p.y-1, p.x+1, p.y}};
    return {Waiting};
}
}
