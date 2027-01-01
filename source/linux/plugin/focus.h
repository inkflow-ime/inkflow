#pragma once
#include "../../core/application.h"
#include <cstdlib>
#include <memory>
#include <xcb/xcb.h>

// Xwayland can retain an unrelated X focus while a native Wayland client types.
// Only query the actual X11 session, and only when entering an anonymous client.
inline std::string x11Application() {
    const char *session = std::getenv("XDG_SESSION_TYPE");
    if (!session || std::string_view(session) != "x11") return {};
    std::unique_ptr<xcb_connection_t, decltype(&xcb_disconnect)> conn(
        xcb_connect(nullptr, nullptr), xcb_disconnect);
    auto *c = conn.get();
    if (!c || xcb_connection_has_error(c)) return {};
    auto focus = [c]() -> xcb_window_t {
        auto *reply = xcb_get_input_focus_reply(c, xcb_get_input_focus(c), nullptr);
        auto id = reply ? reply->focus : XCB_NONE;
        std::free(reply);
        return id;
    };
    const auto initial = focus();
    auto w = initial;
    for (int depth = 0; depth < 16 && w > XCB_INPUT_FOCUS_POINTER_ROOT; ++depth) {
        auto cookie = xcb_get_property(c, false, w, XCB_ATOM_WM_CLASS, XCB_ATOM_STRING, 0, 128);
        auto *prop = xcb_get_property_reply(c, cookie, nullptr);
        if (!prop) break;
        std::string id;
        if (prop->format == 8 && !prop->bytes_after && prop->value_len) {
            std::string_view pair(static_cast<char *>(xcb_get_property_value(prop)), prop->value_len);
            auto end = pair.find('\0');
            if (end != pair.npos && pair.back() == '\0' && end + 1 < pair.size()) {
                auto cls = pair.substr(end + 1, pair.size() - end - 2);
                if (cls.find('/') == cls.npos) id = applicationId(cls);
            }
        }
        std::free(prop);
        if (!id.empty()) return focus() == initial ? id : std::string{};
        auto *tree = xcb_query_tree_reply(c, xcb_query_tree(c, w), nullptr);
        if (!tree) break;
        w = tree->parent == tree->root ? XCB_NONE : tree->parent;
        std::free(tree);
    }
    return {};
}

struct AppIdentity {
    std::string id;
    std::string source = "unknown";
};

struct DesktopFocus {
    std::string gnome, kwin;
    uint32_t window = 0;
    std::string serial;

    // Direct client IDs take precedence. Proxy and toolkit labels are never IDs.
    static bool proxy(std::string_view id) {
        return id.empty() || id == "gnome-shell" || id == "kwin_wayland" ||
               id == "kwin_x11" || id == "wayland" || id == "ibus" ||
               id == "gtk-im" || id == "gtk" || id == "gtk2" || id == "gtk3" ||
               id == "gtk4" || id == "qt" || id == "qt5" || id == "qt6" || id == "xim";
    }
    AppIdentity resolve(std::string_view program) const {
        auto id = applicationId(program);
        if (!proxy(id)) return {id, "client"};
        if (!gnome.empty() && id != "kwin_wayland" && id != "kwin_x11") return {gnome, "gnome"};
        if (!kwin.empty() && id != "gnome-shell") return {kwin, "kwin"};
        auto x = x11Application();
        if (!x.empty()) return {x, "x11"};
        return {};
    }
    bool setGnome(uint32_t next, std::string app) {
        if (!next || !validAppId(app)) app.clear();
        if (next == window && app == gnome) return false;
        window = next;
        gnome = std::move(app);
        return true;
    }
    bool setKwin(std::string token, std::string app) {
        if (token.size() > 64) token.clear();
        if (token.empty() || !validAppId(app)) app.clear();
        if (token == serial && app == kwin) return false;
        serial = std::move(token);
        kwin = std::move(app);
        return true;
    }
};
