#pragma once
#include "../bindings/generated/actions.h"
#include <stdint.h>
#include <map>
#include <string>
#include <string_view>

// The engine's local routing half. No host calls, filesystem reads or focus
// changes during key probes. Only the adapter knows when a write succeeded.
inline bool startsInput(unsigned code) {
    return (code >= 33 && code <= 126) || (code >= 0x10000a0 && code <= 0x110ffff);
}
inline bool extensionAction(unsigned code) {
    return code>=INK_ACTION_FIRST && code<=INK_ACTION_LAST;
}

inline unsigned pendingAction(std::string_view policy) {
    if (policy == "finish") return INK_FINISH;
    if (policy == "raw") return INK_COMMIT_RAW;
    return 0;
}

// These two local commands become a token-checked INK_PICK on the frontend.
constexpr unsigned pickSecond = 0xfffa, pickThird = 0xfff9;
inline unsigned pickRow(unsigned action) { return action == pickSecond ? 1 : 2; }

// Native frontends resolve physical chords. The same named command must
// apply to the same kind of composition on all of them.
constexpr unsigned toggleMode = 0xffff, togglePrivate = 0xfffe;
constexpr unsigned startTask = 0xfffc, toggleTask = 0xfffb, runCommand = 0xfff8;

struct ShortcutState {
    bool composing, candidates, tool, url;
    const uint64_t *continuation = nullptr;

    unsigned action(std::string_view name, unsigned plainKey, bool chinese, bool inPath = false, unsigned trigger = 0) const {
        if (name.empty()) return 0;
        if (composing && plainKey >= 32 && plainKey <= 126 && continuation &&
            (continuation[plainKey / 64] & (uint64_t(1) << (plainKey % 64)))) return plainKey;
        if (name == "switch") return toggleMode;
        if (name == "private") return togglePrivate;
        if (name == "command") return runCommand;
        if (!composing) {
            if (name == "press" || name == "hold") return startTask;
            if (name == "toggle") return toggleTask;
        }
        if (!chinese) return 0;
        if (name == "width") return INK_WIDTH;
        if (name == "punct") return INK_PUNCT;
        if (!composing && inPath) return 0;
        if (name.starts_with("edit.") || name.starts_with("candidate."))
            return composing && !tool && !url && (!name.starts_with("candidate.") || candidates) ? trigger : 0;
        if (!composing) return trigger;
        if (!tool && !url) {
            if (name == "expand" && candidates) return INK_EXPAND;
            if (name == "erase_syllable") return INK_ERASE_SYLLABLE;
            if (name == "syllable_left") return INK_SYLLABLE_LEFT;
            if (name == "syllable_right") return INK_SYLLABLE_RIGHT;
        }
        if (!candidates) return 0;
        if (name == "second") return pickSecond;
        if (name == "third") return pickThird;
        if (name == "first") return INK_FIRST;
        if (name == "last") return INK_LAST;
        if (name == "remove") return INK_REMOVE;
        if (name == "prev" || name == "next") {
            return name == "prev" ? INK_PREV : INK_NEXT;
        }
        return 0;
    }
};

// Each entry is preordered by the publication. Resolve only this chord.
inline unsigned actionNumber(std::string_view name) {
    if (!name.starts_with("action.") && !name.starts_with("edit.") && !name.starts_with("candidate.")) return 0;
    auto digits=name.substr(name.find('.')+1);
    unsigned n=0;
    if (digits.empty()) return 0;
    for (char c:digits) {
        if(c<'0'||c>'9') return 0;
        n=n*10+(c-'0');
        if(n>INK_ACTION_LAST-INK_ACTION_FIRST) return 0;
    }
    return INK_ACTION_FIRST+n;
}
inline auto commandKind(std::string_view name) {
    return actionNumber(name) ? name : name.substr(0,name.find('.'));
}
inline std::string_view chooseBinding(std::string_view list, const ShortcutState &state,
                                      bool active=true,bool path=false,unsigned plain=0) {
    while (!list.empty()) {
        auto split=list.find('|');
        auto name=list.substr(0,split);
        if (state.action(commandKind(name),plain,active,path,actionNumber(name)) ||
            (name=="reselect" && !state.composing)) return name;
        if (split==list.npos) break;
        list.remove_prefix(split+1);
    }
    return {};
}

