#pragma once
#include "input.h"
#include "../engine/routing.h"
#include <algorithm>
#include <utility>
#include <string_view>
#include <map>
#include <filesystem>
#include <charconv>
#include <fstream>
#include <sstream>
#ifdef _WIN32
#include <windows.h>
#else
#include <fcntl.h>
#include <sys/file.h>
#include <unistd.h>
#endif
#include <string>

// Check local candidate results promptly, then back off for slower jobs.
// No timer runs when the core has no pending work.
struct CandidatePoll {
    unsigned polls = 0;
    unsigned next(bool polling) {
        if (!polling) polls = 0;
        return polls++ < 4 ? 11 : 40;
    }
};

inline std::string resolveBinding(const std::string &name, const std::string &app, const std::string &revision, std::string &route) {
    if (name.starts_with("command.") || name.starts_with("press.") || name.starts_with("hold.") || name.starts_with("toggle.")) {
        route = name + "/" + app + "/" + revision;
        return name.substr(0, name.find('.'));
    }
    return name;
}

using BindingMap = std::map<std::string, std::string>;
// All platform adapters consume one immutable publication. Never merge
// individual fields from independent opens of runtime.conf.
struct RuntimeBindings {
    BindingMap rules, keys;
    std::string revision;
    uint64_t stamp{};
    BindingMap dynamic;
    std::string target;
    unsigned actionKey(const std::string &app,const std::string &name) const {
        return stamp && app==target ? actionNumber(name) : 0;
    }
    void update(const std::string &app,const char *wire) {
        std::string_view data(wire ? wire : "");
        uint64_t next=0;
        if (revision.size()==64 && data.size()>65 && data[64]=='\n' && data.starts_with(revision)) {
            data.remove_prefix(65);
            auto [end, error]=std::from_chars(data.data(),data.data()+data.size(),next);
            if (error!=std::errc{} || end==data.data()+data.size() || *end!='\n') next=0;
            else data.remove_prefix(end-data.data()+1);
        }
        if (next==stamp && app==target) return;
        stamp=next;
        target=app;
        dynamic.clear();
        for(auto prefix:{"before.","initial.","feedback."}) rules.erase(prefix+app);
        if (!stamp) return;
        std::istringstream input{std::string(data)};
        std::string line;
        while (std::getline(input,line)) {
            auto split=line.find('=');
            if (split==std::string::npos) continue;
            auto name=line.substr(0,split), value=line.substr(split+1);
            if (name.starts_with("key.")) {
                auto &dest=dynamic[name.substr(4)];
                if (!dest.empty()) dest+=",";
                dest+=value;
            } else if(name=="initial"||name=="before"||name=="feedback") rules[name+"."+app]=value;
        }
    }
    BindingMap effective() const {
        if (!stamp) return keys;
        BindingMap map=dynamic;
        if (auto it=keys.find("pending"); it!=keys.end()) map["pending"]=it->second;
        return map;
    }
    unsigned feedback(const std::string &app) const {
        auto it = rules.find("feedback." + app);
        if (!stamp || app!=target) return 0;
        return it != rules.end() && it->second.size() == 1 && it->second[0] >= '0' &&
               it->second[0] <= '3' ? it->second[0] - '0' : 0;
    }
    unsigned beforeCursor(const std::string &app) const {
        auto it = rules.find("before." + app);
        if (!stamp || app!=target) return 0;
        if (it == rules.end() || it->second.size() > 3) return 0;
        unsigned n = 0;
        for (char c : it->second) {
            if (c < '0' || c > '9') return 0;
            n = n * 10 + (c - '0');
        }
        return n <= 256 ? n : 0;
    }
    bool claims(const std::string &app, unsigned code, unsigned position = 0) const {
        if (code >= 256 && code < 0x1000000) return false;
        auto it = rules.find("initial." + app);
        if (!stamp || app!=target) return 0;
        return it != rules.end() &&
               (it->second.find("," + std::to_string(code & 0xffffff) + ",") != std::string::npos ||
                (position && position <= 0x1ff && it->second.find("," + std::to_string(0x110000 + position) + ",") != std::string::npos));
    }
    bool read(const std::string &data, auto verify) {
        if (data.size() > 4800000 || !data.starts_with("revision=") ||
            data.find('\n') != 73 || !data.ends_with("\ncomplete=1\n") || !verify(data))
            return false;
        std::istringstream stream(data);
        RuntimeBindings next;
        std::string line;
        while (std::getline(stream, line)) {
            if (line == "complete=1") {
                if (stream.peek() != std::char_traits<char>::eof() || next.revision.size() != 64 || !next.rules.contains("catalog") ||
                    !next.rules.contains("extensions") || !next.rules.contains("pipeline") || !next.rules.contains("ui_language") || !next.keys.contains("pending"))
                    return false;
                const auto &lang = next.rules.at("ui_language");
                const auto &pending = next.keys.at("pending");
                if ((lang != "en" && lang != "zh-CN" && lang != "zh-TW") ||
                    (pending != "raw" && pending != "finish" && pending != "cancel")) return false;
                next.rules.erase("catalog");
                next.rules.erase("pipeline");
                next.rules.erase("extensions");
                next.rules.erase("priorities");
                if (next.rules["input_api"]!="1") return false;
                next.rules.erase("input_api");
                next.rules.erase("input");
                *this = std::move(next);
                return true;
            }
            auto eq = line.find('=');
            if (eq == std::string::npos || !eq) return false;
            auto name = line.substr(0, eq);
            auto value = line.substr(eq + 1);
            if (name == "revision") {
                if (!next.revision.empty()) return false;
                next.revision = value;
            } else if (name.starts_with("key.")) {
                if (!next.keys.emplace(name.substr(4), value).second) return false;
            } else if (!next.rules.emplace(name, value).second) return false;
        }
        return false;
    }
};

