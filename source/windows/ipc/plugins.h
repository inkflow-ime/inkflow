#pragma once
#include "client.h"
#include "../../plugin-client/client.h"
#include <condition_variable>
#include <map>
#include <sstream>
#include <mutex>
#include <chrono>
#include <charconv>

// One transport per focused source. Only its worker touches the pipe. Neither
// an ITfContext nor an editor callback crosses the thread boundary.
class PluginLink {
    using Handle = std::shared_ptr<void>;
    struct Offer {
        unsigned needs{};
        Handle word;
        uint64_t token{};
    };
    struct Transfer {
        uint64_t token{};
        std::string preview, draft, outcome, permit;
        ULONGLONG freshUntil{};
        bool release{}, keyUp{}, confirm{}, failed{}, consumed{};
    };
    struct State {
        HMODULE host{};
        uint64_t source{};
        std::string app;
        std::wstring home;
        std::mutex mutex;
        std::condition_variable wake;
        bool closed{};
        std::string request;
        std::weak_ptr<Transfer> transfer;
        std::map<std::string, Offer> offers;
        Handle server;
        std::string lastSnapshot;
        ULONGLONG expires{};

        bool current(std::string_view revision) const {
            if (revision.size() != 64) return false;
            HANDLE file = CreateFileW((home + L"runtime.conf").c_str(), GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING, 0, nullptr);
            if (file == INVALID_HANDLE_VALUE) return false;
            char header[74];
            DWORD n{};
            bool ok = ReadFile(file, header, sizeof header, &n, nullptr) && n == sizeof header &&
                std::string_view(header, 9) == "revision=" && std::string_view(header + 9, 64) == revision && header[73] == '\n';
            CloseHandle(file);
            return ok;
        }

        // Map the Host's admission word off-thread. The injected DLL never
        // owns a kernel lock, even if the application is suspended mid-edit.
        Handle openGrant(const std::string &name) const {
            if (name.size() != 64 || name.find_first_not_of("0123456789abcdef") != name.npos) return {};
            auto path = home + L"status\\" + std::wstring(name.begin(), name.end()) + L".grant";
            HANDLE file = CreateFileW(path.c_str(), GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING, 0, nullptr);
            if (file == INVALID_HANDLE_VALUE) return {};
            HANDLE mapping = CreateFileMappingW(file, nullptr, PAGE_READWRITE, 0, 0, nullptr);
            CloseHandle(file);
            if (!mapping) return {};
            auto word = MapViewOfFile(mapping, FILE_MAP_WRITE, 0, 0, sizeof(LONG64));
            CloseHandle(mapping);
            return Handle(word, UnmapViewOfFile);
        }
        void refresh(Client &client) {
            auto started = GetTickCount64();
            Frame frame;
            Handle process;
            std::map<std::string, Offer> next;
            if (client.key(host, INK_PIPE_PLUGIN_OFFERS, frame, 0, 0, app) && frame.handled) {
                process = Handle(client.serverProcess(), CloseHandle);
                {
                    std::lock_guard lock(mutex);
                    if (!closed && request.empty() && !offers.empty() && frame.update == lastSnapshot) {
                        server = std::move(process);
                        expires = started + 350;
                        return;
                    }
                }
                std::istringstream input(frame.update);
                std::string revision, line;
                if (std::getline(input, revision) && revision.size() == 64) {
                    while (std::getline(input, line)) {
                        if (line.size() < 3 || line[0] < '0' || line[0] > '3') continue;
                        auto key = line.substr(1);
                        Offer offer{unsigned(line[0] - '0'), {}};
                        if (!key.starts_with("command.")) {
                            auto sep = key.find(' ');
                            if (sep == key.npos) continue;
                            auto number = key.find(' ', sep + 1);
                            if (number == key.npos) continue;
                            auto end = key.data() + key.size();
                            auto parsed = std::from_chars(key.data() + number + 1, end, offer.token);
                            if (parsed.ec != std::errc{} || parsed.ptr != end || !offer.token || (offer.token & 3)) continue;
                            offer.word = openGrant(key.substr(sep + 1, number - sep - 1));
                            if (!offer.word) continue;
                            key.resize(sep);
                        }
                        next.emplace(key + "/" + app + "/" + revision, std::move(offer));
                    }
                }
            }
            std::lock_guard lock(mutex);
            if (request.empty() && !closed) {
                lastSnapshot = std::move(frame.update);
                offers.swap(next);
                server = std::move(process);
                expires = started + 350;
            }
        }
        bool submit(const std::string &spec, unsigned caps, bool invoke,
                    const std::shared_ptr<Transfer> &edit = {}) {
            auto route = edit ? spec.substr(spec.find(' ') + 1) : spec;
            std::unique_lock lock(mutex, std::try_to_lock);
            if (!lock || closed || !request.empty() || GetTickCount64() >= expires) return false;
            auto it = offers.find(route);
            if (it == offers.end() || (caps & it->second.needs) != it->second.needs) return false;
            if (!server || WaitForSingleObject(server.get(), 0) != WAIT_TIMEOUT) return false;
            if (!invoke) return true;
            if (!current(route.substr(route.rfind('/') + 1))) return false;
            if (edit) {
                const auto &grant = it->second;
                auto word = static_cast<volatile LONG64 *>(grant.word.get());
                auto token = static_cast<LONG64>(grant.token);
                // This is the exclusive handoff to the preflighted Host slot.
                // A revoked grant or concurrent programmatic claim loses here.
                if (!word || InterlockedCompareExchange64(word, token | 1 | ((caps & 1) << 1), token) != token)
                    return false;
                edit->token = grant.token;
            } else if (!route.starts_with("command.")) return false;
            transfer = edit;
            request = spec;
            expires = 0;
            wake.notify_one();
            return true;
        }

