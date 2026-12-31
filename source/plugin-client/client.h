#pragma once
#include <chrono>
#include "../core/input.h"
#include <string>
#include <utility>
#include <vector>
#include <functional>
#include <memory>
#include <unordered_set>

using EditChannel = std::function<bool(char, std::string &)>;
#ifndef _WIN32
inline EditChannel editConnection(InkSession *session) {
    return [session, ticket = std::shared_ptr<InkEdit>{}](char op, std::string &data) mutable {
        if (op == 'B') {
            ticket.reset(ink_edit_begin(session, data.data(), data.size()), ink_edit_drop);
            return bool(ticket);
        }
        if (op == 'W') return ink_edit_authorize(ticket.get()) != 0;
        if (op != 'P') return ink_edit_signal(ticket.get(), op) != 0;
        uint8_t buffer[4 * 8192 + 6];
        int n = ink_edit_poll(ticket.get(), buffer, sizeof buffer);
        if (n < 0) return false;
        data.assign(reinterpret_cast<char *>(buffer), n);
        return true;
    };
}
inline bool editReady(InkSession *session, const std::string &route, const std::string &flags) {
    auto spec = flags + " " + route;
    return ink_plugin_route(session, spec.data(), spec.size(), 0);
}
#endif

// A modifier always passes through to the application. The frontend owns
// the physical key, timer, focus and selection, not the gesture transitions.
class ActionGesture {
    unsigned key{};
    bool tap{};
    std::string binding;
  public:
    static constexpr unsigned holdMs = 350;
    enum Edge { Other, Repeat, Toggle, Release, CancelTap, CancelHold };
    void arm(unsigned trigger, bool toggle, const std::string &route) {
        key = trigger;
        tap = toggle;
        binding = route;
    }
    bool matches(const std::string &route) const { return !binding.empty() && binding == route; }
    void reset() { key = 0; }
    bool pending() const { return key != 0; }
    unsigned hold() const { return tap ? 0 : key; }

    Edge event(unsigned trigger, bool up) {
        if (!key || (up && key != trigger)) return Other;
        if (!up && key == trigger) return Repeat;
        reset();
        if (!up) return tap ? CancelTap : CancelHold;
        return tap ? Toggle : Release;
    }
};

// Snapshot for the action script. The editor target stays in the frontend.
struct TaskTarget {
    uint64_t epoch;
    bool rune, preedit, position;
    std::string describe() const {
        return std::string(rune ? "rune" : "auxiliary") + (preedit ? "1" : "0") + (position ? "1" : "0");
    }
};