struct DeleteConfirmation {
    uint64_t token{}, until{};
    bool confirm(uint64_t page, uint64_t nowMs) {
        if (page && page == token && nowMs < until) {
            token = 0;
            return true;
        }
        token = page;
        until = nowMs + 2500;
        return false;
    }
};

inline bool validAppId(std::string_view app) {
#ifdef _WIN32
    if (app.ends_with(".exe") || app.empty() || app.size() > 128) return false;
    return std::all_of(app.begin(), app.end(), [](unsigned char c) {
        return c >= 128 || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') ||
               c == '.' || c == '_' || c == '-';
    });
#else
    return !app.empty() && app.size() <= 128 &&
           app.find_first_not_of("abcdefghijklmnopqrstuvwxyz0123456789._-") == std::string_view::npos;
#endif
}

// A settings edit and a change to remembered modes are independent.
// Never replace unreadable memory with the choices from just this process.
// Serialize read/merge/replace with CLI resets. An input thread never waits
// for a writer or creates a stale lock after a crash.
class ModeWriteGuard {
#ifdef _WIN32
    HANDLE file = INVALID_HANDLE_VALUE;
    OVERLAPPED offset{};
#else
    int file = -1;
#endif
public:
    bool acquire(const std::filesystem::path &path) {
#ifdef _WIN32
        file = CreateFileW(path.c_str(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                           nullptr, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        return file != INVALID_HANDLE_VALUE && LockFileEx(file, LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
                                                          0, MAXDWORD, MAXDWORD, &offset);
#else
        file = ::open(path.c_str(), O_CREAT | O_CLOEXEC | O_RDWR | O_NOFOLLOW, 0600);
        return file >= 0 && ::flock(file, LOCK_EX | LOCK_NB) == 0;
#endif
    }
    ~ModeWriteGuard() {
#ifdef _WIN32
        if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
#else
        if (file >= 0) ::close(file);
#endif
    }
};

class ModeMemory {
    using Path = std::filesystem::path;
    std::filesystem::file_time_type stamp{};
    bool loaded{}, present{};
    AppModes modes;
    bool refresh(const Path &file) {
        std::error_code ec;
        auto time = std::filesystem::last_write_time(file, ec);
        const bool exists = !ec;
        if (ec && ec != std::errc::no_such_file_or_directory) return false;
        if (loaded && present == exists && stamp == time) return true;
        AppModes next;
        if (exists) {
            if (std::filesystem::file_size(file, ec) > 256 * 144 || ec) return false;
            std::ifstream input(file);
            std::string line;
            while (std::getline(input, line)) {
                auto eq = line.find('=');
                if (!eq || eq > 128) return false;
                auto name = line.substr(0, eq), value = line.substr(eq + 1);
                if (!validAppId(name) ||
                    (value != "process" && value != "passthrough") || next.size() >= 256 ||
                    !next.emplace(name, value).second) return false;
            }
            if (!input.eof() || input.bad()) return false;
        }
        modes.swap(next);
        loaded = true;
        present = exists;
        stamp = time;
        ++revision;
        return true;
    }
  public:
    uint64_t revision{};
    bool reload(const Path &file) {
        auto before = revision;
        return refresh(file) && revision != before;
    }
    bool preferred(const ModeRule &rule, const std::string &app) const {
        return rule.preferred(modes, app);
    }
    bool save(const Path &file, const std::string &app, bool passthrough, auto write) {
        ModeWriteGuard guard;
        if (!validAppId(app) || !guard.acquire(file.parent_path() / "modes.lock") || !refresh(file)) return false;
        auto next = modes;
        if (next.size() >= 256 && !next.count(app)) next.erase(next.begin());
        next[app] = passthrough ? "passthrough" : "process";
        if (next == modes) return true;
        std::string text;
        for (const auto &[name, value] : next)
            text += name + "=" + value + "\n";
        if (!write(text)) return false;
        loaded = false;
        return refresh(file);
    }
};

inline bool matchesCloser(uint32_t code, std::string_view right) {
    return (code == ')' && right == "）") ||
           (code == ']' && (right == "】" || right == "〗")) ||
           (code == '>' && (right == "》" || right == "〉")) ||
           (code == '"' && (right == "”" || right == "』")) ||
           ((code == 39 || code == '}') && (right == "’" || right == "」"));
}

// Store only the last eligible conversion. Native callers must still match the
// actual selection and adjacent text immediately before a destructive edit.
struct Reselection {
    std::string keys, word;
    unsigned end = 0;
    uint64_t expires = 0;
    bool selecting = false;

    bool valid(bool enabled, uint64_t now) const {
        return enabled && !word.empty() && now <= expires;
    }
    bool restore(InkFrame &frame, uint64_t now) {
        if (!frame.handled || *frame.commit || !frame.count || keys != frame.raw) return false;
        selecting = true;
        expires = now + 30000000;
        return true;
    }
    bool partial(bool composing, bool committed) const {
        return selecting && composing == committed;
    }
};