        bool control(Transfer &t, char op, std::string &data) {
            std::lock_guard lock(mutex);
            if (closed || t.failed) return false;
            if (op == 'W') return !std::exchange(t.consumed, true) &&
                GetTickCount64() < t.freshUntil && current(t.permit);
            if (op == 'P') {
                auto &frame = !t.outcome.empty() ? t.outcome : !t.draft.empty() ? t.draft : t.preview;
                data = std::exchange(frame, {});
                return true;
            }
            if (op == 'U') t.keyUp = true;
            else if (op == 'S') t.release = true;
            else if (op == 'C') t.confirm = true;
            else return false;
            wake.notify_one();
            return true;
        }
        void drive(Client &client, std::weak_ptr<Transfer> task) {
            Frame reply;
            auto active = task.lock();
            if (!active) return;
            auto token = active->token;
            active.reset();
            if (!client.key(host, INK_PIPE_EDIT_ATTACH, reply, token, 0, app) || !reply.handled) return;
            bool terminal = false;
            for (;;) {
                char op = 'P';
                {
                    std::unique_lock lock(mutex);
                    wake.wait_for(lock, std::chrono::milliseconds(terminal ? 100 : 10), [&] {
                        auto t = task.lock();
                        return closed || !t || (!terminal && (t->keyUp || t->release || t->confirm));
                    });
                    auto t = task.lock();
                    if (!t || closed) return;
                    if (terminal && (t->permit.empty() || t->consumed)) return;
                    if (terminal) op = 'V';
                    else if (std::exchange(t->keyUp, false)) op = 'U';
                    else if (std::exchange(t->release, false)) op = 'S';
                    else if (std::exchange(t->confirm, false)) op = 'C';
                }
                Frame frame;
                if (!client.key(host, INK_PIPE_EDIT_CONTROL, frame, 0, 0, app, std::string(1, op)) ||
                    !frame.handled) return;
                auto &value = frame.update;
                if (value.empty()) continue;
                std::lock_guard lock(mutex);
                auto t = task.lock();
                if (!t || closed) return;
                if (op == 'V') {
                    t->permit = std::move(value);
                    t->freshUntil = GetTickCount64() + 350;
                }
                else if (value[0] == 1) t->preview = std::move(value);
                else if (value[0] == 2) {
                    t->preview.clear();
                    t->draft = std::move(value);
                } else {
                    if (value[0] == 3 && value.size() >= 70) {
                        t->permit = value.substr(value.size() - 64);
                        t->freshUntil = GetTickCount64() + 350;
                        value.resize(value.size() - 64);
                    } else if (value[0] != 4) return;
                    terminal = true;
                    t->outcome = std::move(value);
                }
            }
        }
        void run() {
            Client client;
            client.source = source;
            for (;;) {
                refresh(client);
                std::unique_lock lock(mutex);
                wake.wait_for(lock, std::chrono::milliseconds(150), [&] {return closed || !request.empty();});
                if (closed) return;
                if (request.empty()) continue;
                auto spec = std::exchange(request, {});
                auto task = transfer;
                offers.clear();
                lock.unlock();
                if (spec.starts_with("command.")) {
                    Frame result;
                    if (!client.key(host, INK_PIPE_PLUGIN_COMMAND, result, 0, 0, app, spec) || !result.handled)
                        OutputDebugStringW(L"InkFlow: command rejected or disconnected\n");
                } else {
                    drive(client, task);
                    client.reset();
                    std::lock_guard done(mutex);
                    if (auto t = task.lock()) {
                        t->failed = t->outcome.empty() || t->outcome.front() != 4;
                    }
                }
            }
        }
    };
    std::shared_ptr<State> state;
    static DWORD WINAPI pump(void *param) {
        HMODULE pin;
        {
            std::unique_ptr<std::shared_ptr<State>> owner(static_cast<std::shared_ptr<State> *>(param));
            auto &s = **owner;
            pin = s.host;
            try { s.run(); } catch (...) {
                std::lock_guard lock(s.mutex);
                s.closed = true;
            }
        }
        FreeLibraryAndExitThread(pin, 0);
    }
  public:
    ~PluginLink() { reset(); }
    void reset() {
        if (auto s = std::exchange(state, {})) {
            std::lock_guard lock(s->mutex);
            s->closed = true;
            s->wake.notify_one();
        }
    }
    void bind(HMODULE module, uint64_t source, const std::string &app) {
        if (state && state->source == source) return;
        reset();
        if (!source) return;
        auto s = std::make_shared<State>();
        wchar_t root[4096];
        auto n = GetEnvironmentVariableW(L"LOCALAPPDATA", root, ARRAYSIZE(root));
        if (!n || n >= ARRAYSIZE(root)) return;
        s->home = std::wstring(root) + L"\\InkFlow\\studio\\";
        s->source = source;
        s->app = app;
        auto arg = std::make_unique<std::shared_ptr<State>>(s);
        // A TIP may be unloaded immediately after focus loss. Release this
        // pin from the worker itself without joining on the application thread.
        if (!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                                reinterpret_cast<LPCWSTR>(module), &s->host)) return;
        auto raw = arg.release();
        auto thread = CreateThread(nullptr, 0, pump, raw, 0, nullptr);
        if (!thread) {
            delete raw;
            FreeLibrary(s->host);
            return;
        }
        CloseHandle(thread);
        state = std::move(s);
    }
    bool route(const std::string &route, unsigned caps, bool command) {
        return state && state->submit(route, caps, command);
    }
    EditChannel connect(unsigned caps) {
        return [s = state, t = std::make_shared<Transfer>(), caps](char op, std::string &data) {
            return s && (op == 'B' ? s->submit(data, caps, true, t) : s->control(*t, op, data));
        };
    }
};