// Local draft and editor projection. Dropping the ticket cancels delivery.
class EditDraft {
    using Clock = std::chrono::steady_clock;
    EditChannel channel;
    void signal(char op) {
        std::string unused;
        if (channel && !channel(op, unused)) channel = {};
    }
    std::string value, preedit, view, hint, composing, taskId, actionRoute;
    std::vector<std::string> alternatives;
    size_t selected = 0;
    bool inComposition = false;
    unsigned trigger = 0, level = 0;
    uint64_t owner = 0;
    size_t cursor = 0;
    bool handsFree = false, review = false, readOnly = false;
    bool dirty = false, editorChanged = false;
    static std::string quote(const std::string &s) {
        std::string out = "\"";
        for (unsigned char c : s) {
            if (c < 32) continue;
            if (c == '"' || c == '\\') out += '\\';
            out += char(c);
        }
        return out + '"';
    }
    size_t left() const {
        size_t i = cursor;
        if (i) while (--i && (value[i] & 192) == 128) {}
        return i;
    }
    size_t right() const {
        size_t i = cursor;
        if (i < value.size()) while (++i < value.size() && (value[i] & 192) == 128) {}
        return i;
    }
  public:
    enum Update { None, Preview, Commit, Cancelled, Failed };
    struct Result {
        Update kind;
        std::string text;
        EditChannel permission{};
        bool authorize() {
            std::string unused;
            return kind == Commit && permission && permission('W', unused);
        }
        bool terminal() const { return kind != None && kind != Preview; }
    };
    static bool canStart(bool blocked, bool composing, bool selected) {
        return !blocked && !composing && !selected;
    }
    enum Edit { Accept, Back, Remove, Left, Right, Home, End, Letter };
    bool active() const { return trigger != 0; }
    bool reviewing() const { return active() && review; }
    bool held(unsigned key) const { return active() && key == trigger; }
    // Revision gates a new launch. An already running toggle belongs to
    // this action and app, even if another project was just published.
    bool matchesRoute(const std::string &route) const {
        return active() && actionRoute == route.substr(0, route.rfind('/'));
    }
    bool toggled() const { return active() && handsFree; }
    const std::string &instruction() const { return hint; }
    const std::string &editorText() const { return preedit; }
    bool editorUpdated() const { return editorChanged; }
    bool custom() const { return !view.empty(); }
    std::string display() const {
        if (!review) return value;
        auto text = value;
        text.insert(cursor, composing + "│");
        if (!alternatives.empty()) {
            text += "  [" + std::to_string(selected+1) + "/" + std::to_string(alternatives.size()) + " PgUp/PgDn]";
        }
        return text;
    }
    std::string details() const {
        return "{\"raw\":\"\",\"task\":true,\"theme\":" + quote(view) +
            ",\"taskId\":" + quote(taskId) + ",\"overlay\":" + quote(display()) + ",\"level\":" + std::to_string(level) +
            ",\"status\":" + quote(hint) + "}";
    }
    bool start(EditChannel connection, unsigned key, bool toggle, const std::string &route, TaskTarget target) {
        if (active()) return false;
        auto spec = target.describe() + " " + route;
        if (!target.epoch || !key || route.starts_with("command.") || route.empty() || route.find_first_of("\r\n") != route.npos ||
            !connection('B', spec)) {
            cancel();
            return false;
        }
        channel = std::move(connection);
        owner = target.epoch;
        actionRoute = route.substr(0, route.rfind('/'));
        trigger = key;
        taskId = std::to_string(Clock::now().time_since_epoch().count());
        handsFree = toggle;
        review = readOnly = dirty = false;
        value.clear();
        preedit.clear();
        hint.clear();
        composing.clear();
        view.clear();
        level = 0;
        return true;
    }
    void release() { if (active()) signal('U'); }
    void finish() {
        if (!active()) return;
        signal('S');
    }
    void cancel() {
        trigger = 0;
        inComposition = false;
        alternatives.clear();
        composing.clear();
        value.clear();
        preedit.clear();
        channel = {};
    }
    void edit(Edit op, const std::string &insert = {}) {
        if (!reviewing() || readOnly) return;
        if (op == Back || op == Remove || (op == Letter && !insert.empty())) alternatives.clear();
        switch (op) {
        case Accept:
            if (converting()) return;
            readOnly = true;
            signal('C');
            return;
        case Back: { auto p = left(); value.erase(p, cursor-p); cursor = p; break; }
        case Remove: value.erase(cursor, right()-cursor); break;
        case Left: cursor = left(); break;
        case Right: cursor = right(); break;
        case Home: cursor = 0; break;
        case End: cursor = value.size(); break;
        case Letter:
            if (value.size()+insert.size() <= 8192) {
                value.insert(cursor, insert);
                cursor += insert.size();
            }
            break;
        }
        dirty = true;
    }
    // During review, normal engine conversion targets the pending text. Only
    // an explicit confirmation after conversion may reach the application.
    bool converting() const { return inComposition; }
    template<typename Word> void converted(const std::string &commit, const std::string &raw,
                                           bool activeComposition, unsigned count, Word word) {
        inComposition = activeComposition;
        edit(Letter,commit);
        composing = raw;
        for (unsigned i=0; i<count; ++i) composing += " " + std::to_string(i+1) + word(i);
    }
    template<typename Convert>
    bool reviewKey(unsigned key, const std::string &text, bool chinese, Convert convert) {
        if (!reviewing() || key == INK_ESC) return false;
        if (readOnly) return true;
        const bool ascii = text.size() == 1 && text[0] >= 32 && text[0] <= 126;
        const bool command = key == INK_BACK || key == INK_ENTER || key == INK_PREV || key == INK_NEXT;
        if ((converting() && (command || ascii)) ||
            (chinese && ascii && text[0] >= 'a' && text[0] <= 'z')) {
            if (convert(ascii ? unsigned(text[0]) : key)) return true;
        }
        if (converting()) return true;
        if (!alternatives.empty() && (key == INK_PREV || key == INK_NEXT)) {
            selected = (selected + (key == INK_NEXT ? 1 : alternatives.size()-1)) % alternatives.size();
            value = alternatives[selected];
            cursor = value.size();
            dirty = true;
            return true;
        }
        switch (key) {
        case INK_ENTER: edit(Accept); break;
        case INK_BACK: edit(Back); break;
        case INK_DELETE: edit(Remove); break;
        case INK_LEFT: edit(Left); break;
        case INK_RIGHT: edit(Right); break;
        case INK_HOME: edit(Home); break;
        case INK_END: edit(End); break;
        default: if (!text.empty()) edit(Letter, text);
        }
        return true;
    }
    Result poll(uint64_t epoch, bool writable) {
        if (!active()) return {None, {}};
        if (!writable || owner != epoch) {
            cancel();
            return {Cancelled, {}};
        }
        Result result{None, {}};
        result.kind = receive(result.text);
        if (result.kind == Commit) result.permission = std::move(channel);
        if (result.terminal()) cancel();
        return result;
    }
  private:
    Update receive(std::string &text) {
        if (!active()) return None;
        editorChanged = false;
        std::string frame;
        if (!channel || !channel('P', frame)) return Failed;
        if (!frame.empty()) {
            if (frame.size() < 6 || static_cast<unsigned char>(frame[1]) > 100) return Failed;
            size_t at = 2;
            auto read = [&](std::string &field) {
                auto end = frame.find('\0', at);
                if (end == frame.npos || end - at > 8192) return false;
                field.assign(frame, at, end - at);
                at = end + 1;
                return true;
            };
            std::string next, overlay;
            if (!read(view) || !read(hint) || !read(next) || !read(overlay) || (frame[0] != 2 && at != frame.size())) return Failed;
            switch (frame[0]) {
            case 1: if (!review) value = std::move(overlay); break;
            case 2:
                alternatives.clear();
                selected = 0;
                if (at < frame.size()) alternatives.push_back(overlay);
                while (at < frame.size()) {
                    if (alternatives.size() >= 9 || !read(alternatives.emplace_back()) || alternatives.back().empty())
                        return Failed;
                }
                review = true;
                value = std::move(overlay);
                cursor = value.size();
                break;
            case 3:
                text = review ? std::move(value) : std::move(overlay);
                return Commit;
            case 4: return Cancelled;
            default: return Failed;
            }
            level = static_cast<unsigned char>(frame[1]);
            editorChanged = preedit != next;
            preedit = std::move(next);
            dirty = true;
        }
        if (!dirty) return None;
        dirty = false;
        text = display();
        return Preview;
    }
};
