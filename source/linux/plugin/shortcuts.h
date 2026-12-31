#pragma once
#include <fcitx/globalconfig.h>
#include <fcitx-utils/key.h>
#include "keymap.h"
#include <optional>

class Shortcuts : public Keymap<fcitx::Key> {
    using Key = fcitx::Key;

  public:
    void reload(const RuntimeBindings &snapshot) {
        load(snapshot, [](const std::string &value) -> std::optional<Key> {
            auto key = Key(value);
            // Shift+letter is normalised to the *supplied* case by Fcitx.
            if (key.states().test(fcitx::KeyState::Shift) && key.sym() >= FcitxKey_a &&
                key.sym() <= FcitxKey_z)
                key = Key(static_cast<fcitx::KeySym>(key.sym() - FcitxKey_a + FcitxKey_A),
                          key.states());
            key = key.normalize();
            if (key.sym() == FcitxKey_None)
                return std::nullopt;
            return key;
        });
    }
    static bool reserved(Key key, const fcitx::GlobalConfig &g) {
        for (const auto *list :
             {&g.triggerKeys(), &g.altTriggerKeys(), &g.activateKeys(), &g.deactivateKeys(),
              &g.enumerateForwardKeys(), &g.enumerateBackwardKeys(), &g.enumerateGroupForwardKeys(),
              &g.enumerateGroupBackwardKeys(), &g.togglePreeditKeys()})
            if (key.checkKeyList(*list))
                return true;
        return false;
    }
    std::string lookup(Key key, const fcitx::GlobalConfig &g, const ShortcutState &state={}, bool active=true, bool path=false) const {
        if (reserved(key, g))
            return {};
        for (const auto &[action, binding] : bindings(key))
            if (key.check(binding))
                return resolve(std::string(chooseBinding(action,state,active,path,key.isSimple()?unsigned(key.sym()):0)));
        return {};
    }
};
