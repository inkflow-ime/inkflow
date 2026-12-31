#pragma once
#include "../../core/actions.h"
#include <filesystem>
#include <fstream>
#include <sstream>
#include <string>
#include <vector>

// Settings writes the complete map by atomic rename. A changed file takes effect
// on the next key press, never halfway through a modifier tap.
template <typename Key> class Keymap {
  protected:
    using Group = std::vector<std::pair<std::string, Key>>;
    std::map<unsigned, Group> keys;
    static unsigned symbol(const Key &key) {
        if constexpr (requires {key.sym();}) return unsigned(key.sym());
        else return key.sym;
    }
    const Group &bindings(const Key &key) const {
        static const Group empty;
        auto group=keys.find(symbol(key));
        return group==keys.end()?empty:group->second;
    }
    std::string revision;
    uint64_t stamp{};
    std::string loadedApp;
    std::string resolve(const std::string &name) const {
        return resolveBinding(name, app, revision, route);
    }

  public:
    std::string app;
    mutable std::string route;
    std::string pending = "raw";
    void load(const RuntimeBindings &snapshot, auto parse) {
        if (revision == snapshot.revision && loadedApp == app && stamp==snapshot.stamp) return;
        stamp=snapshot.stamp;
        keys.clear();
        pending = "raw";
        loadedApp = app;
        revision = snapshot.revision;
        std::string line;
        for (const auto &[name, value] : snapshot.effective()) {
            if (name == "pending") {
                pending = value;
                continue;
            }
            std::istringstream alternatives(value);
            while (std::getline(alternatives, line, ',')) {
                if (auto key = parse(line))
                    keys[symbol(*key)].emplace_back(name, *key);
            }
        }
    }
};