using AppModes = std::map<std::string, std::string>;
struct ModeRule {
    bool native, fixed, explicitMemory, remember, passthrough;
    ModeRule(std::string_view policy, bool memory, bool defaultPassthrough) {
        native = policy == "native" || policy.ends_with("-native");
        if (policy.ends_with("-native")) policy.remove_suffix(7);
        fixed = policy == "process" || policy == "passthrough";
        explicitMemory = policy == "remember";
        remember = !fixed && (explicitMemory || memory);
        passthrough = fixed ? policy == "passthrough" : defaultPassthrough;
    }
    bool preferred(const AppModes &modes, const std::string &app) const {
        auto found = modes.find(app);
        return found == modes.end() ? passthrough : found->second == "passthrough";
    }
};

enum class InputField { Text, Terminal, Address, Number, Private };
struct InputChoice {
    std::string app;
    InputField field = InputField::Text;
    bool passthrough = false, remember = false, nativePanel = false;
    uint64_t generation = 0;
};
inline InputChoice chooseMode(const std::string &app, InputField field,
                                  std::string_view policy, bool smart, bool remember,
                                  bool passthrough, const auto &memory) {
    using Field = InputField;
    if (field == Field::Private) return {{}, field, true};
    const ModeRule rule(policy, remember, passthrough);
    InputChoice choice{app, field, rule.passthrough, false, rule.native};
    if (smart && (field == Field::Address || field == Field::Number ||
                  (field == Field::Terminal && !rule.fixed && !rule.explicitMemory))) {
        choice.passthrough = true;
    } else if (!app.empty() && rule.remember && (field == Field::Text || field == Field::Terminal)) {
        choice.remember = true;
        choice.passthrough = memory.preferred(rule, app);
    }
    return choice;
}

enum class PairMode { Off, WithCursor, Provisional };
inline PairMode pairMode(bool enabled, bool cursor, bool preedit) {
    if (!enabled) return PairMode::Off;
    if (cursor) return PairMode::WithCursor;
    return preedit ? PairMode::Provisional : PairMode::Off;
}

// One engine routing object per target. The platform supplies physical facts
// and acknowledges mode changes. Probing never advances the stream.
class InputRouter final {
    uint64_t generation{};
    bool pathInput{}, tilde{}, numeric{};
    bool active = true;
public:
    bool inPath() const { return pathInput; }
    bool processing() const { return active; }
    bool passthrough() const { return !active; }
    void focus(const InputChoice &choice) { ++generation; resetStream(); active = !choice.passthrough; }
    void resetStream() { pathInput = tilde = numeric = false; }
    void committed(std::string_view text) { numeric = !text.empty() && text.back()>='0' && text.back()<='9'; }
    void interrupted() { numeric = false; }
    unsigned action(const ShortcutState &state, std::string_view op, unsigned key, unsigned trigger) const {
        return state.action(op, key, active, pathInput, trigger);
    }
    bool probe(unsigned code, bool composing, bool paths, bool numbers, bool claimed) const {
        auto copy = *this;
        return copy.direct(code, composing, paths, numbers, claimed);
    }

    struct Change {
        uint64_t generation;
        bool previous, target;
        unsigned pending;
    };
    Change request(bool target, bool composing, std::string_view policy) const {
        return {generation, active, target, composing && target != active ? pendingAction(policy) : 0};
    }
    Change toggle(bool composing, std::string_view policy) const {
        return request(!active, composing, policy);
    }
    bool complete(Change change, bool delivered) {
        if (!delivered || generation != change.generation || change.previous != active || change.target == active) return false;
        ++generation; resetStream();
        active = change.target;
        return true;
    }
    bool direct(unsigned code, bool composing, bool paths, bool numbers, bool claimed) {
        if (composing || claimed) return false;
        if (!code) return true;
        return (paths && pathKey(code)) || passKey(code, numbers);
    }
  private:
    bool pathKey(unsigned code) {
        if (pathInput && (code == INK_BACK || (code > 32 && code < 127)))
            return true;
        pathInput = code == '/' && (tilde || !numeric);
        tilde = code == '~';
        if (pathInput || tilde) numeric = false;
        return pathInput || tilde;
    }
    bool passKey(unsigned code, bool numbers) {
        bool delimiter = numeric && numbers && code < 128 &&
                         std::string_view(".-:/%").find(char(code)) != std::string_view::npos;
        numeric = code >= '0' && code <= '9';
        return numeric || delimiter || code >= 256 || code == 32 || (code >= 'A' && code <= 'Z');
    }
};


