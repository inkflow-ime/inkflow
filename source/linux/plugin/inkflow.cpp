#include <fcitx/addonmanager.h>
#include <fcitx/addonfactory.h>
#include <fcitx/inputmethodengine.h>
#include <fcitx/instance.h>
#include <fcitx/inputcontext.h>
#include <fcitx/inputcontextmanager.h>
#include <fcitx/inputcontextproperty.h>
#include <fcitx/inputpanel.h>
#include <fcitx/candidatelist.h>
#include <fcitx/text.h>
#include <fcitx-utils/standardpaths.h>
#include <fcitx-utils/capabilityflags.h>
#include <fcitx-utils/dbus/servicewatcher.h>
#include <fcitx-utils/dbus/bus.h>
#include <fcitx-utils/event.h>
#include <fcitx-utils/unixfd.h>
#include <fcitx-module/dbus/dbus_public.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <unistd.h>
#include <spawn.h>
#include <fcntl.h>
#include <dlfcn.h>
#include <charconv>
#include <algorithm>
#include <filesystem>
#include <functional>
#include <iostream>
#include <iomanip>
#include <memory>
#include <optional>
#include <string>
#include <sstream>
#include <vector>
#include "../../core/input.h"
#include "shortcuts.h"
#include "applications.h"
#include "focus.h"
#include "../../bindings/generated/panel.h"
#include "health.h"
#include "../plugin/review.h"
#include <fcitx/surroundingtext.h>
#include <fcitx-utils/utf8.h>
#include <fcitx/action.h>
#include <fcitx/statusarea.h>
#include <fcitx/userinterfacemanager.h>
#include <array>
using namespace fcitx;
using std::string;
namespace {
constexpr auto path = "/org/gnome/Shell/Extensions/InkFlow";
constexpr auto iface = "org.gnome.Shell.Extensions.InkFlow";
constexpr auto control = "/org/fcitx/Fcitx5/InkFlow";
constexpr int slotsize = PANEL_W * PANEL_H * 4 + PANEL_SLOT_PADDING;
const bool trace = std::getenv("INKFLOW_PRIVATE_TEST") != nullptr;
void logTest(const string &s) {
    if (trace)
        std::cerr << "[InkFlow] " << s << '\n';
}
string basePath() {
    Dl_info info{};
    if (!dladdr((void *)&basePath, &info))
        return {};
    return std::filesystem::path(info.dli_fname).parent_path().parent_path().string();
}
struct State final : InputContextProperty {
    InputRouter router;
    InkSession *core = nullptr;
    Applications::Choice choice;
    AppIdentity identity;
    bool url = false, history = false;
    uint64_t epoch = 0;
    uint64_t token = 0;
    uint32_t view = 0, offset = 0, selected = 0, count = 5, caret = 0, focusEnd = 0;
    bool hasNext = false;
    bool composing = false, transient = false;
    std::optional<unsigned> offerCursor;
    std::optional<EditDraft::Result> delivery;
    string raw, shown, pendingClosers, panelData, schemeStatus;
    uint32_t buttons = 0;
    Reselection recall;
    struct Replacement {
        string text;
        uint64_t receipt;
        bool removing;
    };
    std::optional<Replacement> replacement;
    Rect preeditOrigin;
    double originScale = 0;
    bool originRelative = false;
    std::vector<string> rows, notes;
    uint32_t tool = 0;
    uint64_t continuation[2]{};
    unsigned paging() const {
        if (rows.empty())
            return 0;
        return (offset ? 1u : 0u) | (hasNext ? 2u : 0u);
    }
    bool custom = false, waiting = false, suspended = false, chinese = true;
    std::array<uint32_t, PANEL_MAX_CANDIDATES> actions{};
    KeySym tap = FcitxKey_None;
    uint64_t tapTime = 0;
    DeleteConfirmation removal;
    std::unique_ptr<EventSourceTime> retire;
    void retireLater(Instance *inst) {
        if (!core)
            return;
        if (!retire)
            retire = inst->eventLoop().addTimeEvent(CLOCK_MONOTONIC, now(CLOCK_MONOTONIC), 1000,
                                                    [this](EventSourceTime *, uint64_t) {
                                                        ink_idle(core);
                                                        return true;
                                                    });
        retire->setNextInterval(30000000);
        retire->setOneShot();
    }
    void keep() {
        if (retire)
            retire->setEnabled(false);
    }
    ~State() override { ink_session_free(core); }
    void update(const InkFrame &frame) {
        tool = frame.tool;
        std::copy_n(frame.continuation, 2, continuation);
        token = frame.token;
        url = frame.url;
        chinese = frame.chinese;
        std::copy_n(frame.actions, actions.size(), actions.begin());
        transient = frame.transient;
        composing = frame.composing;
        raw = frame.raw;
        shown = frame.display;
        caret = frame.caret;
        focusEnd = frame.focus_end;
        count = frame.page_size;
        offset = frame.offset;
        hasNext = frame.has_next;
        selected = frame.selected;
        rows.clear();
        notes.clear();
        panelData = frame.panel;
        buttons = frame.button_count;
        schemeStatus = frame.status;
        for (uint32_t i = 0; i < frame.count; ++i) {
            rows.emplace_back(frame.words[i]);
            notes.emplace_back(frame.annotations[i]);
        }
    }
    void clear() {
        delivery.reset();
        replacement.reset();
        tap = FcitxKey_None;
        removal = {};
        recall = {};
        router.resetStream();
        url = history = false;
        ink_clear(core);
        tool = buttons = 0;
        schemeStatus.clear();
        rows.clear();
        notes.clear();
        actions.fill(0);
        panelData.clear();
        transient = composing = false;
        offerCursor.reset();
        raw.clear();
        shown.clear();
        pendingClosers.clear();
        token = 0;
        offset = selected = view = caret = focusEnd = 0;
        hasNext = false;
        custom = waiting = suspended = false;
        preeditOrigin = Rect();
    }
};
struct Entry final : CandidateWord {
    std::function<void(InputContext *)> pick;
    Entry(string label, decltype(pick) cb)
        : CandidateWord(Text(std::move(label))), pick(std::move(cb)) {}
    void select(InputContext *ic) const override {
        auto cb = pick;
        cb(ic);
    }
};
// Fcitx owns the native window, but the decoder owns the page and its indices.
class PageList final : public CommonCandidateList {
    unsigned directions;
    std::function<void(unsigned)> turn;
  public:
    PageList(unsigned mask, std::function<void(unsigned)> cb)
        : directions(mask), turn(std::move(cb)) {}
    bool hasPrev() const override { return directions & 1; }
    bool hasNext() const override { return directions & 2; }
    bool usedNextBefore() const override { return hasPrev(); }
    // Publishing the new list may destroy this one before the callback returns.
    void prev() override {
        if (hasPrev()) {
            auto cb = turn;
            cb(INK_PREV);
        }
    }
    void next() override {
        if (hasNext()) {
            auto cb = turn;
            cb(INK_NEXT);
        }
    }
};
bool secret(InputContext *ic) {
    auto f = ic->capabilityFlags();
    return f.test(CapabilityFlag::Password) || f.test(CapabilityFlag::Sensitive) ||
           f.test(CapabilityFlag::Disable);
}
Applications::Field fieldFor(InputContext *ic) {
    using Field = Applications::Field;
    using F = CapabilityFlag;
    auto flags = ic->capabilityFlags();
    if (secret(ic))
        return Field::Private;
    if (flags.test(F::Digit) || flags.test(F::Number) || flags.test(F::Dialable) ||
        flags.test(F::Date) || flags.test(F::Time))
        return Field::Number;
    if (flags.test(F::Email) || flags.test(F::Url))
        return Field::Address;
    return flags.test(F::Terminal) ? Field::Terminal : Field::Text;
}
bool saveModes(const string &text) {
    return StandardPaths::global().safeSave(
        StandardPathsType::Data, "inkflow-studio/modes.conf",
        [&](int fd) { return ::write(fd, text.data(), text.size()) == (ssize_t)text.size(); });
}
class Engine final : public InputMethodEngineV3 {
    Instance *inst;
    Shortcuts shortcuts;
    EditDraft pluginTask;
    std::optional<unsigned> taskCursor;
    unsigned taskKey = 0;
    std::unordered_set<unsigned> commandKeys;
    ActionGesture gesture;
    CandidatePoll candidatePoll;
    std::unique_ptr<EventSourceTime> taskTimer, holdTimer, serviceTimer;
    string base = basePath();
    Applications applications{base};
    const char *tr(const char *cn, const char *tw, const char *en) const {
        return applications.tr(cn, tw, en);
    }
    bool privateMode = false;
    std::unique_ptr<InkRuntime, decltype(&ink_runtime_free)> runtime{
        ink_runtime_new((base + "/resources").c_str(), base.c_str(), (base + "-user").c_str()),
        ink_runtime_free};
    SimpleInputContextPropertyFactory<State> props;
    TrackableObjectReference<InputContext> active;
    std::vector<std::unique_ptr<HandlerTableEntry<EventHandler>>> watches;
    dbus::Bus *bus = nullptr;
    std::unique_ptr<dbus::ServiceWatcher> watcher;
    std::unique_ptr<dbus::ServiceWatcherEntry> watchShell, watchKwin;
    std::unique_ptr<dbus::Slot> object, binding, frame;
    string shell, renderer = "auto", backend = "native";
    string kwin;
    DesktopFocus desktop;
    struct Prepared {
        string backend;
        pid_t pid = -1;
        UnixFD socket, pool;
        std::unique_ptr<EventSourceIO> io;
        bool ready = false;
    };
    std::unique_ptr<Prepared> pending;
    std::unique_ptr<EventSourceTime> handover;
    uint32_t counter = 0, rendering = 0, uploading = 0, current = 0, queued = 0, lastRequested = 0;
    bool workerReady = false, bound = false, bindingNow = false, extensionAvailable = false;
    Health health;
    uint64_t lastBind = 0, keyTime = 0, frameTime = 0, lastRestart = 0;
    uint32_t timedView = 0, backoff = 0, feedbackView = 0;
    bool recovering = false;
    pid_t pid = -1;
    UnixFD socket, pool;
    std::unique_ptr<EventSourceIO> io;
    std::unique_ptr<EventSourceTime> deadline, idle, retry, startup, reap, resume, rebind;
    std::vector<pid_t> exiting;
    State *state(InputContext *ic) { return ic->propertyFor(&props); }
    uint32_t nextView() {
        if (++counter == 0) ++counter;
        return counter;
    }
    bool valid(InputContext *ic) {
        return ic && active.get() == ic && ic->hasFocus() && !secret(ic) &&
               inst->inputMethod(ic) == "inkflow";
    }
    bool runeTarget(InputContext *ic) {
        return renderer != "native" && !recovering && valid(ic) &&
               !state(ic)->choice.nativePanel && ic->cursorRect().height() > 0 &&
               ic->capabilityFlags().test(CapabilityFlag::Preedit);
    }
    bool canDraw(InputContext *ic) {
        return bound && workerReady && runeTarget(ic);
    }
    bool writeWorker(const string &str) {
        return socket.fd() >= 0 && send(socket.fd(), str.data(), str.size(),
                                        MSG_NOSIGNAL | MSG_DONTWAIT) == (ssize_t)str.size();
    }
    static void arm(EventSourceTime *timer, uint64_t us) {
        timer->setNextInterval(us);
        timer->setOneShot();
    }
    void hide(uint32_t committed = 0) {
        timedView = 0;
        if (!recovering)
            arm(idle.get(), 30000000);
        queued = current = lastRequested = 0;
        if (deadline)
            deadline->setEnabled(false);
        if (bound && !shell.empty()) {
            if (committed && committed == feedbackView) {
                auto finish = bus->createMethodCall(shell.c_str(), path, iface, "Commit");
                finish << committed;
                finish.send();
            }
            feedbackView = 0;
            auto m = bus->createMethodCall(shell.c_str(), path, iface, "Hide");
            m.send();
        }
        if (workerReady)
            writeWorker("H");
    }
    void suspendPanel(uint32_t view) {
        auto *ic = active.get();
        if (!view || !valid(ic)) return;
        auto *s = state(ic);
        if (!s->custom || s->view != view || s->rows.empty()) return;
        // Invalidate queued frames and clicks, but leave the engine page, token
        // and client preedit intact. Do not expose a fallback list on movement.
        s->suspended = true;
        s->custom = s->waiting = false;
        s->view = nextView();
        s->preeditOrigin = Rect();
        ic->inputPanel().setCustomInputPanelCallback(nullptr);
        ic->inputPanel().setCandidateList(nullptr);
        hide();
    }
    // Leave preedit strictly for the spelling. While Rune or the caret is
    // unavailable, Fcitx owns the candidate list. Reclaim only the latest
    // focused view, outside the cursor and D-Bus callbacks.
    void resumePanel() {
        auto *ic = active.get();
        if (!canDraw(ic))
            return;
        auto *s = state(ic);
        if (pluginTask.active() && pluginTask.custom()) {
            taskPreview(ic, pluginTask.display());
            return;
        }
        if (!s->waiting || !s->view || s->rows.empty())
            return;
        const auto view = s->view;
        auto ref = ic->watch();
        s->waiting = false;
        ic->inputPanel().setCandidateList(nullptr);
        ic->updateUserInterface(UserInterfaceComponent::InputPanel, true);
        if (ref.get() && valid(ic) && state(ic)->view == view)
            publish(ic);
    }
    void retryBind() {
        auto *ic = active.get();
        if (!bound && workerReady && !recovering && !shell.empty() && valid(ic) &&
            state(ic)->waiting && !rebind->isEnabled())
            arm(rebind.get(), 1600000);
    }
    void fallback(bool transient = true) {
        auto *ic = active.get();
        hide();
        if (!valid(ic))
            return;
        auto *s = state(ic);
        if (!s->custom)
            return;
        if (pluginTask.reviewing()) { cancel(ic); return; }
        s->waiting = transient;
        s->custom = false;
        ic->inputPanel().setCustomInputPanelCallback(nullptr);
        auto ref = ic->watch();
        ic->updatePreedit();
        if (!ref.get() || !valid(ic))
            return;
        ic->updateUserInterface(UserInterfaceComponent::InputPanel);
        health.fallback++;
        logTest("standard fallback");
    }
    // Disable the source inside its callback, destroy it on the next event-loop turn.
    void recover(bool manual = false) {
        if (recovering)
            return;
        recovering = true;
        if (io)
            io->setEnabled(false);
        startup->setEnabled(false);
        fallback();
        bound = workerReady = false;
        if (!manual)
            ++health.failures;
        unsigned delay = manual ? 1u : (250000u << std::min(5u, backoff++));
        arm(retry.get(), delay);
    }
    void rest() {
        auto *ic = active.get();
        if (ic) {
            auto *s = state(ic);
            if (s->composing || !s->pendingClosers.empty() || s->custom ||
                s->waiting || pluginTask.active())
                return; // hide() rearms the timer after selection or editing.
            ink_idle(s->core);
        }
        if (rendering || uploading || queued) {
            arm(idle.get(), 30000000);
            return;
        }
        retry->setEnabled(false);
        recovering = false;
        backoff = 0;
        dropWorker(true);
        logTest("idle caches released");
    }
    void retire(pid_t child, bool graceful) {
        if (child > 0 && waitpid(child, nullptr, WNOHANG) == 0) {
            if (!graceful)
                kill(child, SIGKILL);
            exiting.push_back(child);
            arm(reap.get(), 100000);
        }
    }
    void discardPending() {
        if (!pending)
            return;
        handover->setEnabled(false);
        retire(pending->pid, false);
        pending.reset();
    }
    void dropWorker(bool idleExit = false) {
        discardPending();
        if (bound && !shell.empty()) {
            auto release = bus->createMethodCall(shell.c_str(), path, iface, "Release");
            release.send();
        }
        // A healthy idle panel exits on socket EOF; only force termination on
        // a fault, a pending GPU command, or plugin unload.
        const bool graceful = idleExit && workerReady && !rendering;
        startup->setEnabled(false);
        rebind->setEnabled(false);
        io.reset();
        socket.give(-1);
        pool.give(-1);
        workerReady = false;
        bound = false;
        bindingNow = false;
        lastBind = 0;
        rendering = uploading = queued = current = lastRequested = 0;
        frame.reset();
        binding.reset();
        retire(pid, graceful);
        pid = -1;
        backend = "native";
    }
    // A mode switch happens between compositions. Hide the previous
    // surface and cancel its outstanding callbacks before changing backends.
    void syncRenderer() {
        auto next = applications.renderer();
        if (next == renderer)
            return;
        hide();
        retry->setEnabled(false);
        recovering = false;
        backoff = 0;
        dropWorker(true);
        renderer = next;
    }
    // Shell availability and focus alone must not wake a sleeping renderer.
    void start(bool demand = false) {
        auto *ic = active.get();
        if (!valid(ic) || state(ic)->choice.nativePanel ||
            (!demand && !state(ic)->waiting && !pluginTask.active()))
            return;
        if (renderer == "native" || recovering || pid > 0 || !bus || shell.empty())
            return;
        if (!idle->isEnabled())
            arm(idle.get(), 30000000);
        const char *mode = renderer == "auto" ? "--auto" :
                           renderer == "cpu" ? "--static" : nullptr;
        if (!spawn(mode, pid, socket, pool))
            return recover();
        backend = renderer == "gpu" ? "gpu" : "cpu";
        arm(startup.get(), 8000000);
        logTest("worker spawned");
        listenWorker();
    }
    bool spawn(const char *mode, pid_t &pid, UnixFD &socket, UnixFD &pool) {
        int fd = memfd_create("inkflow", MFD_CLOEXEC | MFD_ALLOW_SEALING);
        if (fd < 0)
            return false;
        pool = UnixFD::own(fd);
        if (ftruncate(fd, slotsize * PANEL_SLOTS) < 0 ||
            fcntl(fd, F_ADD_SEALS, F_SEAL_SHRINK | F_SEAL_GROW) < 0)
            return false;
        int fds[2];
        if (socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, fds) < 0)
            return false;
        socket = UnixFD::own(fds[0]);
        UnixFD child = UnixFD::own(fds[1]);
        UnixFD ipc(child.fd(), 10), buf(fd, 10);
        posix_spawn_file_actions_t actions;
        posix_spawn_file_actions_init(&actions);
        posix_spawn_file_actions_adddup2(&actions, ipc.fd(), 3);
        posix_spawn_file_actions_adddup2(&actions, buf.fd(), 4);
        posix_spawn_file_actions_addclosefrom_np(&actions, 5);
        string exe = base + "/lib/inkflow-panel";
        char *argv[] = {exe.data(), const_cast<char *>("--fcitx-child"),
                        const_cast<char *>(mode), nullptr};
        int result = posix_spawn(&pid, exe.c_str(), &actions, nullptr, argv, environ);
        posix_spawn_file_actions_destroy(&actions);
        if (result) {
            pid = -1;
            return false;
        }
        return true;
    }
    // A new process lets the old graphics driver and its mappings go away
    // completely. It does not receive typed text or own Shell until READY.
    void prefer(const string &wanted) {
        if (renderer != "auto" || recovering || !workerReady)
            return;
        if (pending && wanted == pending->backend)
            return;
        discardPending();
        if (wanted == backend)
            return;
        auto next = std::make_unique<Prepared>();
        next->backend = wanted;
        if (!spawn(wanted == "cpu" ? "--prepare-cpu" : "--prepare-gpu",
                   next->pid, next->socket, next->pool))
            return;
        pending = std::move(next);
        pending->io = inst->eventLoop().addIOEvent(
            pending->socket.fd(), IOEventFlags{IOEventFlag::In, IOEventFlag::Hup, IOEventFlag::Err},
            [this](EventSourceIO *source, int fd, IOEventFlags) {
                char buf[32];
                const auto n = recv(fd, buf, sizeof buf, MSG_DONTWAIT);
                if (n < 0 && (errno == EINTR || errno == EAGAIN))
                    return true;
                pending->ready = n == 5 && string(buf, 5) == "READY";
                source->setEnabled(false);
                // Do not destroy an IO event source inside its own callback.
                arm(handover.get(), 1);
                return true;
            });
        arm(handover.get(), 8000000);
    }
    void swapReady() {
        if (!pending || !pending->ready || recovering || renderer != "auto") {
            discardPending();
            return;
        }
        auto next = std::move(pending);
        next->io.reset();
        auto *ic = active.get();
        if (valid(ic) && !state(ic)->suspended && !state(ic)->rows.empty() && !state(ic)->choice.nativePanel) {
            // After Bind, resumePanel will publish only the newest focused page.
            state(ic)->waiting = true;
            state(ic)->custom = false;
            ic->inputPanel().setCustomInputPanelCallback(nullptr);
        }
        deadline->setEnabled(false);
        timedView = 0;
        dropWorker(true);
        pid = next->pid;
        socket = std::move(next->socket);
        pool = std::move(next->pool);
        backend = next->backend;
        listenWorker();
        receive("READY");
        if (workerReady)
            writeWorker("LIVE");
    }
    void listenWorker() {
        io = inst->eventLoop().addIOEvent(
            socket.fd(), IOEventFlags{IOEventFlag::In, IOEventFlag::Hup, IOEventFlag::Err},
            [this](EventSourceIO *, int fd, IOEventFlags) {
                char data[65536];
                ssize_t n = recv(fd, data, sizeof data, MSG_DONTWAIT);
                if (n <= 0) {
                    if (n < 0 && (errno == EINTR || errno == EAGAIN))
                        return true;
                    recover();
                    return true;
                }
                receive(string(data, n));
                return true;
            });
    }
    void bind() {
        if (recovering || !workerReady || shell.empty() || bound || bindingNow)
            return;
        if (now(CLOCK_MONOTONIC) - lastBind < 1500000)
            return;
        lastBind = now(CLOCK_MONOTONIC);
        auto m = bus->createMethodCall(shell.c_str(), path, iface, "Bind");
        string name = "/proc/self/fd/" + std::to_string(pool.fd());
        UnixFD fd = UnixFD::own(open(name.c_str(), O_RDONLY | O_CLOEXEC));
        if (fd.fd() < 0)
            return;
        m << fd;
        bindingNow = true;
        binding = m.callAsync(2000000, [this](dbus::Message &answer) {
            bindingNow = false;
            bound = !answer.isError() && answer.sender() == shell;
            extensionAvailable = bound;
            logTest(bound ? "extension bound" : "bind unavailable " + answer.errorName());
            if (bound) {
                rebind->setEnabled(false);
                arm(resume.get(), 1);
            } else {
                retryBind();
            }
            return true;
        });
        if (!binding) {
            bindingNow = false;
            retryBind();
        }
    }
    // On GNOME's IBus path, a scrolling text view may report the end
    // of the unscrolled preedit, even beyond the monitor. Use the insertion
    // point for the current line, captured before updatePreedit(). Reset on
    // a wrap, coordinate change, commit, focus change or cancellation.
    Rect anchorRect(InputContext *ic) {
        auto r = ic->cursorRect();
        auto *s = state(ic);
        if (ic->frontendName() != "ibus" || !s->composing || r.height() <= 0)
            return r;
        const bool relative = ic->capabilityFlags().test(CapabilityFlag::RelativeRect);
        auto &origin = s->preeditOrigin;
        if (origin.height() != r.height() || origin.top() != r.top() ||
            s->originScale != ic->scaleFactor() || s->originRelative != relative ||
            r.left() < origin.left()) {
            origin = r;
            s->originScale = ic->scaleFactor();
            s->originRelative = relative;
        }
        return origin;
    }
    void anchor(dbus::Message &m, InputContext *ic) {
        auto r = anchorRect(ic);
        m << int32_t(r.left()) << int32_t(r.top()) << int32_t(r.width()) << int32_t(r.height())
          << double(ic->scaleFactor())
          << bool(ic->capabilityFlags().test(CapabilityFlag::RelativeRect))
          << string(ic->frontendName());
    }
    void request(InputContext *ic) {
        if (!valid(ic))
            return;
        auto s = state(ic);
        if (!s->custom || s->view == lastRequested)
            return;
        if (!canDraw(ic)) {
            fallback();
            return;
        }
        // One in flight plus the newest composition. A stream of newer pages must
        // not keep pushing out the timeout of a stalled renderer.
        queued = lastRequested = s->view;
        current = 0;
        if (!deadline->isEnabled())
            arm(deadline.get(), 220000);
        pump();
    }
    void pump() {
        if (rendering || uploading || !queued || !bound)
            return;
        auto *ic = active.get();
        if (!valid(ic))
            return;
        auto *s = state(ic);
        if (!s->custom || s->view != queued)
            return;
        rendering = queued;
        queued = 0;
        if (!deadline->isEnabled())
            arm(deadline.get(), 220000);
        string cmd = "P\t" + std::to_string(rendering) + "\t" + std::to_string(rendering % PANEL_SLOTS) +
                     "\t" + std::to_string(s->selected) + "\t" +
                     std::to_string(s->rows.empty() ? 1 : s->offset / s->count + 1) + "\t" + s->panelData;
        if (cmd.size() > 65536) {
            rendering = 0;
            fallback(false);
            return;
        }
        if (!writeWorker(cmd)) {
            rendering = 0;
            recover();
        }
    }
    void receive(const string &data) {
        if (data == "READY") {
            if (fcntl(pool.fd(), F_ADD_SEALS, F_SEAL_FUTURE_WRITE | F_SEAL_SEAL) < 0)
                return recover();
            startup->setEnabled(false);
            workerReady = true;
            logTest("renderer ready");
            bind();
            return;
        }
        if (data == "PREFER cpu" || data == "PREFER gpu") {
            prefer(data.substr(7));
            return;
        }
        if (data == "D") {
            auto *ic = active.get();
            if (valid(ic) && state(ic)->custom && !state(ic)->rows.empty()) {
                current = 0;
                publish(ic); // allocate a fresh view ID even when the spelling is unchanged
            }
            return;
        }
        std::istringstream in(data);
        char type;
        uint32_t seq;
        if (!(in >> type >> seq))
            return;
        auto *ic = active.get();
        if (type == 'T') {
            // An animation tick is never allowed to overtake a new input page.
            if (valid(ic) && state(ic)->custom && state(ic)->view == seq && !queued) {
                queued = seq;
                pump();
            }
            return;
        }
        if (type == 'U') {
            if (!valid(ic) || !seq || current != seq || !state(ic)->custom ||
                state(ic)->view != seq || in.get() != ' ') return;
            const auto start = in.tellg();
            if (start < 0 || size_t(start) >= data.size()) return;
            const string command = data.substr(size_t(start));
            if (command.size() > PANEL_COMMAND_BYTES) return;
            if (pluginTask.active()) {
                if (command == "cancel:") cancel(ic);
                else if (command == "dispatch:confirm\n") pluginTask.edit(EditDraft::Accept);
                return;
            }
            if (command.starts_with("select:")) {
                uint32_t row;
                std::istringstream rowInput(command.substr(7));
                if ((rowInput >> row) && rowInput.eof() && row < state(ic)->rows.size())
                    choose(ic, seq, row);
            } else if (!state(ic)->recall.selecting) {
                dispatch(ic, INK_UI, false, 0, command);
            }
            return;
        }
        if (recovering || rendering != seq)
            return;
        rendering = 0;
        if (queued)
            arm(deadline.get(), 220000);
        if (!valid(ic) || !bound || !state(ic)->custom || state(ic)->view != seq) {
            pump();
            return;
        }
        uint32_t slot, w;
        string boxes;
        if (type != 'R' || !(in >> slot >> w) || slot != seq % PANEL_SLOTS || w == 0 || w > PANEL_W ||
            !std::getline(in, boxes)) {
            fallback(false);
            return;
        }
        auto m = bus->createMethodCall(shell.c_str(), path, iface, "Present");
        // Only native candidate capabilities travel to Shell, never dictionary data.
        auto brace = boxes.find('{');
        if (brace == string::npos) {
            fallback(false);
            return;
        }
        string mask = "\"actions\":[";
        for (auto value : state(ic)->actions)
            mask += std::to_string(value) + ",";
        mask.back() = ']';
        boxes.insert(brace + 1, mask + ",\"paging\":" + std::to_string(state(ic)->paging()) + ",");
        m << seq << slot << w << boxes;
        anchor(m, ic);
        uploading = seq;
        const bool feedback = boxes.find("\"finish\":[") != string::npos;
        frame = m.callAsync(400000, [this, seq, feedback](dbus::Message &reply) {
            uploading = 0;
            if (recovering)
                return true;
            if (queued)
                arm(deadline.get(), 220000);
            if (reply.isError() || reply.sender() != shell) {
                logTest("frame failure " + reply.errorName());
                bound = false;
                fallback();
                retryBind();
                return true;
            }
            auto *target = active.get();
            if (valid(target) && seq == state(target)->view && state(target)->custom) {
                current = seq;
                feedbackView = feedback ? seq : 0;
                deadline->setEnabled(false);
                backoff = 0;
                if (timedView == seq) {
                    auto elapsed = now(CLOCK_MONOTONIC) - frameTime;
                    health.frames.add(elapsed);
                    if (trace)
                        logTest("frame accepted " + std::to_string(seq) + " microseconds " +
                                std::to_string(elapsed));
                    timedView = 0;
                }
            }
            pump();
            return true;
        });
        if (!frame) {
            uploading = 0;
            fallback();
        }
    }
    void abortTask() {
        taskCursor.reset();
        gesture.reset();
        holdTimer->setEnabled(false);
        if (pluginTask.active()) {
            taskTimer->setEnabled(false);
            pluginTask.cancel();
        }
    }
    void taskPreview(InputContext *ic, const string &overlay) {
        auto &panel = ic->inputPanel();
        panel.reset();
        auto *s = state(ic);
        if (pluginTask.custom() && canDraw(ic)) {
            s->view = nextView();
            s->custom = true;
            s->offset = s->selected = 0;
            s->panelData = "[" + pluginTask.details() + ",[],[]]";
            panel.setCustomInputPanelCallback([this](InputContext *target) { request(target); });
            request(ic);
        } else if (s->custom) {
            hide();
            s->custom = false;
        }
        if (!s->custom) {
            if (!overlay.empty()) panel.setAuxUp(Text(overlay));
            if (!pluginTask.instruction().empty()) panel.setAuxDown(Text(pluginTask.instruction()));
        }
        const auto &value = pluginTask.editorText();
        if (!value.empty()) {
            Text t;
            t.append(value, TextFormatFlags{TextFormatFlag::Underline, TextFormatFlag::DontCommit});
            t.setCursor(value.size());
            if (ic->capabilityFlags().test(CapabilityFlag::Preedit))
                panel.setClientPreedit(t);
            else
                panel.setPreedit(t);
        }
        auto ref = ic->watch();
        if (pluginTask.editorUpdated()) ic->updatePreedit();
        if (ref.get() && active.get() == ic)
            ic->updateUserInterface(UserInterfaceComponent::InputPanel);
    }
    // A client can change the selection without sending a key or a focus event.
    // Remember only the character offset, never the surrounding text.
    static bool checkCursor(InputContext *ic, std::optional<unsigned> &cursor) {
        const auto &near = ic->surroundingText();
        if (!ic->capabilityFlags().test(CapabilityFlag::SurroundingText) || !near.isValid())
            return !cursor;
        if (near.anchor() != near.cursor() || (cursor && *cursor != near.cursor()))
            return false;
        cursor = near.cursor();
        return true;
    }
    void deliver(InputContext *ic, const string &text, int cursor = -1, uint64_t receipt = 0) {
        auto ref = ic->watch();
        const auto epoch = state(ic)->epoch;
        const auto count = utf8::length(text);
        if (cursor < 0) ic->commitString(text);
        else ic->commitStringWithCursor(text, cursor);
        if (ref.get() && valid(ic) && state(ic)->epoch == epoch && !privateMode)
            ink_committed(state(ic)->core, count, receipt);
    }
    bool canStartTask(InputContext *ic) {
        auto *s = state(ic);
        std::optional<unsigned> cursor;
        return EditDraft::canStart(privateMode, s->composing || s->recall.selecting ||
                                  !s->pendingClosers.empty(), !checkCursor(ic, cursor));
    }
    bool startTask(InputContext *ic, unsigned trigger, bool toggle, bool modifier = false) {
        start(true);
        // A sleeping renderer does not remove an available task view. Use
        // the native preview until Bind confirms the new shared buffer.
        const bool rune = pid > 0 && extensionAvailable && runeTarget(ic);
        if (!editReady(state(ic)->core, shortcuts.route, TaskTarget{0, rune, ic->capabilityFlags().test(CapabilityFlag::Preedit), false}.describe())) return false;
        auto ref = ic->watch();
        const auto epoch = state(ic)->epoch;
        cancel(ic);
        if (!ref.get() || !valid(ic) || state(ic)->epoch != epoch || !checkCursor(ic, taskCursor)) return false;
        if (!pluginTask.start(editConnection(state(ic)->core), trigger, toggle, shortcuts.route,
                              {epoch, rune, ic->capabilityFlags().test(CapabilityFlag::Preedit), taskCursor.has_value()})) {
            inst->showCustomInputMethodInformation(ic,
                tr("无法启动插件", "無法啟動外掛", "Cannot start plugin"));
            return false;
        }
        if (!modifier) taskKey = trigger;
        else if (!toggle) gesture.arm(trigger, false, shortcuts.route);
        arm(taskTimer.get(), 20000);
        return true;
    }
    void pollTask() {
        if (!pluginTask.active()) return;
        auto *ic = active.get();
        if (!valid(ic)) { abortTask(); return; }
        auto result = pluginTask.poll(state(ic)->epoch, !privateMode && checkCursor(ic, taskCursor));
        auto &text = result.text;
        if (result.terminal()) {
            auto ref = ic->watch();
            auto cursor = taskCursor;
            const auto epoch = state(ic)->epoch;
            cancel(ic);
            if (!ref.get() || !valid(ic) || state(ic)->epoch != epoch || privateMode || !checkCursor(ic, cursor)) return;
            if (result.kind == EditDraft::Failed || !utf8::validate(text))
                inst->showCustomInputMethodInformation(ic,
                    tr("插件任务失败", "外掛任務失敗",
                       "Plugin task failed."));
            else if (!text.empty()) {
                state(ic)->delivery = std::move(result);
                dispatch(ic, INK_FINAL_TEXT, false, 0, state(ic)->delivery->text);
            }
            return;
        }
        arm(taskTimer.get(), 20000);
        if (result.kind == EditDraft::Preview && utf8::validate(text) && utf8::validate(pluginTask.editorText()))
            taskPreview(ic, text);
    }
    void cancel(InputContext *ic) {
        if (active.get() == ic) abortTask();
        if (active.get() == ic)
            hide();
        auto *s = state(ic);
        s->clear();
        ic->inputPanel().reset();
        if (ic->hasFocus()) {
            ic->updatePreedit();
            ic->updateUserInterface(UserInterfaceComponent::InputPanel);
        }
    }
    void publish(InputContext *ic, uint32_t committed = 0) {
        if (!valid(ic))
            return;
        State *s = state(ic);
        s->view = nextView();
        if (s->rows.empty()) s->suspended = false;
        auto &p = ic->inputPanel();
        p.reset();
        if (!s->composing)
            s->preeditOrigin = Rect();
        else
            anchorRect(ic);
        const auto &text = s->shown;
        auto flags = TextFormatFlags{TextFormatFlag::Underline, TextFormatFlag::DontCommit};
        Text t;
        const auto first = std::min(s->caret, s->focusEnd);
        const auto last = std::max(s->caret, s->focusEnd);
        if (first < last && last <= text.size()) {
            t.append(text.substr(0, first), flags);
            t.append(text.substr(first, last - first), flags | TextFormatFlag::HighLight);
            t.append(text.substr(last), flags);
        } else {
            t.append(text, flags);
        }
        if (!s->pendingClosers.empty())
            t.append(s->pendingClosers, TextFormatFlag::DontCommit);
        t.setCursor(std::min<size_t>(s->caret, text.size()));
        // The old word stays in the document until a replacement is confirmed.
        if (s->recall.selecting)
            t = Text();
        if (ic->capabilityFlags().test(CapabilityFlag::Preedit))
            p.setClientPreedit(t);
        else
            p.setPreedit(t);
        if (!s->rows.empty() && !s->suspended) {
            if (timedView)
                ++health.skipped;
            start(true);
            const bool draw = canDraw(ic);
            if (!draw && !s->schemeStatus.empty()) p.setAuxUp(Text(s->schemeStatus));
            timedView = keyTime && draw ? s->view : 0;
            frameTime = keyTime;
            auto list = std::make_unique<PageList>(s->paging(), [this, v = s->view](unsigned key) {
                auto *target = active.get();
                if (valid(target) && state(target)->view == v && !state(target)->custom)
                    dispatch(target, key);
            });
            list->setSelectionKey({Key(FcitxKey_1), Key(FcitxKey_2), Key(FcitxKey_3),
                                   Key(FcitxKey_4), Key(FcitxKey_5), Key(FcitxKey_6),
                                   Key(FcitxKey_7), Key(FcitxKey_8), Key(FcitxKey_9)});
            list->setPageSize(s->count);
            for (uint32_t i = 0; i < s->rows.size(); ++i) {
                list->append<Entry>(s->rows[i] + (s->notes[i].empty() ? "" : "  " + s->notes[i]), [this, v = s->view, i](InputContext *target) {
                    choose(target, v, i);
                });
            }
            list->setGlobalCursorIndex(s->selected);
            p.setCandidateList(std::move(list));
            s->waiting = !draw && renderer != "native" && !s->choice.nativePanel;
            if (draw) {
                s->custom = true;
                p.setCustomInputPanelCallback([this](InputContext *target) { request(target); });
            } else {
                if (s->custom)
                    hide();
                s->custom = false;
                retryBind();
            }
        } else {
            hide(committed);
            s->custom = s->waiting = false;
        }
        if (trace)
            logTest("page=" + std::to_string(s->view) + " rows=" + std::to_string(s->rows.size()) +
                    " custom=" + std::to_string(s->custom) +
                    " frontend=" + string(ic->frontendName()) +
                    " caretHeight=" + std::to_string(ic->cursorRect().height()));
        auto ref = ic->watch();
        ic->updatePreedit();
        if (ref.get() && valid(ic))
            ic->updateUserInterface(UserInterfaceComponent::InputPanel);
    }
    void desktopChanged() {
        auto *ic = active.get();
        if (!valid(ic) || !DesktopFocus::proxy(applicationId(ic->program()))) return;
        // Shell can reuse one IBus context even across windows of the same app.
        taskKey = 0;
        commandKeys.clear();
        // A window notification does not attest to the new field's cursor.
        applyMode(ic, true, false);
    }
    void applyMode(InputContext *ic, bool focus, bool offer = true) {
        auto *s = state(ic);
        applications.reload();
        syncRenderer();
        const auto field = fieldFor(ic);
        if (field == Applications::Field::Private) s->identity = {};
        else if (focus || s->choice.field == Applications::Field::Private)
            s->identity = desktop.resolve(ic->program());
        auto c = applications.choose(s->identity.id, field);
        const bool newTarget = focus || s->choice.field != c.field || s->choice.app != c.app;
        if (!newTarget && (s->choice.generation == c.generation ||
                           (s->composing && !s->recall.selecting))) return;
        // A widget can reuse one IC for a URL box and a normal text area.
        // Never let pending text, a suggestion or the previous caret cross it.
        bool shown = gesture.pending() || pluginTask.active() ||
                     s->composing || !s->pendingClosers.empty();
        s->choice = std::move(c);
        if (newTarget) {
            ++s->epoch;
            if (s->core) ink_focus(s->core, s->choice.app.data(), s->choice.app.size(),
                                   privateMode || s->choice.field == Applications::Field::Private);
            else sessionFor(s);
        }
        ink_private(s->core, privateMode || s->choice.field == Applications::Field::Private);
        applications.bindings.update(s->choice.app,ink_routing(s->core));
        shortcuts.app = s->choice.app;
        s->router.focus(s->choice);
        if (shown)
            cancel(ic);
        else
            s->clear();
        if (offer && newTarget && !s->router.passthrough() && !privateMode && s->choice.field == Applications::Field::Text &&
            (applications.bindings.feedback(s->choice.app) & 1) && valid(ic))
            dispatch(ic, INK_OFFER);
        if (trace)
            logTest("field=" + std::to_string(int(s->choice.field)) + (s->router.passthrough() ? " EN" : " ZH"));
    }
    const SurroundingText *surrounding(InputContext *ic, State *s) const {
        if (privateMode || s->choice.field != Applications::Field::Text ||
            !ic->capabilityFlags().test(CapabilityFlag::SurroundingText))
            return nullptr;
        const auto &near = ic->surroundingText();
        if (!near.isValid() || near.cursor() != near.anchor() || near.text().size() > 32768 ||
            !utf8::validate(near.text()) || near.cursor() > utf8::length(near.text()))
            return nullptr;
        return &near;
    }
    void rememberCommit(InputContext *ic, State *s, const string &word) {
        s->recall = {};
        if (!applications.reselect() || s->tool || s->url || !s->pendingClosers.empty()) return;
        if (!ink_can_restore(s->core) || word.empty() || word.size() > 512) return;
        if (const auto *near = surrounding(ic, s))
            s->recall = {s->raw, word, unsigned(near->cursor() + utf8::length(word)),
                         now(CLOCK_MONOTONIC) + 10000000, false};
    }
    bool matchesCommit(InputContext *ic, State *s) {
        const auto &r = s->recall;
        if (!r.valid(applications.reselect(), now(CLOCK_MONOTONIC)))
            return false;
        const auto *near = surrounding(ic, s);
        if (!near || near->cursor() != r.end)
            return false;
        const auto &text = near->text();
        const auto end = utf8::nextNChar(text.begin(), r.end) - text.begin();
        return std::string_view(text).substr(0, end).ends_with(r.word);
    }
    // Fcitx exposes two edits. Never delete the original until the client
    // confirms the new text immediately after it, with the same insertion point.
    void confirmReplacement(InputContext *ic, State *s) {
        auto &r = s->recall;
        auto &pending = *s->replacement;
        const auto *near = surrounding(ic, s);
        if (!near || !r.valid(applications.reselect(), now(CLOCK_MONOTONIC))) {
            cancel(ic);
            return;
        }
        const int original = utf8::length(r.word);
        const int added = utf8::length(pending.text);
        const auto &text = near->text();
        const auto end = utf8::nextNChar(text.begin(), near->cursor()) - text.begin();
        const auto left = std::string_view(text).substr(0, end);
        if (near->cursor() == r.end + added && left.ends_with(r.word + pending.text)) {
            if (!pending.removing) {
                pending.removing = true;
                ic->deleteSurroundingText(-original - added, original);
            }
            return;
        }
        if (!pending.removing && matchesCommit(ic, s)) return;
        if (pending.removing && near->cursor() == r.end + added - original && left.ends_with(pending.text))
            ink_committed(s->core, added, pending.receipt);
        else
            ink_delivery_failed(s->core, pending.receipt);
        s->clear();
        publish(ic);
    }
    bool reopen(InputContext *ic, State *s) {
        if (!matchesCommit(ic, s)) {
            s->recall = {};
            inst->showCustomInputMethodInformation(ic, tr("当前无法重选", "目前無法重選", "Cannot reselect here"));
            return true;
        }
        InkFrame f{};
        if (ink_key(s->core, INK_RESTORE, 0, s->token, 0, &f) ||
            !s->recall.restore(f, now(CLOCK_MONOTONIC))) {
            cancel(ic);
            return true;
        }
        s->update(f);
        publish(ic);
        return true;
    }
    // A client with preedit but no cursor commits gets a provisional closer.
    // Accept it with Right, Tab or its own key. Never guess the caret position.
    PairMode pairing(InputContext *ic, State *s) const {
        return pairMode(!privateMode && applications.paired() && s->choice.field == Applications::Field::Text,
                        ic->capabilityFlags().test(CapabilityFlag::CommitStringWithCursor),
                        ic->capabilityFlags().test(CapabilityFlag::Preedit));
    }
    bool stepOver(InputContext *ic, State *s, uint32_t code) {
        if (!s->chinese || pairing(ic, s) == PairMode::Off)
            return false;
        if (!s->pendingClosers.empty()) {
            auto close = s->pendingClosers.substr(0, utf8::nextNChar(s->pendingClosers.begin(), 1) -
                                                         s->pendingClosers.begin());
            if (code != INK_RIGHT && code != FcitxKey_Tab && !matchesCloser(code, close))
                return false;
            s->pendingClosers.erase(0, close.size());
            return dispatch(ic, INK_FINAL_TEXT, false, 0, close);
        }
        if (!ic->capabilityFlags().test(CapabilityFlag::CommitStringWithCursor) ||
            !ic->capabilityFlags().test(CapabilityFlag::SurroundingText))
            return false;
        const auto &near = ic->surroundingText();
        if (!near.isValid() || near.anchor() != near.cursor() || near.text().size() > 32768 ||
            !utf8::validate(near.text()) || near.cursor() >= utf8::length(near.text()))
            return false;
        auto start = utf8::nextNChar(near.text().begin(), near.cursor());
        if (!matchesCloser(code, string(start, utf8::nextNChar(start, 1))))
            return false;
        ic->forwardKey(Key(FcitxKey_Right));
        return true;
    }
    InkSession *sessionFor(State *s) {
        if (!s->core) {
            s->core = ink_session_new(runtime.get(), PANEL_MAX_CANDIDATES);
            if (s->core) ink_focus(s->core, s->choice.app.data(), s->choice.app.size(),
                                   privateMode || s->choice.field == Applications::Field::Private);
            applications.bindings.update(s->choice.app,ink_routing(s->core));
        shortcuts.app = s->choice.app;
        }
        return s->core;
    }
    bool dispatch(InputContext *ic, uint32_t key, unsigned shift = 0, uint32_t row = 0, const string &command = {}) {
        auto *s = state(ic);
        if (!sessionFor(s))
            return false;
        if (key == INK_OFFER) {
            s->offerCursor.reset();
            if (!checkCursor(ic, s->offerCursor)) return false;
        } else if (s->transient && !checkCursor(ic, s->offerCursor)) {
            cancel(ic);
            return true;
        }
        if (s->recall.selecting)
            applications.reload();
        if (s->recall.selecting && !matchesCommit(ic, s)) {
            cancel(ic);
            return true;
        }
        ink_private(s->core, privateMode || s->choice.field == Applications::Field::Private);
        if (startsInput(key) || extensionAction(key)) {
            arm(idle.get(), 30000000);
            if (key >= 'a' && key <= 'z' && s->router.processing())
                start(true);
        }
        InkFrame frame{};
        string before;
        if ((!s->composing || s->transient) && startsInput(key) && !s->recall.selecting &&
            !privateMode && s->choice.field == Applications::Field::Text) {
            const auto limit = applications.bindings.beforeCursor(s->choice.app);
            if (limit && valid(ic)) {
                if (const auto *near = surrounding(ic, s)) {
                    const auto start = near->cursor() > limit ? near->cursor() - limit : 0;
                    auto first = utf8::nextNChar(near->text().begin(), start);
                    before.assign(first, utf8::nextNChar(first, near->cursor() - start));
                }
            }
        }
        const auto begin = now(CLOCK_MONOTONIC);
        int rc = key == INK_UI
            ? ink_ui_command(s->core, s->token, reinterpret_cast<const uint8_t *>(command.data()), command.size(), &frame)
            : key == INK_FINAL_TEXT ? ink_final_text(s->core, command.data(), command.size(), &frame)
            : ink_live_key(s->core, key, unsigned(shift) | (pairing(ic,s) == PairMode::WithCursor ? 2u : 0u),
                           extensionAction(key)&&!s->composing?applications.bindings.stamp:s->token, row, before.data(), before.size(), &frame);
        applications.bindings.update(s->choice.app,ink_routing(s->core));
        if (s->delivery && (rc || !frame.composing || frame.resuming)) {
            const bool allowed = !rc && *frame.commit && !privateMode && s->delivery->authorize();
            s->delivery.reset();
            if (!allowed && !rc && *frame.commit) ink_delivery_failed(s->core, ink_receipt(s->core));
            if (!allowed && !(frame.resuming && !*frame.commit)) { cancel(ic); publish(ic); return true; }
        }
        if (key != INK_POLL) health.keys.add(now(CLOCK_MONOTONIC) - begin);
        if (!rc && frame.pending) arm(serviceTimer.get(), 1000 * candidatePoll.next(key == INK_POLL));
        else serviceTimer->setEnabled(false);
        if (!rc && key == INK_POLL && !frame.handled) return true;
        if (rc && rc != 5)
            ++health.errors;
        if (rc == 5) {
            if (key == INK_REPLACE)
                inst->showCustomInputMethodInformation(ic, tr("请选择完整候选", "請選擇完整候選", "Select a complete candidate"));
            return true;
        }
        if (rc != 0) {
            FCITX_ERROR() << "InkFlow input error " << rc;
            cancel(ic);
            return rc == 11;
        }
        if (key >= INK_REMOVE && key <= INK_LAST && !frame.handled) {
            FCITX_WARN() << "InkFlow candidate operation unavailable or not persisted";
        }
        const string commit(frame.commit);
        // Never replace an entire previous commit with just a prefix.
        if (s->recall.partial(frame.composing, !commit.empty())) {
            cancel(ic);
            return true;
        }
        if (s->recall.selecting && !commit.empty()) {
            if (!matchesCommit(ic, s)) { cancel(ic); return true; }
            if (commit == s->recall.word || !valid(ic)) { cancel(ic); return true; }
            s->replacement = State::Replacement{commit, ink_receipt(s->core), false};
            s->recall.expires = now(CLOCK_MONOTONIC) + 1000000;
            s->composing = false;
            s->rows.clear();
            s->view = 0;
            auto ref = ic->watch();
            const auto epoch = s->epoch;
            publish(ic);
            if (ref.get() && valid(ic) && state(ic)->epoch == epoch && state(ic)->replacement && matchesCommit(ic, state(ic)))
                ic->commitString(commit);
            return true;
        }
        if (!commit.empty() && !frame.composing)
            rememberCommit(ic, s, commit);
        if (!s->composing || !commit.empty())
            s->preeditOrigin = Rect();
        const auto committed = !commit.empty() && !frame.composing && s->custom && current == s->view
                                   ? current : 0;
        if (frame.transient && !s->transient && key != INK_OFFER) {
            s->offerCursor.reset();
            if (!checkCursor(ic, s->offerCursor)) { cancel(ic); return true; }
        }
        s->update(frame);
        // A service reply may update the page while hidden. Only a new input
        // action may reopen it, never a poll or a cursor notification.
        if (key != INK_POLL && frame.handled) s->suspended = false;
        if (!commit.empty()) {
            s->router.committed(commit);
            s->history = true;
        }
        auto ref = ic->watch();
        // A synchronous commit can reset or destroy this input context.
        s->view = current = queued = 0;
        const auto token = s->token;
        if (!commit.empty()) {
            logTest("submitted via InputContext");
            auto mode = pairing(ic, s);
            if (*frame.closing && mode != PairMode::Off && mode != PairMode::WithCursor) {
                if (s->pendingClosers.size() < 48) s->pendingClosers.insert(0, frame.closing);
                ink_pair_closed(s->core, key);
            }
            deliver(ic, commit, frame.trailing ? int(utf8::length(commit) - frame.trailing) : -1, ink_receipt(s->core));
        }
        if (ref.get() && valid(ic) && state(ic)->view == 0 && state(ic)->token == token)
            publish(ic, committed);
        if (!commit.empty() && ref.get() && valid(ic) && state(ic)->token == token &&
            !s->composing && !s->router.passthrough() && !privateMode && s->pendingClosers.empty() &&
            s->choice.field == Applications::Field::Text && (applications.bindings.feedback(s->choice.app) & 1))
            dispatch(ic, INK_OFFER);
        return frame.handled != 0;
    }
    bool choose(InputContext *ic, uint32_t serial, uint32_t i) {
        if (!valid(ic))
            return false;
        auto *s = state(ic);
        if (!serial || s->view != serial || i >= s->rows.size())
            return false;
        if (s->recall.selecting && s->rows[i] == s->recall.word) {
            // Choosing the text already in the document isn't a second vote.
            cancel(ic);
            return true;
        }
        return dispatch(ic, s->recall.selecting ? INK_REPLACE : INK_PICK, false, i);
    }
    void toggle(InputContext *ic) {
        auto *s = state(ic);
        auto ref = ic->watch();
        const auto change = s->router.toggle(s->composing, shortcuts.pending);
        if (s->recall.selecting || (!s->composing && !s->pendingClosers.empty())) {
            cancel(ic);
            if (!ref.get() || !valid(ic))
                return;
        }
        if (s->composing) {
            if (auto action = change.pending) {
                if (!dispatch(ic, action))
                    return;
            } else {
                cancel(ic);
            }
        }
        if (!ref.get() || !valid(ic))
            return;
        auto *next = state(ic);
        if (next != s || !next->router.complete(change, !next->composing)) return;
        const bool passthrough = next->router.passthrough();
        if (!privateMode)
            ink_language_changed(next->core, !passthrough);
        ic->updateUserInterface(UserInterfaceComponent::StatusArea);
        next->recall = {};
        next->history = false;
        ink_clear(next->core);
        if (!privateMode && !applications.remember(next->choice, passthrough, saveModes))
            FCITX_WARN() << "InkFlow cannot persist language choice";
        inst->showCustomInputMethodInformation(ic, passthrough ? "InkFlow · A" : tr("InkFlow · 输", "InkFlow · 输", "InkFlow · IF"));
        logTest(passthrough ? "Passthrough" : "Processing");
    }
    bool manage(InputContext *ic, uint32_t action, uint32_t row) {
        auto *s = state(ic);
        if (s->recall.selecting || row >= s->rows.size() || action < INK_REMOVE || action > INK_LAST)
            return false;
        uint32_t need = action == INK_REMOVE ? INK_CAN_REMOVE : INK_CAN_EDGE;
        if (!(s->actions[row] & need))
            return false;
        logTest("candidate action " + std::to_string(action));
        return dispatch(ic, action, false, row);
    }
    // Keys typed directly into the application never reach ink_live_key.
    // Keep the native event untouched and only send the type of feedback.
    bool passThrough(State *s, Key key) {
        auto mods = key.states();
        if (privateMode || mods.test(KeyState::Ctrl) || mods.test(KeyState::Alt) ||
            mods.test(KeyState::Super))
            return false;
        auto k = key.sym();
        bool deletion = k == FcitxKey_BackSpace || k == FcitxKey_Delete || k == FcitxKey_KP_Delete;
        auto ch = Key::keySymToUnicode(k);
        if (k == FcitxKey_Return || k == FcitxKey_KP_Enter)
            ink_text_press(s->core, INK_PRESS_ENTER);
        else if (deletion || (ch >= 32 && ch != 127))
            ink_text_press(s->core, deletion ? INK_PRESS_DELETE : INK_PRESS_TEXT);
        return false;
    }
    bool handle(InputContext *ic, Key key, Key raw) {
        if (!valid(ic) || key.isModifier())
            return false;
        auto *s = state(ic);
        auto mods = key.states();
        auto k = key.sym();
        const bool shift = mods.test(KeyState::Shift);
        const bool composing = s->composing;
        const ShortcutState here{composing, !s->rows.empty(), s->tool != 0, s->url, s->continuation};
        const auto op =
            s->url && key.isSimple() ? string{} : shortcuts.lookup(key, inst->globalConfig(), here, s->router.processing(), s->router.inPath());
        const auto action = s->router.action(here, op, key.isSimple() ? unsigned(k) : 0, applications.bindings.actionKey(s->choice.app, op));
        if (action == runCommand) {
            if (privateMode || s->recall.selecting || s->choice.field == Applications::Field::Private ||
                raw.states().test(KeyState::Repeat) ||
                !ink_plugin_route(s->core, shortcuts.route.data(), shortcuts.route.size(), 1)) return false;
            commandKeys.insert(raw.code() ? raw.code() : k);
            return true;
        }
        if (action == ::startTask || action == toggleTask) {
            return canStartTask(ic) && !raw.states().test(KeyState::Repeat) &&
                   startTask(ic, raw.code() ? raw.code() : k, op == "toggle");
        }
        if (s->replacement) {
            cancel(ic);
            return false;
        }
        if (s->recall.selecting) {
            if (op == "prev" || op == "next")
                return dispatch(ic, op == "prev" ? INK_PREV : INK_NEXT);
            if (!key.hasModifier()) {
                if (k == FcitxKey_Up || k == FcitxKey_Down)
                    return dispatch(ic, k == FcitxKey_Up ? INK_UP : INK_DOWN);
                if (k == FcitxKey_space || k == FcitxKey_Return || k == FcitxKey_KP_Enter)
                    return choose(ic, s->view, s->selected);
                if (key.isDigit()) {
                    choose(ic, s->view, unsigned(key.digit() - 1));
                    return true;
                }
            }
            cancel(ic);
            if (k == FcitxKey_Escape || k == FcitxKey_BackSpace || op == "reselect")
                return true;
            return passThrough(s, key);
        }
        if (!composing && op == "reselect" && applications.reselect() && !privateMode &&
            !s->router.passthrough() && s->choice.field == Applications::Field::Text)
            return reopen(ic, s);
        s->recall = {};
        if (!composing && raw.states().test(KeyState::CapsLock) &&
            !raw.states().test(KeyState::Shift) && key.sym() >= FcitxKey_A &&
            key.sym() <= FcitxKey_Z)
            return passThrough(s, key);
        if (action == toggleMode) {
            toggle(ic);
            return true;
        }
        if (action == togglePrivate) {
            privateMode = !privateMode;
            cancel(ic);
            ink_private(s->core, privateMode || s->choice.field == Applications::Field::Private);
            ic->updateUserInterface(UserInterfaceComponent::StatusArea);
            inst->showCustomInputMethodInformation(ic, privateMode ? tr("InkFlow · 无痕已开启", "InkFlow · 已開啟無痕模式", "InkFlow · Private mode on")
                                                                   : tr("InkFlow · 无痕已关闭", "InkFlow · 已關閉無痕模式", "InkFlow · Private mode off"));
            return true;
        }
        if (s->router.passthrough())
            return passThrough(s, key);
        if (!composing && !s->pendingClosers.empty()) {
            if (k == FcitxKey_Escape) {
                cancel(ic);
                return true;
            }
            if (k == FcitxKey_Tab || k == FcitxKey_Right)
                return stepOver(ic, s,
                                k == FcitxKey_Tab ? uint32_t(FcitxKey_Tab) : uint32_t(INK_RIGHT));
        }
        if (action == INK_PUNCT) {
            if (dispatch(ic, INK_PUNCT) && !composing)
                inst->showCustomInputMethodInformation(ic, s->chinese ? tr("中文标点", "中文標點", "Chinese punctuation") : tr("英文标点", "英文標點", "English punctuation"));
            return true;
        }
        if (action == INK_WIDTH)
            return raw.states().test(KeyState::Repeat) || dispatch(ic, action);
        if (action) {
            if (action == pickSecond || action == pickThird) {
                auto row = pickRow(action);
                return row >= s->rows.size() || dispatch(ic, INK_PICK, false, row);
            }
            if (action == INK_REMOVE) {
                if (!(s->actions[s->selected] & INK_CAN_REMOVE))
                    return true;
                if (!s->removal.confirm(s->view, now(CLOCK_MONOTONIC) / 1000)) {
                    auto &panel = ic->inputPanel();
                    panel.setAuxUp(Text(tr("再次按删除快捷键移除该词", "再按一次刪除快捷鍵以移除此詞", "Press the remove shortcut again to confirm")));
                    ic->updateUserInterface(UserInterfaceComponent::InputPanel);
                    return true;
                }
                return manage(ic, action, s->selected);
            }
            if (action == INK_FIRST || action == INK_LAST) {
                manage(ic, action, s->selected);
                return true;
            }
            if (extensionAction(action)) {
                if (raw.states().test(KeyState::Repeat)) return true;
                if (!dispatch(ic,action)) return false;
                commandKeys.insert(raw.code()?raw.code():k);
                return true;
            }
            return dispatch(ic, action);
        }
        // A native paste or replacement selection must not leave stale
        // preedit anchored to the old cursor in Qt, GTK and browser clients.
        if (composing && key.check(Key(FcitxKey_Insert, KeyState::Shift))) {
            cancel(ic);
            return false;
        }
        if (mods.test(KeyState::Ctrl) || mods.test(KeyState::Alt) || mods.test(KeyState::Super)) {
            s->router.resetStream();
            // Leave clipboard and application undo operations to the editor,
            // without later inserting an obsolete composition into its new selection.
            const auto letter = Key::keySymToUnicode(k);
            if (composing && mods.test(KeyState::Ctrl) && !mods.test(KeyState::Alt) &&
                letter < 128 && std::string_view("vVxXaAzZyY").find(char(letter)) != string::npos)
                cancel(ic);
            return false;
        }
        if (!bound)
            bind();
        if (composing && !shift && k >= FcitxKey_F1 && k < FcitxKey_F1 + s->buttons)
            return dispatch(ic, INK_F1 + uint32_t(k - FcitxKey_F1));
        // Fcitx handles keypad digits with NumLock as well as the number row.
        uint32_t code = key.isDigit() ? '0' + key.digit() : Key::keySymToUnicode(k);
        switch (k) {
        case FcitxKey_Left:
            code = INK_LEFT;
            break;
        case FcitxKey_Right:
            code = INK_RIGHT;
            break;
        case FcitxKey_Delete:
            code = INK_DELETE;
            break;
        case FcitxKey_BackSpace:
            code = INK_BACK;
            break;
        case FcitxKey_Return:
        case FcitxKey_KP_Enter:
            code = INK_ENTER;
            break;
        case FcitxKey_Home:
            code = INK_HOME;
            break;
        case FcitxKey_End:
            code = INK_END;
            break;
        case FcitxKey_Escape:
            code = INK_ESC;
            break;
        case FcitxKey_Up:
            code = INK_UP;
            break;
        case FcitxKey_Down:
            code = INK_DOWN;
            break;
        default:
            if (code < 32 || code > 0x10ffff || (code >= 127 && code < 160))
                return passThrough(s, key);
            if (code > 126) code |= 0x1000000;
        }
        if (!composing) {
            // Respect explicit Unix path prefixes. Once inside a path, allow
            // punctuation, upper/lowercase, digits and backspace unchanged.
            if (s->router.direct(code, composing, applications.paths(), applications.numbers(),
                          !privateMode && applications.bindings.claims(s->choice.app, code, raw.code() >= 8 ? raw.code() - 8 : 0)))
                return passThrough(s, key);
            auto ref = ic->watch();
            if ((code == ')' || code == ']' || code == '>' || code == '"' || code == 39 ||
                 code == '}') &&
                stepOver(ic, s, code)) {
                if (!privateMode && ref.get() && valid(ic))
                    ink_text_press(state(ic)->core, INK_PRESS_TEXT);
                return true;
            }
        }
        return dispatch(ic, code, unsigned(shift) | 8u | 16u | (raw.states().test(KeyState::Repeat) ? 4u : 0u) | (raw.code() <= 65535 ? unsigned(raw.code()) << 16 : 0));
    }

