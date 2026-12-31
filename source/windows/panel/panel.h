#pragma once
#include "../ipc/render.h"
#include "../../bindings/generated/panel.h"
#include <functional>
#include <shellscalingapi.h>

// Stay in the caller's coordinate space. Windows virtualizes this API for
// DPI-unaware/system-aware hosts. Do not change the editor's DPI context.
inline UINT anchorDpi(HWND owner, RECT rect) {
    UINT x{}, y{};
    auto monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
    if (monitor && SUCCEEDED(GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &x, &y)) && x) return x;
    auto dpi = GetDpiForWindow(owner);
    return dpi ? dpi : 96;
}

class NativePanel {
    HWND window{};
    HFONT font{};
    unsigned dpi{};
  public:
    ~NativePanel() { hide(); }
    bool visible() const { return window && IsWindowVisible(window); }
    void hide();
    void show(HWND owner, RECT anchor, const Frame &page);
    void showReading(HWND owner, RECT anchor, const Frame &page);
    void showText(HWND owner, RECT anchor, std::wstring text);
};

class Panel {
  public:
    static constexpr unsigned Previous = PANEL_REGION + 1, Next = Previous + 1;
    enum class Display { Hidden, Rune, Native };
    std::function<void(Display)> onDisplay;
    using Pick = std::function<void(uint64_t, unsigned, std::string)>;
    ~Panel() { hide(); }
    void hide();
    void commit();
    void show(HWND owner, RECT anchor, const Frame &page,
              HMODULE module = nullptr, Pick pick = {});

  private:
    Display display = Display::Hidden;
    void displayed(Display next) {
        if (next == display) return;
        display = next;
        if (onDisplay) onDisplay(next);
    }
    struct Band { unsigned left, top, right, bottom, index; };
    NativePanel fallback, reading;
    RenderPipe renderer;
    HWND window{}, owner{};
    HMODULE module{};
    RECT anchor{};
    Frame page;
    Pick pick;
    std::vector<Band> bands;
    std::vector<unsigned char> feedback;
    bool celebrating{};
    POINT feedbackPos{};
    SIZE feedbackSize{};
    void advanceFeedback();
    uint64_t visible{}, pressed{};
    int pressedIndex = -1;
    int wheel{};
    unsigned width{}, height{}, fps{};
    ULONGLONG since{};
    UINT ownerDpi{};
    HMONITOR screen{};
    RECT work{};
    bool centered{};
    bool position(SIZE size, POINT &pos) const;
    bool draw();
    int hit(POINT p) const;
    void tick();
    void pointer(unsigned kind, POINT pt, float dx=0, float dy=0);
    void basic();
    static LRESULT CALLBACK events(HWND, UINT, WPARAM, LPARAM, UINT_PTR, DWORD_PTR);
};
