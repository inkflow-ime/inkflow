#pragma once
#include <ibus.h>
#include <xkbcommon/xkbcommon.h>
#include <optional>
#include "../plugin/keymap.h"
#include "../../core/input.h"

namespace {
constexpr guint modifiers = IBUS_SHIFT_MASK | IBUS_CONTROL_MASK | IBUS_MOD1_MASK | IBUS_SUPER_MASK;

struct Chord {
    guint sym, mods;
    bool operator==(const Chord &) const = default;
};

class Shortcuts : public Keymap<Chord> {
    static std::optional<Chord> parse(const std::string &value) {
        std::istringstream parts(value);
        std::string part;
        guint mods = 0;
        while (std::getline(parts, part, '+')) {
            if (parts.eof()) {
                // Use the same XKB names (including aliases) as the settings validator.
                auto sym = xkb_keysym_from_name(part.c_str(), XKB_KEYSYM_NO_FLAGS);
                if (sym != XKB_KEY_NoSymbol)
                    return Chord{ibus_keyval_to_lower(sym), mods};
            } else if (part == "Control")
                mods |= IBUS_CONTROL_MASK;
            else if (part == "Alt")
                mods |= IBUS_MOD1_MASK;
            else if (part == "Super")
                mods |= IBUS_SUPER_MASK;
            else if (part == "Shift")
                mods |= IBUS_SHIFT_MASK;
            else
                break;
        }
        return std::nullopt;
    }

  public:
    std::string lookup(const RuntimeBindings &snapshot, guint sym, guint mods, const ShortcutState &state={}, bool active=true, bool path=false) {
        load(snapshot, parse);
        if (sym==IBUS_KEY_ISO_Left_Tab) { sym=IBUS_KEY_Tab; mods|=IBUS_SHIFT_MASK; }
        Chord chord{ibus_keyval_to_lower(sym), mods};
        for (const auto &[name, binding] : bindings(chord))
            if (binding == chord)
                return resolve(std::string(chooseBinding(name,state,active,path,mods?0:sym)));
        return {};
    }
};

guint inputKey(guint sym) {
    if (sym >= IBUS_KEY_KP_0 && sym <= IBUS_KEY_KP_9)
        return '0' + sym - IBUS_KEY_KP_0;
    switch (sym) {
    case IBUS_KEY_Left: return INK_LEFT;
    case IBUS_KEY_Right: return INK_RIGHT;
    case IBUS_KEY_Up: return INK_UP;
    case IBUS_KEY_Down: return INK_DOWN;
    case IBUS_KEY_BackSpace: return INK_BACK;
    case IBUS_KEY_Delete: return INK_DELETE;
    case IBUS_KEY_Return:
    case IBUS_KEY_KP_Enter: return INK_ENTER;
    case IBUS_KEY_Escape: return INK_ESC;
    case IBUS_KEY_Home: return INK_HOME;
    case IBUS_KEY_End: return INK_END;
    default:
        const auto c = ibus_keyval_to_unicode(sym);
        if (!g_unichar_isprint(c)) return 0;
        return c <= 126 ? c : (0x1000000 | c);
    }
}
} // namespace