  public:
    explicit Engine(Instance *i) : inst(i) {
        inst->inputContextManager().registerProperty("inkflowState", &props);
        auto timer = [this](auto fn) {
            auto t = inst->eventLoop().addTimeEvent(CLOCK_MONOTONIC, now(CLOCK_MONOTONIC) + 1000000,
                                                    1000, [fn](EventSourceTime *, uint64_t) {
                                                        fn();
                                                        return true;
                                                    });
            t->setEnabled(false);
            return t;
        };
        taskTimer = timer([this] { pollTask(); });
        serviceTimer = timer([this] {
            auto *ic = active.get();
            if (valid(ic) && state(ic)->composing && !state(ic)->recall.selecting)
                dispatch(ic, INK_POLL);
        });
        holdTimer = timer([this] {
            auto *ic = active.get();
            auto holdKey = static_cast<KeySym>(gesture.hold());
            if (!gesture.hold() || !valid(ic) || !canStartTask(ic)) return;
            shortcuts.reload(applications.bindings);
            if (shortcuts.lookup(Key(holdKey), inst->globalConfig()) == "hold" && gesture.matches(shortcuts.route))
                startTask(ic, holdKey, false, true);
        });
        deadline = timer([this] {
            if (rendering)
                recover();
            else
                fallback();
        });
        reap = timer([this] {
            std::erase_if(exiting, [](pid_t child) {
                const auto result = waitpid(child, nullptr, WNOHANG);
                return result == child || (result < 0 && errno == ECHILD);
            });
            if (!exiting.empty())
                arm(reap.get(), 250000);
        });
        idle = timer([this] { rest(); });
        resume = timer([this] { resumePanel(); });
        rebind = timer([this] {
            auto *ic = active.get();
            if (valid(ic) && state(ic)->waiting)
                bind();
        });
        handover = timer([this] { swapReady(); });
        startup = timer([this] { recover(); });
        retry = timer([this] {
            dropWorker();
            recovering = false;
            if (!shell.empty()) {
                ++health.retries;
                start(true);
            }
        });
        watches.push_back(inst->watchEvent(
            EventType::InputContextKeyEvent, EventWatcherPhase::PreInputMethod, [this](Event &ev) {
                auto &key = static_cast<KeyEvent &>(ev);
                if (!key.isRelease() && key.inputContext() == active.get())
                    state(key.inputContext())->tap = FcitxKey_None;
            }));
        applications.reload();
        renderer = applications.renderer();
        auto *dbusAddon = inst->addonManager().addon("dbus", true);
        if (!dbusAddon)
            return;
        bus = dbusAddon->call<IDBusModule::bus>();
        if (!bus)
            return;
        object = bus->addObject(control, [this](dbus::Message &m) {
            if (m.interface() == "org.inkflow.Diagnostics" && m.signature().empty()) {
                if (m.member() == "ReloadDisplay") {
                    auto *ic = active.get();
                    if (!ic || (!state(ic)->composing)) {
                        applications.reload();
                        syncRenderer();
                    }
                    m.createReply().send();
                    return true;
                }
                auto reply = m.createReply();
                if (m.member() == "Application") {
                    auto *ic = active.get();
                    string app, source = "inactive";
                    if (ic && ic->hasFocus() && (secret(ic) || privateMode)) {
                        source = "private";
                    } else if (valid(ic)) {
                        app = state(ic)->choice.app;
                        source = state(ic)->identity.source;
                    }
                    reply << app << source;
                } else if (m.member() == "Status") {
                    auto *ic = active.get();
                    reply << health.status(getpid(), pid, workerReady, bound, recovering,
                                           valid(ic) && ink_personal_active(state(ic)->core),
                                           privateMode, renderer, backend);
                } else if (m.member() == "RestartPanel") {
                    auto stamp = now(CLOCK_MONOTONIC);
                    bool ok = renderer != "native" && !recovering && !shell.empty() &&
                              stamp - lastRestart > 2000000;
                    if (ok) {
                        lastRestart = stamp;
                        recover(true);
                    }
                    reply << ok;
                } else
                    return false;
                reply.send();
                return true;
            }
            if (m.interface() == iface && !kwin.empty() && m.sender() == kwin &&
                m.member() == "KWinFocus" && m.signature() == "ss") {
                string token, app;
                m >> token >> app;
                if (desktop.setKwin(token, app)) desktopChanged();
                m.createReply().send();
                return true;
            }
            if (m.interface() != iface || shell.empty() || m.sender() != shell)
                return false;
            if (m.member() == "Focus" && m.signature() == "us") {
                uint32_t window;
                string app;
                m >> window >> app;
                if (desktop.setGnome(window, app)) desktopChanged();
            } else if (m.member() == "Suspend" && m.signature() == "u") {
                uint32_t id;
                m >> id;
                suspendPanel(id);
            } else if (m.member() == "Pointer" && m.signature() == "uudddd") {
                uint32_t id, kind;
                double x,y,dx,dy;
                m >> id >> kind >> x >> y >> dx >> dy;
                if (id && id == current && valid(active.get()) && state(active.get())->view == id &&
                    state(active.get())->custom && kind <= 9) {
                    writeWorker("E\t" + std::to_string(id) + "\t" + std::to_string(kind) + "\t" +
                        std::to_string(x) + "\t" + std::to_string(y) + "\t" +
                        std::to_string(dx) + "\t" + std::to_string(dy));
                }
            } else if (m.member() == "Turn" && m.signature() == "uu") {
                uint32_t id, direction;
                m >> id >> direction;
                auto *ic = active.get();
                if (id && id == current && valid(ic) && state(ic)->view == id && state(ic)->custom &&
                    (direction == 1 || direction == 2) && (state(ic)->paging() & direction))
                    dispatch(ic, direction == 1 ? INK_PREV : INK_NEXT);
            } else if (m.member() == "Manage" && m.signature() == "uuu") {
                uint32_t id, row, op;
                m >> id >> row >> op;
                auto *ic = active.get();
                if (id && id == current && valid(ic) && state(ic)->view == id && state(ic)->custom)
                    manage(ic, op, row);
            } else if (m.member() == "Disconnected") {
                if (desktop.setGnome(0, {})) desktopChanged();
                extensionAvailable = false;
                fallback();
                bound = false;
                lastBind = 0;
            } else if (m.member() == "Available") {
                extensionAvailable = true;
                bound = false;
                lastBind = 0;
                start();
                bind();
            } else
                return false;
            m.createReply().send();
            return true;
        });
        watcher = std::make_unique<dbus::ServiceWatcher>(*bus);
        watchKwin = watcher->watchService(
            "org.kde.KWin", [this](const string &, const string &, const string &owner) {
                kwin = owner;
                if (desktop.setKwin({}, {})) desktopChanged();
            });
        watchShell = watcher->watchService(
            "org.gnome.Shell", [this](const string &, const string &, const string &owner) {
                if (bound)
                    fallback();
                shell = owner;
                if (desktop.setGnome(0, {})) desktopChanged();
                extensionAvailable = false;
                bound = false;
                bindingNow = false;
                binding.reset();
                lastBind = 0;
                if (!shell.empty()) {
                    // The extension may have announced itself before this addon loaded.
                    bus->createMethodCall(shell.c_str(), path, iface, "RefreshFocus").send();
                    start();
                    bind();
                }
            });
        for (auto type :
             {EventType::InputContextCursorRectChanged, EventType::InputContextCapabilityChanged,
              EventType::InputContextSurroundingTextUpdated,
              EventType::InputContextFocusOut, EventType::InputContextDestroyed}) {
            watches.push_back(
                inst->watchEvent(type, EventWatcherPhase::Default, [this, type](Event &e) {
                    auto *ic = static_cast<InputContextEvent &>(e).inputContext();
                    if (ic != active.get())
                        return;
                    if (type == EventType::InputContextFocusOut ||
                        type == EventType::InputContextDestroyed) {
                        abortTask();
                        if (type == EventType::InputContextFocusOut) {
                            ++state(ic)->epoch;
                            ink_blur(state(ic)->core);
                            state(ic)->clear();
                            state(ic)->retireLater(inst);
                            ic->inputPanel().reset();
                        }
                        hide();
                        active.unwatch();
                        return;
                    }
                    if (type == EventType::InputContextSurroundingTextUpdated) {
                        if (pluginTask.active() && !checkCursor(ic, taskCursor)) {
                            cancel(ic);
                            return;
                        }
                        // Pointer and accessibility edits may move the cursor
                        // without a key event or focus change. Invalidate a
                        // reopened list before another click reaches the core.
                        auto *s = state(ic);
                        if (s->replacement) { confirmReplacement(ic, s); return; }
                        if ((s->transient && !checkCursor(ic, s->offerCursor)) || (s->recall.selecting && !matchesCommit(ic, s)))
                            cancel(ic);
                        return;
                    }
                    if (type == EventType::InputContextCapabilityChanged) {
                        applyMode(ic, false);
                        if (valid(ic) && state(ic)->waiting && canDraw(ic))
                            arm(resume.get(), 1);
                        return;
                    }
                    if (secret(ic)) {
                        cancel(ic);
                        return;
                    }
                    if (state(ic)->waiting && canDraw(ic))
                        arm(resume.get(), 1);
                    if (type == EventType::InputContextCursorRectChanged && state(ic)->custom &&
                        valid(ic)) {
                        if (!canDraw(ic)) {
                            fallback();
                            return;
                        }
                        auto m = bus->createMethodCall(shell.c_str(), path, iface, "Move");
                        m << state(ic)->view;
                        anchor(m, ic);
                        m.send();
                    }
                }));
        }
    }
    ~Engine() override {
        // Fcitx may have stopped its event loop before unloading add-ons.
        // Do not arm timers or issue asynchronous D-Bus requests here. Shell
        // releases the surface when the Fcitx bus owner disappears.
        socket.give(-1);
        auto stop = [](pid_t child) {
            if (child <= 0 || waitpid(child, nullptr, WNOHANG) != 0)
                return;
            kill(child, SIGKILL);
            while (waitpid(child, nullptr, 0) < 0 && errno == EINTR) {
            }
        };
        if (pending)
            stop(pending->pid);
        stop(pid);
        for (const auto child : exiting)
            stop(child);
    }
    string subModeLabelImpl(const InputMethodEntry &, InputContext &ic) override {
        if (secret(&ic))
            return "IF";
        return state(&ic)->router.passthrough() ? "A" : (privateMode ? tr("隐", "隱", "P") : tr("输", "輸", "IF"));
    }
    string subMode(const InputMethodEntry &, InputContext &ic) override {
        if (secret(&ic))
            return {};
        return string(state(&ic)->router.passthrough() ? tr("透传", "透傳", "Pass through") : tr("方案输入", "方案輸入", "Process input")) + (privateMode ? tr(" · 无痕", " · 無痕", " · Private") : "");
    }
    void invokeActionImpl(const InputMethodEntry &entry, InvokeActionEvent &e) override {
        auto *ic = e.inputContext();
        if (!valid(ic) || e.action() != InvokeActionEvent::Action::LeftClick || e.cursor() < 0) {
            InputMethodEngineV3::invokeActionImpl(entry, e);
            return;
        }
        auto *s = state(ic);
        if (s->raw.empty() || s->recall.selecting || s->url || size_t(e.cursor()) > s->shown.size())
            return;
        // The engine owns the conversion between preedit and raw grapheme stops.
        if (dispatch(ic, INK_CARET, false, e.cursor()))
            e.filter();
    }
    void activate(const InputMethodEntry &, InputContextEvent &e) override {
        auto *ic = e.inputContext();
        if (active.get() == ic && state(ic)->epoch && valid(ic)) { applyMode(ic, false); return; }
        abortTask();
        taskKey = 0;
        commandKeys.clear();
        if (active.get() != ic)
            hide();
        active = ic->watch();
        state(ic)->keep();
        applyMode(ic, true);
        bind();
        logTest("activated " + string(ic->frontendName()));
    }
    void deactivate(const InputMethodEntry &, InputContextEvent &e) override {
        auto *ic = e.inputContext();
        auto ref = ic->watch();
        ++state(ic)->epoch;
        ink_blur(state(ic)->core);
        cancel(ic);
        if (ref.get())
            state(ic)->retireLater(inst);
        if (active.get() == ic)
            active.unwatch();
    }
    void reset(const InputMethodEntry &, InputContextEvent &e) override {
        ++state(e.inputContext())->epoch;
        cancel(e.inputContext());
    }
    void keyEvent(const InputMethodEntry &, KeyEvent &e) override {
        auto *ic = e.inputContext();
        // Some frontends deliver the first key before the old context's
        // focus-out. Switch to the focused IC without transferring preedit.
        if (active.get() != ic && ic->hasFocus() && inst->inputMethod(ic) == "inkflow") {
            abortTask();
            taskKey = 0;
            commandKeys.clear();
            if (auto *old = active.get()) {
                hide();
                ++state(old)->epoch;
                ink_blur(state(old)->core);
                state(old)->clear();
                state(old)->retireLater(inst);
                old->inputPanel().reset();
            }
            active = ic->watch();
            state(ic)->keep();
            applyMode(ic, true);
        }
        if (!valid(ic))
            return;
        auto *s = state(ic);
        auto key = e.key();
        const unsigned physical = e.rawKey().code() ? e.rawKey().code() : key.sym();
        if (commandKeys.contains(physical)) {
            if (e.isRelease()) commandKeys.erase(physical);
            e.filterAndAccept();
            return;
        }
        const auto edge = gesture.event(key.sym(), e.isRelease());
        if (edge == ActionGesture::Repeat) return;
        if (edge == ActionGesture::Toggle) {
            shortcuts.reload(applications.bindings);
            if (canStartTask(ic) && shortcuts.lookup(Key(key.sym()), inst->globalConfig()) == "toggle" && gesture.matches(shortcuts.route)) {
                if (pluginTask.toggled() && pluginTask.matchesRoute(shortcuts.route)) pluginTask.finish();
                else if (!pluginTask.active()) startTask(ic, key.sym(), true, true);
            }
            return;
        }
        if (edge == ActionGesture::Release || edge == ActionGesture::CancelHold) {
            holdTimer->setEnabled(false);
            if (edge == ActionGesture::Release) {
                pluginTask.release();
                return;
            }
            if (pluginTask.active()) {
                auto ref = ic->watch();
                cancel(ic);
                if (key.sym() == FcitxKey_Escape) {
                    e.filterAndAccept();
                    return;
                }
                if (!ref.get() || !valid(ic)) return;
            }
        }
        // Do not reopen the microphone on autorepeat after cancellation.
        if (taskKey && taskKey == physical) {
            if (e.isRelease()) {
                taskKey = 0;
                if (pluginTask.held(physical)) pluginTask.release();
            }
            e.filterAndAccept();
            return;
        }
        if (pluginTask.active()) {
            if (!e.isRelease() && !key.isModifier()) {
                if (pluginTask.reviewing() && reviewKey(pluginTask, key.sym(), sessionFor(s), !s->router.passthrough())) {
                    e.filterAndAccept();
                    return;
                }
                if (pluginTask.toggled() && shortcuts.lookup(key, inst->globalConfig()) == "toggle" &&
                    pluginTask.matchesRoute(shortcuts.route)) {
                    taskKey = e.rawKey().code() ? e.rawKey().code() : key.sym();
                    pluginTask.finish();
                    e.filterAndAccept();
                    return;
                }
                auto ref = ic->watch();
                cancel(ic);
                if (key.sym() == FcitxKey_Escape || !ref.get() || !valid(ic)) {
                    e.filterAndAccept();
                    return;
                }
            }
        }
        if (e.isRelease()) {
            if (s->tap != FcitxKey_None && s->tap == key.sym()) {
                s->tap = FcitxKey_None;
                if (inst->globalConfig().checkModifierOnlyKeyTimeout(s->tapTime)) {
                    toggle(ic);
                    e.filterAndAccept();
                }
            }
            return;
        }
        if (!s->composing || s->recall.selecting) {
            applications.reload();
            if (s->choice.generation != applications.generation)
                applyMode(ic, false);
        }
        applications.bindings.update(s->choice.app,ink_routing(s->core));
        shortcuts.reload(applications.bindings);
        s->tap = FcitxKey_None;
        if (key.isModifier()) {
            const auto op = shortcuts.lookup(key, inst->globalConfig());
            if (e.rawKey().states().test(KeyState::Repeat)) return;
            if (op == "hold" && !pluginTask.active() && canStartTask(ic)) {
                start(true);
                gesture.arm(key.sym(), false, shortcuts.route);
                arm(holdTimer.get(), ActionGesture::holdMs * 1000);
            } else if (op == "toggle" && canStartTask(ic)) {
                start(true);
                gesture.arm(key.sym(), true, shortcuts.route);
            } else if (op == "switch") {
                s->tap = key.sym();
                s->tapTime = now(CLOCK_MONOTONIC);
            }
            return;
        }
        keyTime = now(CLOCK_MONOTONIC);
        auto ref = ic->watch();
        bool handled = handle(ic, e.key(), e.rawKey());
        keyTime = 0;
        if (handled) {
            e.filterAndAccept();
        } else if (ref.get() && valid(ic) && !state(ic)->composing) {
            auto *after = state(ic);
            if (!after->pendingClosers.empty()) {
                cancel(ic);
                return;
            }
            if (after->history) {
                ink_clear(after->core);
                after->history = false;
            }
            if (key.hasModifier() || Key::keySymToUnicode(key.sym()) == 0)
                after->router.interrupted();
        }
    }
};
class Factory : public AddonFactory {
  public:
    AddonInstance *create(AddonManager *m) override { return new Engine(m->instance()); }
};
} // namespace
FCITX_ADDON_FACTORY_V2(inkflow, Factory);
