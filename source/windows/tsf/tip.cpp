#include "candidates.h"
#include "caret.h"
#include "language.h"
#include "display.h"
#include <commctrl.h>
#include <climits>
#include "../ipc/plugins.h"
#include "../ipc/status.h"
#include "preferences.h"
#include "../panel/panel.h"
#include <inputscope.h>
#include <functional>
#include <utility>

namespace {
class Edit final : public Object<ITfEditSession> {
    std::function<HRESULT(TfEditCookie)> action;
  public:
    explicit Edit(std::function<HRESULT(TfEditCookie)> fn) : action(std::move(fn)) {}
    HRESULT STDMETHODCALLTYPE DoEditSession(TfEditCookie cookie) override {
        try {
            return action(cookie);
        } catch (...) {
            return E_FAIL;
        }
    }
};

template<class F>
HRESULT edit(ITfContext *ctx, TfClientId client, DWORD flags, F action) noexcept {
    try {
        ComPtr<Edit> task;
        task.Attach(new Edit(std::move(action)));
        HRESULT result = E_FAIL;
        if (!(flags & TF_ES_READ))
            flags |= TF_ES_READWRITE;
        auto hr = ctx->RequestEditSession(client, task.Get(), flags, &result);
        return FAILED(hr) ? hr : result;
    } catch (...) {
        return E_OUTOFMEMORY;
    }
}

bool blockedControl() {
    // Win32 password controls and TSF input scopes are independent signals.
    HWND focus = GetFocus();
    if (focus) {
        wchar_t name[64]{};
        GetClassNameW(focus, name, ARRAYSIZE(name));
        if ((!_wcsicmp(name, L"Edit") || !_wcsnicmp(name, L"RichEdit", 8)) &&
            ((GetWindowLongPtrW(focus, GWL_STYLE) & (ES_PASSWORD | ES_READONLY)) ||
             SendMessageW(focus, EM_GETPASSWORDCHAR, 0, 0)))
            return true;
    }
    return false;
}

bool restricted(ITfContext *ctx) {
    TF_STATUS status{};
    if (!ctx || blockedControl() || FAILED(ctx->GetStatus(&status)) || (status.dwDynamicFlags & TF_SD_READONLY))
        return true;
    ComPtr<ITfCompartmentMgr> manager;
    if (SUCCEEDED(ctx->QueryInterface(IID_PPV_ARGS(manager.GetAddressOf())))) {
        for (auto id : {GUID_COMPARTMENT_KEYBOARD_DISABLED, GUID_COMPARTMENT_EMPTYCONTEXT}) {
            ComPtr<ITfCompartment> flag;
            VARIANT v{};
            if (SUCCEEDED(manager->GetCompartment(id, flag.GetAddressOf())) &&
                flag && flag->GetValue(&v) == S_OK) {
                bool disabled = v.vt == VT_I4 && v.lVal;
                VariantClear(&v);
                if (disabled)
                    return true;
            }
        }
    }
    return false;
}

bool sensitive(ITfContext *ctx, TfEditCookie cookie, ITfRange *selection, bool smart) {
    static constexpr GUID scopeId{0x1713dd5a,0x68e7,0x4a5b,{0x9a,0xf6,0x59,0x2a,0x59,0x5c,0x77,0x8d}};
    ComPtr<ITfReadOnlyProperty> property;
    if (FAILED(ctx->GetAppProperty(scopeId, property.GetAddressOf())) || !property)
        return false;
    VARIANT value{};
    bool block = false;
    if (property->GetValue(cookie, selection, &value) == S_OK && value.vt == VT_UNKNOWN && value.punkVal) {
        ComPtr<ITfInputScope> scope;
        if (SUCCEEDED(value.punkVal->QueryInterface(IID_PPV_ARGS(scope.GetAddressOf())))) {
            InputScope *items{};
            UINT count{};
            if (SUCCEEDED(scope->GetInputScopes(&items, &count))) {
                for (UINT i = 0; i < count; ++i) {
                    auto v = items[i];
                    if (smart && (v == IS_URL || v == IS_EMAIL_SMTPEMAILADDRESS ||
                                  v == IS_NUMBER || v == IS_DIGITS || v == IS_TELEPHONE_FULLTELEPHONENUMBER))
                        block = true;
                    if (v == IS_PASSWORD || v == IS_PRIVATE || v == IS_NUMERIC_PASSWORD ||
                        v == IS_NUMERIC_PIN || v == IS_ALPHANUMERIC_PIN || v == IS_ALPHANUMERIC_PIN_SET)
                        block = true;
                }
            }
            CoTaskMemFree(items);
        }
    }
    VariantClear(&value);
    return block;
}

// Delayed writes must never replace text the application put in our range.
bool matchesReading(ITfRange *range, TfEditCookie cookie, const std::wstring &expected) {
    std::wstring buffer(expected.size() + 1, 0);
    ULONG got{};
    return SUCCEEDED(range->GetText(cookie, 0, buffer.data(), ULONG(buffer.size()), &got)) &&
           got == expected.size() && expected.compare(0, got, buffer.data(), got) == 0;
}

HRESULT discard(ITfComposition *comp, TfEditCookie cookie, const std::wstring &expected) {
    ComPtr<ITfRange> range;
    if (!expected.empty() && SUCCEEDED(comp->GetRange(range.GetAddressOf())) && range &&
        matchesReading(range.Get(), cookie, expected)) {
        markReading(cookie, range.Get());
        range->SetText(cookie, 0, L"", 0);
    }
    return comp->EndComposition(cookie);
}

class Tip final : public Object<ITfTextInputProcessorEx, ITfKeyEventSink, ITfThreadMgrEventSink,
                                ITfCompositionSink, ITfThreadFocusSink, ITfTextEditSink, ITfTextLayoutSink, ITfDisplayAttributeProvider> {
    ComPtr<Language> language;
    TfGuidAtom readingAtom{};
    ComPtr<ITfThreadMgr> manager;
    ComPtr<ITfContext> context;
    ComPtr<ITfComposition> composition;
    TfClientId client{};
    DWORD cookie = TF_INVALID_COOKIE;
    DWORD threadCookie = TF_INVALID_COOKIE;
    InputRouter modeState;
    bool editing = false;
    bool keysAdvised = false;
    bool supported = false;
    uint64_t revision{1}, pendingLayout{}, writes{}, taskEpoch{};
    ComPtr<ITfContext> focused;
    HWND focusedWindow{};
    bool previewPending{}, taskVisible{};
    std::wstring preview, taskLabel;
    caret::Kind anchorKind{};
    Panel::Display display = Panel::Display::Hidden;
    enum Error { None, Request, Write, Finish, Stale, Transport };
    Error fault{};
    DWORD lastSample{};
    void report(Error error = None, bool force = false) {
        if (!engine.source) return;
        if (error != None) fault = error;
        DWORD sample = (sizeof(void*) == 8 ? 2u : 1u) | (unsigned(anchorKind)<<2) |
            ((!localPanel() ? (candidates ? 2u : 3u) : display == Panel::Display::Native ? 1u : 0u) << 5) |
            (unsigned(fault)<<7) | ((prefs.ruleId & 0x1fffff)<<10) | (display == Panel::Display::Hidden && localPanel() ? 0x80000000u : 0);
        if (force || lastSample != sample) {
            status::post(engine.source, status::sampleMessage, sample);
            lastSample = sample;
        }
    }
    struct Probe {
        WPARAM key{};
        uint64_t source{}, revision{}, routes{}, page{};
        unsigned code{};
        ComPtr<ITfContext> context;
        std::string route;
    } probe;
    Preferences prefs;
    DeleteConfirmation removal;
    Client engine;
    Panel panel;
    ComPtr<ITfUIElementMgr> ui;
    ComPtr<Candidates> candidates;
    DWORD elementId{};
    bool uiOnly{};

    bool localPanel() const {
        return !uiOnly && (!candidates || candidates->local());
    }

    void endCandidates() {
        queued = {};
        auto old = std::move(candidates);
        if (!old) return;
        auto id = std::exchange(elementId, 0);
        auto mgr = ui;
        old->disconnect();
        if (mgr) mgr->EndUIElement(id);
    }

    void publishCandidates(ITfContext *ctx, const Frame &page) {
        if (page.words.empty()) {
            endCandidates();
            return;
        }
        auto mgr = ui;
        if (!mgr) return;
        auto current = candidates;
        if (!current) {
            auto before = revision;
            ComPtr<ITfDocumentMgr> doc;
            if (FAILED(ctx->GetDocumentMgr(doc.GetAddressOf())) || !doc ||
                before != revision || context.Get() != ctx) return;
            current.Attach(new Candidates(doc.Get()));
            current->snapshot(page);
            BOOL show = !uiOnly;
            DWORD id{};
            // Begin/Update may synchronously change focus or terminate composition.
            if (FAILED(mgr->BeginUIElement(current.Get(), &show, &id))) {
                current->disconnect();
                return;
            }
            if (before != revision || context.Get() != ctx || !composition || ui.Get() != mgr.Get()) {
                current->disconnect();
                mgr->EndUIElement(id);
                return;
            }
            candidates = current;
            elementId = id;
            current->bind(show, uiOnly, [this, identity=current.Get()](uint64_t token, UINT op, UINT row) {
                if (identity != candidates.Get() || localPanel()) return E_UNEXPECTED;
                return pick(revision, token, row, {}, op);
            }, [this](bool visible) {
                ComPtr<Tip> keep(this);
                queued = {};
                report();
                if (!visible) panel.hide();
                if (!editing) syncPreedit();
            });
        } else {
            current->snapshot(page);
        }
        if (!localPanel()) panel.hide();
        report();
    }

    DWORD editSink = TF_INVALID_COOKIE, layoutSink = TF_INVALID_COOKIE;
    Frame lastPage;
    ULONGLONG announced{};
    status::Mode lastMode = status::Idle;

    EditDraft pluginTask;
    EditDraft::Result delivery{};
    bool confirmingTask = false;
    uint64_t taskFrame{};
    HWND taskTimer{}, taskOwner{};
    ComPtr<ITfRange> taskCaret;
    ComPtr<ITfContext> waitingModifier;
    ActionGesture gesture;
    RECT taskAnchor{};

    void stopTask() {
        ++taskEpoch;
        previewPending = taskVisible = false;
        preview.clear();
        taskLabel.clear();
        ++taskFrame;
        waitingModifier.Reset();
        gesture.reset();
        delivery = {};
        confirmingTask = false;
        if (pluginTask.active()) pluginTask.cancel();
        taskCaret.Reset();
        if (taskTimer) panel.hide();
        if (taskTimer) {
            KillTimer(taskTimer, 1);
            RemoveWindowSubclass(taskTimer, taskEvents, 1);
            DestroyWindow(std::exchange(taskTimer, nullptr));
        }
    }

    static LRESULT CALLBACK taskEvents(HWND w, UINT msg, WPARAM key, LPARAM data,
                                        UINT_PTR, DWORD_PTR ptr) {
        if (msg != WM_TIMER || (key != 1 && key != 2 && key != 3))
            return DefSubclassProc(w, msg, key, data);
        ComPtr<Tip> tip(reinterpret_cast<Tip *>(ptr));
        try {
            if (key == 3) {
                KillTimer(w,3);
                tip->refreshRouting();
            } else if (key == 2) {
                KillTimer(w, 2);
                if (tip->lastPage.pending && tip->composition)
                    tip->pick(tip->revision, tip->lastPage.token, UINT_MAX);
            } else tip->pollTask();
        } catch (...) { tip->cancel(); }
        return 0;
    }

    bool focusedDocument(ITfContext *ctx) {
        ComPtr<ITfDocumentMgr> doc;
        ComPtr<ITfContext> top;
        return ctx && manager && !restricted(ctx) &&
            manager->GetFocus(doc.GetAddressOf()) == S_OK && doc &&
            doc->GetTop(top.GetAddressOf()) == S_OK && top.Get() == ctx;
    }
    bool taskFocused(ITfContext *ctx) {
        return !engine.privateMode && GetFocus() == taskOwner && focusedDocument(ctx);
    }

    static std::string utf8Text(const std::wstring &s) {
        int n = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, s.data(), int(s.size()), nullptr, 0, nullptr, nullptr);
        std::string out(n, 0);
        if (n) WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, s.data(), int(s.size()), out.data(), n, nullptr, nullptr);
        return out;
    }
    bool reviewConversion(unsigned key) {
        Frame frame;
        if (!engine.key(module, INK_DRAFT_KEY, frame, 0, key, prefs.application())) {
            cancel();
            return true;
        }
        if (!frame.handled) return false;
        pluginTask.converted(utf8Text(frame.commit),utf8Text(frame.display),frame.composing,unsigned(frame.words.size()),
                        [&](unsigned i) {return utf8Text(frame.words[i]);});
        return true;
    }
    void showTask(std::wstring text) {
        taskLabel = text;
        if (!taskVisible) { if (pluginTask.reviewing()) cancel(); return; }
        if (text.empty() && !pluginTask.custom()) {
            panel.hide();
            return;
        }
        if (!pluginTask.reviewing() && text.size() > 38) {
            size_t start = text.size() - 36;
            if (IS_LOW_SURROGATE(text[start])) ++start;
            text = L"…" + text.substr(start);
        }
        Frame page;
        page.token = ++taskFrame;
        page.display = L"  " + text + L"  ";
        page.native = !pluginTask.custom();
        if (!page.native) {
            auto json = pluginTask.details();
            auto units = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, json.data(),
                                             int(json.size()), nullptr, 0);
            if (!units || units > 65535) { cancel(); return; }
            // Existing panel wire format, page 1 with no candidate rows.
            std::wstring packet{0, 0, 1, 0, wchar_t(units)};
            packet.resize(5 + units);
            MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, json.data(), int(json.size()),
                                packet.data()+5, units);
            auto bytes = reinterpret_cast<const unsigned char *>(packet.data());
            page.visual.assign(bytes, bytes + packet.size()*sizeof(wchar_t));
        }
        panel.show(GetAncestor(taskOwner, GA_ROOT), taskAnchor, page, module,
            [this](uint64_t id, unsigned, std::string command) {
                if (id != taskFrame || !pluginTask.active()) return;
                if (command == "cancel:") cancel();
                else if (command == "dispatch:confirm\n") pluginTask.edit(EditDraft::Accept);
            });
    }

    CandidatePoll candidatePoll;
    bool armTaskTimer(UINT delay, UINT_PTR timer = 1) {
        if (!taskTimer) {
            taskTimer = CreateWindowExW(0, L"STATIC", L"", 0, 0, 0, 0, 0, HWND_MESSAGE,
                                          nullptr, module, nullptr);
            if (!taskTimer || !SetWindowSubclass(taskTimer, taskEvents, 1, DWORD_PTR(this)))
                return false;
        }
        return SetTimer(taskTimer, timer, delay, nullptr) != 0;
    }

    static bool otherModifierDown(unsigned key) {
        for (unsigned k : {VK_LCONTROL, VK_RCONTROL, VK_LMENU, VK_RMENU, VK_LSHIFT, VK_RSHIFT, VK_LWIN, VK_RWIN})
            if (k != key && (GetKeyState(k) & 0x8000)) return true;
        return false;
    }

    // A repeat and its key-up belong only to an accepted physical press,
    // including when the task has already completed or been cancelled.
    std::unordered_set<WPARAM> commandKeys, editKeys;
    PluginLink plugins;
    unsigned pluginCaps() { return unsigned(localPanel()) | 2u; }
    bool pluginRoute(bool invoke) {
        return !engine.privateMode && plugins.route(prefs.route, pluginCaps(), invoke);
    }
    HRESULT startEditDraft(ITfContext *ctx, TfEditCookie ec, unsigned vk, bool toggle) {
        if (!pluginRoute(false)) return S_FALSE;
        taskOwner = GetFocus();
        if (!taskOwner || !taskFocused(ctx)) return S_FALSE;
        TF_SELECTION sel{};
        ULONG found{};
        if (ctx->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &found) != S_OK || !found)
            return S_FALSE;
        ComPtr<ITfRange> caret;
        caret.Attach(sel.range);
        BOOL empty{};
        if (!caret || caret->IsEmpty(ec, &empty) != S_OK ||
            !EditDraft::canStart(uiOnly || engine.privateMode, composition.Get() != nullptr, !empty) ||
            sensitive(ctx, ec, caret.Get(), false)) return S_FALSE;
        auto sample = caret::read(ctx, ec, caret.Get(), nullptr);
        anchorKind = sample.kind;
        report();
        if (!sample || !taskFocused(ctx)) return S_FALSE;
        taskVisible = true;
        taskAnchor = sample.rect;
        auto channel = plugins.connect(pluginCaps());
        if (!armTaskTimer(20) || !pluginTask.start(std::move(channel), vk, toggle, prefs.route, {engine.source, localPanel(), true, true})) {
            stopTask();
            return S_FALSE;
        }
        taskCaret = caret;
        context = ctx;
        observe();
        return S_OK;
    }

    bool atTaskCaret(ITfContext *ctx, TfEditCookie ec) {
        TF_SELECTION sel{};
        ULONG found{};
        if (!taskCaret || !taskFocused(ctx) ||
            ctx->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &found) != S_OK || !found)
            return false;
        ComPtr<ITfRange> range;
        range.Attach(sel.range);
        LONG a{}, b{};
        return range && !sensitive(ctx, ec, range.Get(), false) &&
            range->CompareStart(ec, taskCaret.Get(), TF_ANCHOR_START, &a) == S_OK &&
            range->CompareEnd(ec, taskCaret.Get(), TF_ANCHOR_END, &b) == S_OK && !a && !b;
    }

    static bool taskText(const std::string &text, std::wstring &words) {
        words.resize(text.size());
        if (text.empty()) return true;
        int n = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text.data(), int(text.size()),
                                    words.data(), int(words.size()));
        words.resize(n);
        return n != 0;
    }

    void pollTask() {
        if (auto holdKey = gesture.hold(); waitingModifier && holdKey) {
            KillTimer(taskTimer, 1);
            auto ctx = waitingModifier;
            auto epoch = taskEpoch;
            auto source = engine.source;
            auto id = revision;
            ComPtr<Tip> keep(this);
            auto hr = edit(ctx.Get(), client, TF_ES_READ | TF_ES_ASYNCDONTCARE,
                [this, keep, ctx, holdKey, epoch, source, id](TfEditCookie ec) -> HRESULT {
                    if (epoch != taskEpoch || waitingModifier.Get() != ctx.Get()) return S_FALSE;
                    waitingModifier.Reset();
                    prefs.refresh(modeState);
                    if (editing || composition || revision != id || source != engine.source ||
                        !taskFocused(ctx.Get()) || gesture.hold() != holdKey ||
                        prefs.pluginAction(holdKey) != startTask || !gesture.matches(prefs.route) ||
                        !(GetAsyncKeyState(holdKey) & 0x8000) || otherModifierDown(holdKey)) {
                        stopTask();
                        return S_FALSE;
                    }
                    auto result = startEditDraft(ctx.Get(), ec, holdKey, false);
                    if (result != S_OK && epoch == taskEpoch) stopTask();
                    return result;
                });
            if (FAILED(hr) && epoch == taskEpoch) { report(Request); stopTask(); }
            return;
        }
        if (editing || !pluginTask.active()) return;
        auto ctx = context;
        auto result = pluginTask.poll(engine.source, taskFocused(ctx.Get()) && !restricted(ctx.Get()));
        if (result.kind == EditDraft::None) return;
        if (result.kind == EditDraft::Cancelled) { cancel(); return; }
        std::wstring words;
        if (result.kind == EditDraft::Failed || !taskText(result.text, words)) {
            cancel();
            MessageBeep(MB_ICONWARNING);
            return;
        }
        if (!result.terminal()) {
            // Overlay-only events never acquire a document write lock.
            if (pluginTask.editorUpdated()) {
                if (!taskText(pluginTask.editorText(), preview)) { cancel(); return; }
                if (!previewPending) {
                    previewPending = true;
                    auto epoch = taskEpoch, source = engine.source, id = revision;
                    ComPtr<Tip> keep(this);
                    auto hr = edit(ctx.Get(), client, TF_ES_ASYNCDONTCARE,
                        [this, keep, ctx, epoch, source, id](TfEditCookie ec) -> HRESULT {
                            if (epoch != taskEpoch || !previewPending) return S_FALSE;
                            previewPending = false;
                            if (source != engine.source || id != revision || ctx.Get() != context.Get() ||
                                editing || !pluginTask.active() || !atTaskCaret(ctx.Get(), ec)) {
                                cancel();
                                return S_FALSE;
                            }
                            Frame page;
                            page.display = std::move(preview);
                            editing = true;
                            auto result = replace(ctx.Get(), ec, page.display, unsigned(page.display.size()), false, page);
                            editing = false;
                            if (result != S_OK && epoch == taskEpoch) cancel();
                            return result;
                        });
                    if (FAILED(hr)) { if (epoch == taskEpoch) { report(Request); cancel(); } return; }
                }
                if (!pluginTask.active()) return;
            }
            showTask(std::move(words));
            return;
        }
        ++taskEpoch;
        previewPending = false;
        KillTimer(taskTimer, 1);
        if (words.empty()) { cancel(); return; }
        // No transport waits while holding the application's write lock.
        Frame finalText;
        if (!taskFocused(ctx.Get()) ||
            !engine.key(module, INK_FINAL_TEXT, finalText, 0, 0, prefs.application(), result.text) ||
            !finalText.handled || (finalText.commit.empty() && !finalText.composing)) {
            cancel();
            return;
        }
        words = std::move(finalText.commit);
        // A delayed lock may run after a focus change, cancellation or a new key.
        auto id = revision;
        const auto target = engine.source;
        const auto epoch = taskEpoch;
        delivery = {EditDraft::Commit, {}, std::move(result.permission)};
        ComPtr<Tip> keep(this);
        auto hr = edit(ctx.Get(), client, TF_ES_ASYNCDONTCARE,
            [this, keep, ctx, id, target, epoch, words = std::move(words), proposal = std::move(finalText)](TfEditCookie ec) mutable -> HRESULT {
                if (epoch != taskEpoch || revision != id || target != engine.source || !taskCaret || ctx.Get() != context.Get()) return S_FALSE;
                if (!atTaskCaret(ctx.Get(), ec) || engine.privateMode || (!proposal.composing && !delivery.authorize())) {
                    report(Stale);
                    cancel();
                    return S_FALSE;
                }
                if (proposal.composing) {
                    // Keep the permit until acceptance under the target write lock.
                    taskCaret.Reset();
                    taskVisible = false;
                    confirmingTask = true;
                    if (proposal.pending) armTaskTimer(candidatePoll.next(false), 2);
                    editing = true;
                    auto hr = replace(ctx.Get(), ec, L"", 0, false, proposal);
                    editing = false;
                    if (hr != S_OK) cancel();
                    return hr;
                }
                editing = true;
                HRESULT result;
                const auto previousWrites = writes;
                if (composition) {
                    Frame page;
                    result = replace(ctx.Get(), ec, words, unsigned(words.size()), true, page);
                } else {
                    ComPtr<ITfInsertAtSelection> insert;
                    result = ctx.As(&insert);
                    if (SUCCEEDED(result))
                        result = insert->InsertTextAtSelection(ec, TF_IAS_NOQUERY, words.c_str(),
                                                               LONG(words.size()), nullptr);
                }
                editing = false;
                if (target != engine.source) return result;
                if (result != S_OK && !engine.privateMode) {
                    Frame ack;
                    engine.key(module, INK_DELIVERED, ack, proposal.receipt, writes != previousWrites ? 2 : 3, prefs.application());
                }
                if (FAILED(result)) { if (!fault) report(Write); cancel(); return result; }
                if (result == S_OK) {
                    delivered(words);
                    if (!engine.privateMode) {
                        Frame ack;
                        engine.key(module, INK_DELIVERED, ack, proposal.receipt, 0, prefs.application());
                    }
                }
                reset();
                return result;
            });
        if (FAILED(hr) && id == revision) { report(Request); cancel(); }
    }

    void delivered(const std::wstring &value) {
        if (value.empty() || engine.privateMode) return;
        unsigned n=0;
        for (auto c:value) if (c < 0xdc00 || c > 0xdfff) ++n;
        status::post(engine.source, status::commitMessage, n);
    }

    void announce(bool flash = false, bool play = false) {
        if (!supported || !manager) return;
        if (!engine.source) engine.source = status::newSource();
        plugins.bind(module, (prefs.pluginKeys || taskCaret) && !engine.privateMode ? engine.source : 0, prefs.application());
        auto mode = engine.privateMode ? (modeState.processing() ? status::PrivateChinese : status::PrivateEnglish)
                                       : (modeState.processing() ? status::Chinese : status::English);
        auto now = GetTickCount64();
        if (language) language->sync(modeState.processing(), lastMode == status::Idle);
        if (flash || lastMode != mode || now - announced >= 1000) {
            status::publish(engine.source, mode, flash, play);
            report(None, true);
            lastMode = mode;
            announced = now;
        }
    }

    void offer() {
        if (!focused || !modeState.processing() || engine.privateMode || !(prefs.feedback() & 1)) return;
        ComPtr<Tip> keep(this);
        auto ctx = focused;
        edit(ctx.Get(), client, TF_ES_ASYNC,
             [this, keep, ctx, source = engine.source, id = revision](TfEditCookie ec) -> HRESULT {
            if (!manager || editing || composition || pluginTask.active() || source != engine.source ||
                revision != id || ctx.Get() != focused.Get() || !focusedDocument(ctx.Get()) ||
                !modeState.processing() || engine.privateMode || restricted(ctx.Get())) return S_FALSE;
            TF_SELECTION sel{};
            ULONG n{};
            if (ctx->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &n) != S_OK || !n) return S_FALSE;
            ComPtr<ITfRange> range;
            range.Attach(sel.range);
            BOOL empty = FALSE;
            if (!range || range->IsEmpty(ec, &empty) != S_OK || !empty) return S_FALSE;
            return process(ctx.Get(), ec, INK_OFFER);
        });
    }

    void refreshRouting() {
        if (!focused || !focusedDocument(focused.Get()) || engine.privateMode || editing || !engine.source) return;
        if (!composition) prefs.refresh(modeState);
        Frame data;
        engine.shift=engine.paired=false;
        if (engine.key(module,INK_ROUTING,data,0,0,prefs.application()) && engine.current(data.generation)) {
            prefs.applyRouting(data.routing,data.generation);
            announce();
        } else prefs.applyRouting({},0);
    }
    void focus(bool active) {
        ComPtr<ITfDocumentMgr> doc;
        ComPtr<ITfContext> top;
        HWND wnd = active ? GetFocus() : nullptr;
        if (wnd && manager && supported && manager->GetFocus(doc.GetAddressOf()) == S_OK && doc)
            doc->GetTop(top.GetAddressOf());
        if (top.Get() == focused.Get() && wnd == focusedWindow && (top || !engine.source)) return;
        if (engine.source || context || waitingModifier) {
            status::publish(engine.source, status::Idle);
            engine.source = 0;
            commandKeys.clear();
            editKeys.clear();
            plugins.reset();
            cancel();
        }
        prefs.applyRouting({},0);
        focused = top;
        focusedWindow = wnd;
        lastMode = status::Idle;
        fault = None;
        anchorKind = caret::Hidden;
        if (top && !restricted(top.Get())) {
            try {
                prefs.targetChanged();
                prefs.refresh(modeState);
                announce();
                refreshRouting();
                offer();
            } catch (...) {}
        }
    }

    void observe() {
        ComPtr<ITfSource> src;
        if (SUCCEEDED(context.As(&src))) {
            src->AdviseSink(__uuidof(ITfTextEditSink), static_cast<ITfTextEditSink *>(this), &editSink);
            src->AdviseSink(__uuidof(ITfTextLayoutSink), static_cast<ITfTextLayoutSink *>(this), &layoutSink);
        }
    }

    void detach(bool deferHide = false) {
        auto old = std::move(context);
        composition.Reset();
        lastPage = {};
        pendingLayout = 0;
        anchorKind = caret::Hidden;
        ++revision;
        if (!deferHide) panel.hide();
        DWORD a = std::exchange(editSink, TF_INVALID_COOKIE);
        DWORD b = std::exchange(layoutSink, TF_INVALID_COOKIE);
        endCandidates();
        report();
        ComPtr<ITfSource> src;
        if (old && SUCCEEDED(old.As(&src))) {
            if (a != TF_INVALID_COOKIE) src->UnadviseSink(a);
            if (b != TF_INVALID_COOKIE) src->UnadviseSink(b);
        }
    }

    void reset() {
        probe = {};
        stopTask();
        removal = {};
        prefs.released(0, 0, true);
        detach();
        engine.reset();
    }
    void cancel(DWORD flags = TF_ES_ASYNCDONTCARE) {
        auto old = composition;
        auto ctx = context;
        auto expected = lastPage.panelPreedit ? std::wstring{} : std::move(lastPage.display);
        reset();
        // A delayed cancellation may touch only the detached composition.
        if (old && ctx)
            edit(ctx.Get(), client, flags, [old, expected = std::move(expected)](TfEditCookie ec) {
                return discard(old.Get(), ec, expected);
            });
    }
    bool canPlay(ITfContext *ctx) {
        return !engine.privateMode && edit(ctx, client, TF_ES_READ | TF_ES_SYNC,
            [ctx](TfEditCookie ec) -> HRESULT {
                TF_SELECTION sel{};
                ULONG found{};
                if (ctx->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &found) != S_OK || !found)
                    return S_FALSE;
                ComPtr<ITfRange> range;
                range.Attach(sel.range);
                return range && !sensitive(ctx, ec, range.Get(), false) ? S_OK : S_FALSE;
            }) == S_OK;
    }

    unsigned key(ITfContext *ctx, WPARAM vk, LPARAM flags, bool test = false) {
        auto down = [](int k) { return (GetKeyState(k) & 0x8000) != 0; };
        if (editing || !manager || !supported || restricted(ctx)) return 0;
        try {
            if (ctx != focused.Get() || focusedWindow != GetFocus()) {
                if (test) return 0;
                focus(true);
            }
            if (ctx != focused.Get()) return 0;
            bool active = context.Get() == ctx && composition;
            if (!active && !test) prefs.refresh(modeState);
            if (!engine.privateMode && (!prefs.routeStamp() || !engine.current(prefs.generation))) {
                armTaskTimer(1,3);
                if (test && !active) return 0;
                if (!test) prefs.applyRouting({},0);
            }
            if (!test) announce();
            unsigned mods = unsigned(down(VK_CONTROL)) | (unsigned(down(VK_MENU)) << 1) |
                (unsigned(down(VK_LWIN) || down(VK_RWIN)) << 2) | (unsigned(down(VK_SHIFT)) << 3);
            const ShortcutState state{active, !lastPage.words.empty(), lastPage.tool,
                                      active && lastPage.url, lastPage.continuation};
            const unsigned position = (uint32_t(flags) >> 16) & 0x1ff;
            auto code = prefs.key(vk, state, modeState, mods, GetKeyState(VK_CAPITAL) & 1, position);
            // TSF has no Unix path or numeric passthrough option. Never advance
            // state during a probe, including when the key goes to the app.
            if (code && (code < INK_UP || startsInput(code)) && modeState.probe(code, active, false, false, !engine.privateMode && prefs.claims(code, position)))
                code = 0;
            if (!code && !mods && active && vk >= VK_F1 && vk < VK_F1 + lastPage.buttons)
                code = INK_F1 + unsigned(vk - VK_F1);
            // Interactive jobs require their own view. Never start an invisible
            // review or recording in a thread that only accepts TSF elements.
            if (code == runCommand || code == startTask || code == toggleTask) {
                if (engine.privateMode || (code != runCommand && uiOnly)) return 0;
                if (test && !pluginRoute(false)) return 0;
            }
            return code;
        } catch (...) {
            return 0;
        }
    }

    uint64_t modeRequest{};
    void switchLanguage(ITfContext *ctx, bool target, bool system = false) {
        const auto request = ++modeRequest;
        if (!ctx || ctx != focused.Get() || !engine.source || restricted(ctx)) return;
        if (target == modeState.processing() || editing) {
            if (language && system) language->sync(modeState.processing(), true);
            return;
        }
        auto source = engine.source, id = revision;
        const bool play = canPlay(ctx);
        if (request != modeRequest || source != engine.source || id != revision) return;
        ComPtr<ITfContext> held(ctx);
        ComPtr<Tip> keep(this);
        const auto change = modeState.request(target, composition && !taskCaret, prefs.pending);
        auto apply = [this, held, keep, source, id, request, target, play, change](TfEditCookie ec) -> HRESULT {
            if (request != modeRequest || engine.source != source || focused.Get() != held.Get() ||
                GetFocus() != focusedWindow || restricted(held.Get())) return S_FALSE;
            if (revision != id || editing || target == modeState.processing()) {
                if (language) language->sync(modeState.processing(), true);
                return S_FALSE;
            }
            if (change.pending) {
                editing = true;
                auto hr = process(held.Get(), ec, change.pending);
                editing = false;
                if (hr == S_OK && composition) return S_FALSE;
                if (hr != S_OK) {
                    if (source == engine.source && request == modeRequest) {
                        cancel();
                        if (language) language->sync(modeState.processing(), true);
                    }
                    return hr;
                }
            }
            if (engine.source != source || request != modeRequest) return S_FALSE;
            cancel();
            if (engine.source != source || request != modeRequest) return S_FALSE;
            if (!modeState.complete(change, true)) return S_FALSE;
            announce(true, play);
            if (!engine.privateMode) prefs.saveMode(modeState.processing());
            return S_OK;
        };
        if (change.pending) {
            auto hr = edit(ctx, client, system ? TF_ES_ASYNCDONTCARE : TF_ES_SYNC, apply);
            if (FAILED(hr) && engine.source == source && request == modeRequest) {
                report(Request);
                if (language) language->sync(modeState.processing(), true);
            }
        } else {
            apply(0);
        }
    }

    HRESULT replace(ITfContext *ctx, TfEditCookie ec, const std::wstring &text,
                    unsigned caret, bool finish, Frame &page) {
        if (!composition) {
            ComPtr<ITfInsertAtSelection> insert;
            ComPtr<ITfContextComposition> owner;
            ComPtr<ITfRange> here;
            if (FAILED(ctx->QueryInterface(IID_PPV_ARGS(insert.GetAddressOf()))) ||
                FAILED(ctx->QueryInterface(IID_PPV_ARGS(owner.GetAddressOf()))) ||
                FAILED(insert->InsertTextAtSelection(ec, TF_IAS_QUERYONLY, L"", 0, here.GetAddressOf())) ||
                !here || FAILED(owner->StartComposition(ec, here.Get(), this, composition.GetAddressOf())) ||
                !composition)
                return E_FAIL;
            context = ctx;
            if (!taskCaret) observe();
        }
        auto current = composition;
        if (!finish && !taskCaret) {
            publishCandidates(ctx, page);
            if (current.Get() != composition.Get() || ctx != context.Get()) return E_FAIL;
            // A host drawing the candidates needs the reading in its own control.
            page.panelPreedit = prefs.panelPreedit && localPanel();
        }
        return writeRange(ctx, ec, text, caret, finish, page, false);
    }

    // Show can arrive inside UpdateUIElement or later, without another key.
    // Relocate the existing reading without advancing the engine or issuing a new token.
    void syncPreedit() {
        if (!composition || !context || !candidates || taskCaret) return;
        const bool overlay = prefs.panelPreedit && localPanel();
        if (lastPage.panelPreedit == overlay) {
            if (localPanel() && !editing) OnLayoutChange(context.Get(), TF_LC_CHANGE, nullptr);
            return;
        }
        auto ctx = context;
        auto id = revision, token = lastPage.token;
        ComPtr<Tip> keep(this);
        auto hr = edit(ctx.Get(), client, TF_ES_ASYNC,
            [this, keep, ctx, id, token, overlay](TfEditCookie ec) -> HRESULT {
                if (editing || id != revision || !focusedDocument(ctx.Get()) || !editable(ctx.Get(), ec) ||
                    ctx.Get() != context.Get() || GetFocus() != focusedWindow || !composition || taskCaret ||
                    !candidates || revision != id || token != lastPage.token || lastPage.panelPreedit == overlay ||
                    overlay != (prefs.panelPreedit && localPanel())) return S_FALSE;
                Frame page = lastPage;
                page.panelPreedit = overlay;
                editing = true;
                HRESULT result = E_FAIL;
                try {
                    result = writeRange(ctx.Get(), ec, page.display, page.caret, false, page, true);
                } catch (...) { report(Write); }
                editing = false;
                return result;
            });
        if (FAILED(hr)) report(Request);
    }

    HRESULT writeRange(ITfContext *ctx, TfEditCookie ec, const std::wstring &text,
                       unsigned caret, bool finish, Frame &page, bool relocating) {
        auto current = composition;
        ComPtr<ITfRange> range;
        if (FAILED(current->GetRange(range.GetAddressOf())) || !range) return E_FAIL;

        // In panel mode the TSF range is only an anchor. Do not overwrite an
        // existing selection on a keystroke or when cancelling the reading.
        const bool overlay = !finish && page.panelPreedit;
        const bool hadInline = !lastPage.panelPreedit && !lastPage.display.empty();
        if (relocating && (!matchesReading(range.Get(), ec, hadInline ? text : std::wstring{}) ||
                           current.Get() != composition.Get() || overlay != (prefs.panelPreedit && localPanel())))
            return S_FALSE;
        if (hadInline && (finish || overlay)) markReading(ec, range.Get());
        if (finish && text.empty() && !hadInline) {
            detach();
            return current->EndComposition(ec);
        }
        const auto length = overlay ? 0 : text.size();
        if (!overlay || hadInline) {
            if (range->SetText(ec, 0, overlay ? L"" : text.c_str(), LONG(length)) != S_OK) {
                report(Write);
                return E_FAIL;
            }
            ++writes;
            if (current.Get() != composition.Get()) return E_ABORT;
            if (finish) lastPage.display.clear();
        }
        if (!finish) {
            // Keep cancellation matched to what SetText just wrote, even if
            // the application subsequently refuses to move the selection.
            lastPage = std::move(page);
            lastPage.commit.clear();
        }
        if (!overlay) {
            if (!finish && readingAtom) markReading(ec, range.Get(), readingAtom);
            auto failed = [&]() {
                report(Finish);
                if (finish && current.Get() == composition.Get()) {
                    detach();
                    current->EndComposition(ec);
                }
                return E_FAIL;
            };
            if (FAILED(range->Collapse(ec, TF_ANCHOR_END))) return failed();
            const unsigned anchor = finish ? caret : lastPage.anchor;
            const unsigned first = caret < anchor ? caret : anchor;
            const unsigned last = caret < anchor ? anchor : caret;
            if (last > length) return failed();
            LONG moved{};
            if (first < length) {
                const LONG delta = LONG(first) - LONG(length);
                if (FAILED(range->ShiftStart(ec, delta, &moved, nullptr)) || moved != delta)
                    return failed();
            }
            if (last < length) {
                const LONG delta = LONG(last) - LONG(length);
                if (FAILED(range->ShiftEnd(ec, delta, &moved, nullptr)) || moved != delta)
                    return failed();
            }
            const auto activeEnd = caret == anchor ? TF_AE_NONE : caret < anchor ? TF_AE_START : TF_AE_END;
            TF_SELECTION selection{range.Get(), {activeEnd, FALSE}};
            if (FAILED(ctx->SetSelection(ec, 1, &selection)) || current.Get() != composition.Get())
                return failed();
            if (!finish && taskCaret) {
                taskCaret = range;
                return S_OK;
            }
        }
        if (finish) {
            const bool committed = !text.empty() && !page.composing && !lastPage.words.empty();
            detach(committed);
            const auto id = revision;
            auto hr = current->EndComposition(ec);
            if (hr != S_OK) report(Finish);
            if (committed && id == revision) {
                if (hr == S_OK) panel.commit();
                else panel.hide();
            }
            return hr;
        }
        // Only expose behavior callbacks once the visible token and revision
        // agree. An application may select and finalize inside UpdateUIElement.
        auto id = revision;
        if (!relocating) {
            id = ++revision;
            if (auto mgr = ui; mgr && candidates) mgr->UpdateUIElement(elementId);
        }
        if (id == revision && current.Get() == composition.Get()) locate(ctx, ec, range.Get());
        return S_OK;
    }

    void locate(ITfContext *ctx, TfEditCookie ec, ITfRange *caret) {
        if (candidates && lastPage.panelPreedit != (prefs.panelPreedit && localPanel())) {
            syncPreedit();
            return;
        }
        if (!localPanel() || (lastPage.words.empty() && !lastPage.panelPreedit)) {
            panel.hide();
            return;
        }
        auto viewId = revision;
        auto sample = caret::read(ctx, ec, caret, composition.Get());
        if (viewId != revision || !localPanel()) return;
        anchorKind = sample.kind;
        report();
        if (!sample) { panel.hide(); return; }
        panel.show(sample.owner, sample.rect, lastPage, module,
            [this, viewId](uint64_t token, unsigned row, std::string command) { pick(viewId, token, row, std::move(command)); });
    }

    struct Step { UINT op{}, row{}; };
    struct Choice {
        uint64_t id{}, token{};
        Step last;
        std::vector<Step> prior;

        bool append(UINT op, UINT row) {
            switch (last.op) {
            case 0: case INK_HIGHLIGHT: case INK_UP: case INK_DOWN: case INK_PREV: case INK_NEXT:
                break;
            default:
                return false; // Already finalized or cancelled.
            }
            // Absolute rows refer to this snapshot. Relative moves must instead
            // start at the result of the previous move, including across pages.
            if (op == INK_PICK || op == INK_HIGHLIGHT || op == INK_ESC || op == INK_COMMIT_RAW)
                prior.clear();
            else if (op == INK_FINISH && last.op == INK_HIGHLIGHT)
                row = last.row;
            else if (last.op)
                prior.push_back(last);
            last = {op, row};
            return true;
        }
    } queued;
    HRESULT pick(uint64_t viewId, uint64_t token, unsigned row, std::string command = {}, UINT op = 0) {
        if ((!op && editing) || !composition || !context || viewId != revision || !token ||
            (op && (localPanel() || token != lastPage.token || row >= lastPage.words.size())))
            return S_FALSE;
        if (op) {
            bool pending = queued.id == viewId && queued.token == token;
            if (!pending) queued = {viewId, token, {}, {}};
            if (!queued.append(op, row)) return S_FALSE;
            if (pending) return S_OK;
        }
        // Clicks may run after a key, focus change or deactivation. Hold the COM
        // objects until TSF grants the write lock and recheck the focused document.
        ComPtr<Tip> keep(this);
        auto ctx = context;
        auto hr = edit(ctx.Get(), client, editing ? TF_ES_ASYNC : TF_ES_ASYNCDONTCARE,
             [this, keep, ctx, viewId, token, row, op, command = std::move(command)](TfEditCookie ec) mutable -> HRESULT {
            Choice choice;
            if (op) {
                if (queued.id != viewId || queued.token != token) return S_FALSE;
                choice = std::exchange(queued, Choice{});
                op = choice.last.op;
                row = choice.last.row;
            }
            if (viewId != revision || !manager || editing || !composition ||
                (row != UINT_MAX && (op ? localPanel() : !localPanel())) || token != lastPage.token ||
                ctx.Get() != context.Get() || !focusedDocument(ctx.Get()) || viewId != revision)
                return S_FALSE;
            editing = true;
            HRESULT result = E_FAIL;
            try {
                if (op == INK_ESC) {
                    auto old = composition;
                    auto expected = lastPage.panelPreedit ? std::wstring{} : lastPage.display;
                    reset();
                    result = discard(old.Get(), ec, expected);
                } else if (op) {
                    // TSF confirms a candidate, not the entire remaining composition.
                    if (op == INK_FINISH) op = INK_PICK;
                    const bool pointed = op == INK_PICK || op == INK_HIGHLIGHT;
                    result = process(ctx.Get(), ec, op, pointed ? token : 0, pointed ? row : 0, {}, choice.prior);
                } else if (!command.empty())
                    result = process(ctx.Get(), ec, INK_UI, token, 0, command);
                else if (row == UINT_MAX)
                    result = process(ctx.Get(), ec, INK_POLL, token);
                else if (row == Panel::Previous || row == Panel::Next)
                    result = process(ctx.Get(), ec, row == Panel::Previous ? INK_PREV : INK_NEXT, token);
                else
                    result = process(ctx.Get(), ec, INK_PICK, token, row);
            } catch (...) {}
            editing = false;
            if (FAILED(result))
                cancel();
            return result;
        });
        if (FAILED(hr) && queued.id == viewId) queued = {};
        return hr == TF_S_ASYNC ? S_OK : hr;
    }

    // Read only under the real input edit lock, before starting a composition.
    // TSF counts UTF-16 units; the plugin contract counts Unicode scalars.
    std::string preceding(ITfContext *ctx, TfEditCookie ec, ITfRange *selection, unsigned limit) {
        BOOL empty{};
        ComPtr<ITfRange> range;
        if (!focusedDocument(ctx) || selection->IsEmpty(ec, &empty) != S_OK || !empty ||
            selection->Clone(range.GetAddressOf()) != S_OK || !range) return {};
        LONG moved{};
        if (FAILED(range->ShiftStart(ec, -LONG(2 * limit), &moved, nullptr)) || moved >= 0)
            return {};
        std::wstring text(2 * limit, 0);
        ULONG got{};
        if (FAILED(range->GetText(ec, 0, text.data(), ULONG(text.size()), &got)) ||
            got > text.size() || got != ULONG(-moved)) return {};
        text.resize(got);
        size_t start = got;
        for (unsigned i = 0; i < limit && start; ++i) {
            --start;
            if (start && IS_LOW_SURROGATE(text[start]) && IS_HIGH_SURROGATE(text[start - 1])) --start;
        }
        auto value = utf8Text(text.substr(start));
        return value.find('\0') == std::string::npos ? value : std::string{};
    }

    bool editable(ITfContext *ctx, TfEditCookie ec, std::string *before = nullptr) {
        TF_SELECTION sel{};
        ULONG found{};
        if (ctx->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &found) != S_OK || !found)
            return false;
        ComPtr<ITfRange> selected;
        selected.Attach(sel.range);
        if (!selected || blockedControl() || sensitive(ctx, ec, selected.Get(), prefs.smart))
            return false;
        if (before && !composition && !engine.privateMode && focused.Get() == ctx) {
            const auto limit = prefs.beforeCursor();
            if (limit && (prefs.smart || !sensitive(ctx, ec, selected.Get(), true)))
                *before = preceding(ctx, ec, selected.Get(), limit);
        }
        if (composition) {
            ComPtr<ITfRange> range;
            LONG start{}, end{};
            if (FAILED(composition->GetRange(range.GetAddressOf())) || !range ||
                FAILED(selected->CompareStart(ec, range.Get(), TF_ANCHOR_START, &start)) ||
                FAILED(selected->CompareEnd(ec, range.Get(), TF_ANCHOR_END, &end)) ||
                start < 0 || end > 0)
                return false;
        }
        return true;
    }

    HRESULT process(ITfContext *ctx, TfEditCookie ec, unsigned code,
                    uint64_t token = 0, unsigned row = 0, std::string_view command = {},
                    const std::vector<Step> &prior = {}, uint32_t physical = 0) {
        std::string before;
        if (extensionAction(code)) {
            token=composition ? lastPage.token : prefs.routeStamp();
            if (!token || !engine.current(prefs.generation)) return S_FALSE;
        }
        if (!editable(ctx, ec, !token && startsInput(code) && !composition && !engine.privateMode &&
                engine.current(prefs.generation) ? &before : nullptr)) return E_FAIL;
        if (code == pickSecond || code == pickThird) {
            token = lastPage.token;
            row = pickRow(code);
            if (!token || row >= lastPage.words.size())
                return S_OK;
            code = INK_PICK;
        } else if (code == INK_REMOVE || code == INK_FIRST || code == INK_LAST) {
            token = lastPage.token;
            row = lastPage.selected;
            if (!token || !(lastPage.actions & (code == INK_REMOVE ? INK_CAN_REMOVE : INK_CAN_EDGE)))
                return S_OK;
            if (code == INK_REMOVE && !removal.confirm(token, GetTickCount64())) {
                MessageBeep(MB_ICONWARNING);
                return S_OK;
            }
        }
        removal = {};
        // Under one TSF lock, publish only the final frame. Never apply an
        // absolute row from an old page to the result of a relative move.
        for (auto step : prior) {
            Frame moved;
            const bool highlight = step.op == INK_HIGHLIGHT;
            engine.shift = engine.paired = false;
            if (!engine.key(module, step.op, moved, highlight ? lastPage.token : 0,
                            highlight ? step.row : 0, prefs.application())) {
                report(Transport);
                return E_FAIL;
            }
            // the engine can decline a move at a page boundary and still return the current selection.
            if (!moved.commit.empty() || moved.words.empty() || !moved.token || (highlight && !moved.handled))
                return E_FAIL;
            if (code == INK_PICK) {
                token = moved.token;
                row = moved.selected;
            }
        }
        engine.shift = code != INK_PICK && (GetKeyState(VK_SHIFT) & 0x8000);
        engine.paired = pairMode(prefs.paired && !engine.privateMode, true, false) == PairMode::WithCursor;
        Frame page;
        if (!engine.key(module, code, page, token, row, prefs.application(), command, physical, before)) {
            report(Transport);
            return E_FAIL;
        }
        if (!engine.privateMode && engine.current(page.generation))
            prefs.applyRouting(page.routing,page.generation);
        if (page.pending) armTaskTimer(candidatePoll.next(code == INK_POLL), 2);
        else if (taskTimer) KillTimer(taskTimer, 2);
        if (!page.handled && (prior.empty() || !page.token || page.words.empty()))
            return S_FALSE;
        page.native = prefs.native;
        if (confirmingTask && (!page.composing || page.resuming)) {
            const bool allowed = page.commit.empty() || (!engine.privateMode && delivery.authorize());
            delivery = {};
            confirmingTask = false;
            if (!allowed) { report(Stale); cancel(); return S_OK; }
        }
        if (!page.composing && page.commit.empty() && !composition)
            return S_OK;
        if (!page.commit.empty() || !page.composing) {
            const auto target = engine.source;
            const auto previousWrites = writes;
            auto hr = replace(ctx, ec, page.commit, unsigned(page.commit.size()) - page.trailing, true, page);
            if (target != engine.source) return hr;
            if (hr == S_OK) delivered(page.commit);
            if (!page.commit.empty() && !engine.privateMode && target == engine.source) {
                Frame ack;
                const unsigned outcome = hr == S_OK ? 0 : writes != previousWrites ? 2 : FAILED(hr) ? 1 : 3;
                if (engine.key(module, INK_DELIVERED, ack, page.receipt, outcome, prefs.application())
                    && !outcome && !page.composing && (prefs.feedback() & 1)) offer();
            }
            if (hr != S_OK) return hr;
        }
        if (page.composing)
            return replace(ctx, ec, page.display, page.caret, false, page);
        return S_OK;
    }

  public:
    Tip() {
        panel.onDisplay = [this](Panel::Display value) { display = value; report(); };
    }
    ~Tip() { panel.onDisplay = {}; if (language) language->stop(); endCandidates(); stopTask(); }
    HRESULT STDMETHODCALLTYPE EnumDisplayAttributeInfo(IEnumTfDisplayAttributeInfo **out) override {
        if (!out) return E_POINTER;
        *out = new (std::nothrow) Readings;
        return *out ? S_OK : E_OUTOFMEMORY;
    }
    HRESULT STDMETHODCALLTYPE GetDisplayAttributeInfo(REFGUID id, ITfDisplayAttributeInfo **out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (id != readingId) return E_INVALIDARG;
        *out = new (std::nothrow) Reading;
        return *out ? S_OK : E_OUTOFMEMORY;
    }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id, void **out) override {
        return Object::QueryInterface(id == __uuidof(ITfTextInputProcessor)
                                      ? __uuidof(ITfTextInputProcessorEx) : id, out);
    }
    HRESULT STDMETHODCALLTYPE Activate(ITfThreadMgr *mgr, TfClientId id) override {
        return ActivateEx(mgr, id, 0);
    }
    HRESULT STDMETHODCALLTYPE ActivateEx(ITfThreadMgr *mgr, TfClientId id, DWORD flags) override {
        if (!mgr || manager)
            return E_UNEXPECTED;
        ComPtr<ITfKeystrokeMgr> keys;
        ComPtr<ITfSource> source;
        if (FAILED(mgr->QueryInterface(IID_PPV_ARGS(keys.GetAddressOf()))) ||
            FAILED(mgr->QueryInterface(IID_PPV_ARGS(source.GetAddressOf()))))
            return E_NOINTERFACE;
        uiOnly = (flags & (TF_TMF_UIELEMENTENABLEDONLY | TF_TMF_IMMERSIVEMODE)) != 0;
        supported = !(flags & TF_TMF_SECUREMODE);
        if (supported && FAILED(mgr->QueryInterface(IID_PPV_ARGS(ui.GetAddressOf()))) && uiOnly)
            return E_NOINTERFACE;
        manager = mgr;
        client = id;
        auto hr = source->AdviseSink(__uuidof(ITfThreadMgrEventSink),
                                     static_cast<ITfThreadMgrEventSink *>(this), &cookie);
        if (SUCCEEDED(hr)) {
            source->AdviseSink(__uuidof(ITfThreadFocusSink),
                               static_cast<ITfThreadFocusSink *>(this), &threadCookie);
            hr = keys->AdviseKeyEventSink(id, this, TRUE);
            keysAdvised = SUCCEEDED(hr);
        }
        if (FAILED(hr))
            Deactivate();
        else if (supported) {
            ComPtr<ITfCategoryMgr> categories;
            if (SUCCEEDED(CoCreateInstance(CLSID_TF_CategoryMgr, nullptr, CLSCTX_INPROC_SERVER,
                                           IID_PPV_ARGS(categories.GetAddressOf()))))
                categories->RegisterGUID(readingId, &readingAtom);
            language.Attach(new (std::nothrow) Language);
            if (language) language->start(mgr, id, [this](bool value) {
                ComPtr<Tip> keep(this);
                if (focusedWindow && GetFocus() == focusedWindow &&
                    GetWindowThreadProcessId(GetForegroundWindow(), nullptr) == GetCurrentThreadId())
                    switchLanguage(focused.Get(), value, true);
            });
            if (GetFocus()) focus(true);
        }
        return hr;
    }
    HRESULT STDMETHODCALLTYPE Deactivate() override {
        if (manager) {
            if (auto old = std::move(language)) old->stop();
            focus(false);
            ComPtr<ITfKeystrokeMgr> keys;
            ComPtr<ITfSource> source;
            if (keysAdvised && SUCCEEDED(manager.As(&keys)))
                keys->UnadviseKeyEventSink(client);
            keysAdvised = false;
            if (SUCCEEDED(manager.As(&source))) {
                if (threadCookie != TF_INVALID_COOKIE)
                    source->UnadviseSink(threadCookie);
                if (cookie != TF_INVALID_COOKIE)
                    source->UnadviseSink(cookie);
            }
            threadCookie = TF_INVALID_COOKIE;
            cookie = TF_INVALID_COOKIE;
            ui.Reset();
            manager.Reset();
        }
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnTestKeyDown(ITfContext *ctx, WPARAM vk, LPARAM flags, BOOL *eat) override {
        probe = {};
        if ((commandKeys.contains(vk) || editKeys.contains(vk)) && (flags & (1L << 30))) { *eat = TRUE; return S_OK; }
        // TSF never calls OnKeyDown for a passed-through modifier. Arm only
        // the timer here and let the application receive both modifier edges.
        const auto mod = Preferences::modifier(vk, flags);
        const auto edge = gesture.event(mod, false);
        if (edge == ActionGesture::Repeat) { *eat = FALSE; return S_OK; }
        if (edge == ActionGesture::CancelTap) waitingModifier.Reset();
        if (edge == ActionGesture::CancelHold) {
            if (waitingModifier) waitingModifier.Reset();
            else if (vk != VK_ESCAPE) { *eat = TRUE; return S_OK; }
        }
        if (taskCaret) {
            if (pluginTask.reviewing() && !mod) { *eat = TRUE; return S_OK; }
            if (mod && pluginTask.toggled() && pluginTask.held(mod) && !otherModifierDown(mod)) {
                gesture.arm(mod, true, prefs.route);
                *eat = FALSE;
                return S_OK;
            }
            if ((!mod && pluginTask.held(unsigned(vk))) || vk == VK_ESCAPE) { *eat = TRUE; return S_OK; }
            if (vk == VK_CONTROL || vk == VK_MENU || vk == VK_SHIFT ||
                vk == VK_LWIN || vk == VK_RWIN || (vk >= VK_LSHIFT && vk <= VK_RMENU)) {
                *eat = FALSE;
                return S_OK;
            }
            *eat=TRUE; return S_OK;
        }
        const auto decision = key(ctx, vk, flags, true);
        if ((flags & (1L << 30)) && (decision == startTask || decision == toggleTask || decision == runCommand)) {
            *eat = FALSE;
            return S_OK;
        }
        *eat = decision != 0;
        if (*eat) {
            probe.key = vk;
            probe.source = engine.source;
            probe.revision = revision;
            probe.routes=prefs.routeStamp();
            probe.page=lastPage.token;
            probe.code = decision;
            probe.context = ctx;
            if (decision == startTask || decision == toggleTask || decision == runCommand) probe.route = prefs.route;
        }
        if (supported && manager && !editing) {
            prefs.track(vk, flags);
            if (mod && !(flags & (1L << 30)) && !composition && !engine.privateMode && !uiOnly &&
                !restricted(ctx) && !otherModifierDown(mod)) {
                auto action = prefs.pluginAction(mod);
                if (action) {
                    *eat = FALSE;
                    waitingModifier = ctx;
                    taskOwner = GetFocus();
                    gesture.arm(mod, action == toggleTask, prefs.route);
                    if (!taskOwner || (gesture.hold() && !armTaskTimer(ActionGesture::holdMs))) { gesture.reset(); waitingModifier.Reset(); }
                }
            }
        }
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnKeyDown(ITfContext *ctx, WPARAM vk, LPARAM flags, BOOL *eat) override {
        *eat = FALSE;
        auto tested = std::exchange(probe, Probe{});
        if ((commandKeys.contains(vk) || editKeys.contains(vk)) && (flags & (1L << 30))) { *eat = TRUE; return S_OK; }
        if (editing || !manager || !supported || restricted(ctx)) return S_OK;
        if (tested.code && (tested.key != vk || tested.context.Get() != ctx ||
                            tested.source != engine.source || tested.revision != revision || tested.routes!=prefs.routeStamp() ||
                            (extensionAction(tested.code) && tested.page!=lastPage.token)))
            return S_OK;
        if (context && context.Get() != ctx)
            cancel();
        if (taskCaret) {
            if (pluginTask.reviewing()) {
                *eat = TRUE;
                unsigned op = 0;
                std::string input;
                switch (vk) {
                case VK_ESCAPE: op = INK_ESC; break;
                case VK_RETURN: op = INK_ENTER; break;
                case VK_BACK: op = INK_BACK; break;
                case VK_DELETE: op = INK_DELETE; break;
                case VK_LEFT: op = INK_LEFT; break;
                case VK_RIGHT: op = INK_RIGHT; break;
                case VK_HOME: op = INK_HOME; break;
                case VK_END: op = INK_END; break;
                case VK_PRIOR: op = INK_PREV; break;
                case VK_NEXT: op = INK_NEXT; break;
                default: {
                    BYTE state[256];
                    WCHAR chars[8];
                    if (!GetKeyboardState(state)) break;
                    int n = ToUnicode(UINT(vk), (flags >> 16) & 255, state, chars, 8, 4);
                    if (n > 0 && chars[0] >= 32) input = utf8Text(std::wstring(chars, n));
                }
                }
                if (!pluginTask.reviewKey(op, input, modeState.processing(),
                        [this](unsigned code) { return reviewConversion(code); })) cancel();
                return S_OK;
            }
            if (pluginTask.held(unsigned(vk))) {
                if (pluginTask.toggled() && !(flags & (1L << 30))) {
                    if (key(ctx, vk, flags) == toggleTask && pluginTask.matchesRoute(prefs.route)) {
                        pluginTask.finish();
                        editKeys.insert(vk);
                        *eat = TRUE;
                        return S_OK;
                    }
                } else {
                    *eat = TRUE;
                    return S_OK;
                }
            }
            cancel();
            if (vk == VK_ESCAPE) { *eat = TRUE; return S_OK; }
        }
        const auto code = tested.code ? tested.code : key(ctx, vk, flags);
        if (extensionAction(code) && (flags & (1L << 30))) { *eat=TRUE; return S_OK; }
        if (!engine.privateMode && prefs.routeStamp() && !engine.current(prefs.generation)) {
            prefs.applyRouting({},0);
            armTaskTimer(1,3);
            if (extensionAction(code)||code==runCommand||code==startTask||code==toggleTask) return S_OK;
        }
        if (!tested.route.empty()) prefs.route = std::move(tested.route);
        if (code == runCommand) {
            if (!(flags & (1L << 30)) && ctx == focused.Get() && GetFocus() == focusedWindow &&
                !pluginTask.active() && canPlay(ctx) && pluginRoute(true)) {
                *eat = TRUE;
                commandKeys.insert(vk);
            }
            return S_OK;
        }
        if (code == startTask || code == toggleTask) {
            if (flags & (1L << 30)) return S_OK;
            auto result = edit(ctx, client, TF_ES_READ | TF_ES_SYNC, [this, ctx, vk, code](TfEditCookie ec) {
                return startEditDraft(ctx, ec, unsigned(vk), code == toggleTask);
            });
            if (FAILED(result)) cancel();
            *eat = result == S_OK;
            if (*eat) editKeys.insert(vk);
            return S_OK;
        }
        if (!code)
            return S_OK;
        if (code == toggleMode || code == togglePrivate) {
            try {
                if (!(flags & (1L << 30))) {
                    if (code == toggleMode)
                        switchLanguage(ctx, !modeState.processing());
                    else {
                        cancel();
                        engine.privateMode = !engine.privateMode;
                        prefs.applyRouting({},0);
                        if (!engine.privateMode) armTaskTimer(1,3);
                        announce(true);
                    }
                }
                *eat = TRUE;
            } catch (...) {}
            return S_OK;
        }
        if (code == INK_REMOVE && (flags & (1L << 30))) {
            *eat = TRUE;
            return S_OK;
        }
        editing = true;
        const auto beforeWrite = writes;
        // No engine mutation during OnTestKeyDown or without a TSF write lock.
        auto before = revision;
        auto source = engine.source;
        const auto routeStamp=prefs.routeStamp();
        const auto pageToken=lastPage.token;
        auto hr = edit(ctx, client, TF_ES_SYNC, [this, ctx, code, before, source, flags, routeStamp, pageToken](TfEditCookie ec) {
            if (extensionAction(code) && (routeStamp!=prefs.routeStamp() || pageToken!=lastPage.token)) return S_FALSE;
            if (ctx != focused.Get() || GetFocus() != focusedWindow ||
                source != engine.source || revision != before) return S_FALSE;
            return process(ctx, ec, code, 0, 0, {}, {}, (uint32_t(flags) & 0x1ff0000u) | 8u | ((flags & (1L << 30)) ? 4u : 0u));
        });
        editing = false;
        *eat = hr == S_OK || writes != beforeWrite;
        if (*eat && extensionAction(code)) commandKeys.insert(vk);
        if (FAILED(hr) && source == engine.source) {
            if (!fault) report(Request);
            cancel();
        }
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnTestKeyUp(ITfContext *ctx, WPARAM vk, LPARAM flags, BOOL *eat) override {
        if (commandKeys.contains(vk) || editKeys.contains(vk)) { *eat = TRUE; return S_OK; }
        const auto mod = Preferences::modifier(vk, flags);
        auto check=gesture;
        const auto pendingEdge=check.event(mod,true);
        *eat = pendingEdge==ActionGesture::Toggle || pendingEdge==ActionGesture::Release ||
            (supported && manager && !editing && prefs.released(vk, flags, false) && !restricted(ctx));
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnKeyUp(ITfContext *ctx, WPARAM vk, LPARAM flags, BOOL *eat) override {
        if (commandKeys.erase(vk)) { *eat = TRUE; return S_OK; }
        *eat = FALSE;
        const auto mod=Preferences::modifier(vk,flags);
        const auto edge = gesture.event(mod, true);
        if (edge == ActionGesture::Toggle) {
            auto pending = std::move(waitingModifier);
            *eat = FALSE;
            if (editing || !taskFocused(ctx)) return S_OK;
            if (pluginTask.toggled() && pluginTask.held(mod) && ctx == context.Get()) {
                pluginTask.finish();
            } else if (pending.Get() == ctx && !composition && !pluginTask.active()) {
                try {
                    prefs.refresh(modeState);
                    if (prefs.pluginAction(mod) != toggleTask || !gesture.matches(prefs.route)) return S_OK;
                } catch (...) { return S_OK; }
                auto hr = edit(ctx, client, TF_ES_READ | TF_ES_SYNC, [this, ctx, mod](TfEditCookie ec) {
                    return startEditDraft(ctx, ec, mod, true);
                });
                if (hr != S_OK) stopTask();
            }
            return S_OK;
        }
        if (edge == ActionGesture::Release) {
            if (waitingModifier) stopTask();
            else if (ctx == context.Get() && taskFocused(ctx)) {
                pluginTask.release();
            } else cancel();
            *eat = FALSE;
            return S_OK;
        }
        if (editKeys.erase(vk)) {
            if (pluginTask.held(unsigned(vk))) {
                if (ctx == context.Get() && taskFocused(ctx)) pluginTask.release();
                else cancel();
            }
            *eat = TRUE;
            return S_OK;
        }
        if (supported && manager && !editing && prefs.released(vk, flags, true) && !restricted(ctx)) {
            try {
                switchLanguage(ctx, !modeState.processing());
                *eat = TRUE;
            } catch (...) {}
        }
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnPreservedKey(ITfContext *, REFGUID, BOOL *eat) override {
        *eat = FALSE;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnCompositionTerminated(TfEditCookie ec, ITfComposition *old) override {
        if (old && old == composition.Get()) {
            ComPtr<ITfRange> r;
            if (!lastPage.panelPreedit && !lastPage.display.empty() && SUCCEEDED(old->GetRange(r.GetAddressOf())))
                markReading(ec, r.Get());
            reset();
        }
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnEndEdit(ITfContext *ctx, TfEditCookie ec, ITfEditRecord *) override {
        if (!editing && taskCaret && ctx == context.Get()) {
            // An asynchronous preview can generate its own end-edit notification.
            if (!atTaskCaret(ctx, ec)) cancel(TF_ES_ASYNC);
            return S_OK;
        }
        if (editing || !composition || ctx != context.Get()) return S_OK;
        // This is a read-only lock. Never edit a new selection on behalf of
        // the old composition, even when the application moved the caret.
        TF_SELECTION sel{};
        ULONG n{};
        if (ctx->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &n) != S_OK || !n)
            return S_OK;
        ComPtr<ITfRange> selected, range;
        selected.Attach(sel.range);
        LONG a{}, b{};
        if (selected && composition && composition->GetRange(range.GetAddressOf()) == S_OK && range &&
            selected->CompareStart(ec, range.Get(), TF_ANCHOR_START, &a) == S_OK &&
            selected->CompareEnd(ec, range.Get(), TF_ANCHOR_END, &b) == S_OK && (a < 0 || b > 0))
            cancel(TF_ES_ASYNC);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnLayoutChange(ITfContext *ctx, TfLayoutCode code, ITfContextView *) override {
        if ((!taskCaret && !composition) || ctx != context.Get()) return S_OK;
        if (taskCaret && code == TF_LC_DESTROY) { cancel(); return S_OK; }
        if (editing && code != TF_LC_DESTROY) return S_OK;
        if (code == TF_LC_DESTROY) {
            ++revision;
            anchorKind = caret::Hidden;
            report();
            panel.hide();
            endCandidates();
            return S_OK;
        }
        auto id = revision;
        if (pendingLayout == id) return S_OK;
        pendingLayout = id;
        ComPtr<Tip> keep(this);
        auto hr = edit(ctx, client, TF_ES_READ | TF_ES_ASYNCDONTCARE, [this, keep, ctx, id, held=ComPtr<ITfContext>(ctx)](TfEditCookie ec) {
            if (pendingLayout != id) return S_FALSE;
            pendingLayout = 0;
            if (editing || revision != id || ctx != context.Get()) return S_FALSE;
            TF_SELECTION sel{};
            ULONG n{};
            if (ctx->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &n) == S_OK && n && sel.range) {
                ComPtr<ITfRange> caret;
                caret.Attach(sel.range);
                if (taskCaret && id == revision) {
                    if (!atTaskCaret(ctx, ec)) { cancel(); return S_FALSE; }
                    auto sample = caret::read(ctx, ec, caret.Get(), composition.Get());
                    if (revision != id) return S_FALSE;
                    taskVisible = bool(sample);
                    anchorKind = sample.kind;
                    report();
                    if (!taskVisible) {
                        panel.hide();
                        if (pluginTask.reviewing()) cancel();
                    } else {
                        taskAnchor = sample.rect;
                        showTask(taskLabel);
                    }
                    return S_OK;
                }
                if (id == revision && !candidates && !lastPage.words.empty())
                    publishCandidates(ctx, lastPage);
                if (id == revision) locate(ctx, ec, caret.Get());
            } else if (id == revision) {
                taskVisible = false;
                panel.hide();
                anchorKind = caret::Hidden;
                report();
                if (pluginTask.reviewing()) cancel();
            }
            return S_OK;
        });
        if (FAILED(hr) && pendingLayout == id) pendingLayout = 0;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnSetThreadFocus() override { focus(true); return S_OK; }
    HRESULT STDMETHODCALLTYPE OnKillThreadFocus() override { focus(false); return S_OK; }
    HRESULT STDMETHODCALLTYPE OnSetFocus(BOOL foreground) override {
        focus(foreground != FALSE);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnSetFocus(ITfDocumentMgr *next, ITfDocumentMgr *) override {
        focus(next != nullptr);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnPushContext(ITfContext *) override { focus(true); return S_OK; }
    HRESULT STDMETHODCALLTYPE OnPopContext(ITfContext *) override { focus(true); return S_OK; }
    HRESULT STDMETHODCALLTYPE OnInitDocumentMgr(ITfDocumentMgr *) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE OnUninitDocumentMgr(ITfDocumentMgr *) override { return S_OK; }
};
}

HRESULT createTip(REFIID iid, void **out) { return makeObject<Tip>(iid, out); }
