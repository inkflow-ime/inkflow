#pragma once
#include "keys.h"
#include "../../core/actions.h"

#include <map>
#include <string>


// Only frontend controls and application bindings are read by the injected DLL.
// The vocabulary, dictionaries, settings and themes stay out of process.
class Preferences {
    std::wstring root;
    std::string app;
    ULONGLONG checkAt{};
    std::map<std::string, std::string> shortcuts;
    std::string language, uiCode, revision;
    FILETIME stamp{};
    RuntimeBindings snapshot;
    bool dirty = true;
    bool update();
    ModeMemory memory;
    bool remember{}, initialized{};
    unsigned tapped{};
  public:
    uint32_t generation{};
    uint64_t routeStamp() const {return snapshot.stamp;}
    void applyRouting(const std::string &wire, uint32_t serial);
    unsigned beforeCursor() const { return snapshot.beforeCursor(app); }
    unsigned feedback() const { return snapshot.feedback(app); }
    bool claims(unsigned code, unsigned position = 0) const { return snapshot.claims(app, code, position); }
    bool pluginKeys{};
    bool smart = true, native{}, panelPreedit{}, paired = true;
    mutable std::string route;
    std::string pending = "raw";
    Preferences();
    static std::string applicationId(std::wstring name);
    const std::string &application() const { return app; }
    unsigned ruleId{};
    void targetChanged() { dirty = true; checkAt = 0; }
    void refresh(InputRouter &modeState);
    void saveMode(bool chinese);
    std::string uiLanguage();
    unsigned key(WPARAM vk, const ShortcutState &state, const InputRouter &router, unsigned mods, bool caps, unsigned position) const;
    static unsigned modifier(WPARAM vk, LPARAM flags);
    unsigned pluginAction(unsigned modifier) const;
    void track(WPARAM vk, LPARAM flags);
    bool released(WPARAM vk, LPARAM flags, bool consume);
};
