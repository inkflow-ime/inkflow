#pragma once
#include "com.h"
#include "../../core/input.h"
#include "../ipc/client.h"
#include <functional>
#if __has_include(<ctffunc.h>)
#include <ctffunc.h>
#endif

// The bundled MinGW headers declare ITfUIElementMgr but omit its candidate interface.
#ifndef __ITfCandidateListUIElement_INTERFACE_DEFINED__
struct ITfCandidateListUIElement : ITfUIElement {
    virtual HRESULT STDMETHODCALLTYPE GetUpdatedFlags(DWORD *) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetDocumentMgr(ITfDocumentMgr **) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetCount(UINT *) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetSelection(UINT *) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetString(UINT, BSTR *) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetPageIndex(UINT *, UINT, UINT *) = 0;
    virtual HRESULT STDMETHODCALLTYPE SetPageIndex(UINT *, UINT) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetCurrentPage(UINT *) = 0;
};
__CRT_UUID_DECL(ITfCandidateListUIElement,0xea1ea138,0x19df,0x11d7,0xa6,0xd2,0x00,0x06,0x5b,0x84,0x43,0x5c)
#endif

#ifndef __ITfCandidateListUIElementBehavior_INTERFACE_DEFINED__
struct ITfCandidateListUIElementBehavior : ITfCandidateListUIElement {
    virtual HRESULT STDMETHODCALLTYPE SetSelection(UINT) = 0;
    virtual HRESULT STDMETHODCALLTYPE Finalize() = 0;
    virtual HRESULT STDMETHODCALLTYPE Abort() = 0;
};
__CRT_UUID_DECL(ITfCandidateListUIElementBehavior,0x85fad185,0x58ce,0x497a,0x94,0x60,0x35,0x53,0x66,0xb6,0x4b,0x9a)
#endif
#ifndef __ITfIntegratableCandidateListUIElement_INTERFACE_DEFINED__
enum TfIntegratableCandidateListSelectionStyle { STYLE_ACTIVE_SELECTION, STYLE_IMPLIED_SELECTION };
struct ITfIntegratableCandidateListUIElement : IUnknown {
    virtual HRESULT STDMETHODCALLTYPE SetIntegrationStyle(GUID) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetSelectionStyle(TfIntegratableCandidateListSelectionStyle *) = 0;
    virtual HRESULT STDMETHODCALLTYPE OnKeyDown(WPARAM, LPARAM, BOOL *) = 0;
    virtual HRESULT STDMETHODCALLTYPE ShowCandidateNumbers(BOOL *) = 0;
    virtual HRESULT STDMETHODCALLTYPE FinalizeExactCompositionString() = 0;
};
__CRT_UUID_DECL(ITfIntegratableCandidateListUIElement,0xc7a6f54f,0xb180,0x416f,0xb2,0xbf,0x7b,0xf2,0xe4,0x68,0x3d,0x7b)
#endif

// the engine owns paging. Expose the visible page as one list, with the exact row
// numbers used by the existing keyboard and pointer paths. Never query the
// engine from a TSF callback: an application may read during BeginUIElement.
class Candidates final : public Object<ITfCandidateListUIElementBehavior, ITfIntegratableCandidateListUIElement> {
    ComPtr<ITfDocumentMgr> document;
    std::vector<std::wstring> words;
    UINT selected{};
    uint64_t token{};
    bool forced{};
    std::function<HRESULT(uint64_t, UINT, UINT)> invoke;
    HRESULT act(UINT op, UINT index) {
        if (local() || !invoke || index >= words.size()) return E_UNEXPECTED;
        try {
            auto run = invoke;
            return run(token, op, index);
        } catch (...) { return E_FAIL; }
    }
    BOOL visible = FALSE;
    std::function<void(bool)> onShow;
  public:
    explicit Candidates(ITfDocumentMgr *doc) : document(doc) {}
    void snapshot(const Frame &page) {
        token = page.token;
        words = page.words;
        selected = page.selected;
    }
    void bind(BOOL show, bool required, std::function<HRESULT(uint64_t, UINT, UINT)> run,
              std::function<void(bool)> callback) {
        forced = required;
        invoke = std::move(run);
        visible = !forced && show;
        onShow = std::move(callback);
    }
    void disconnect() {
        invoke = {};
        onShow = {};
        visible = FALSE;
        words.clear();
        selected = 0;
        document.Reset();
    }
    bool local() const { return visible != FALSE; }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        return Object::QueryInterface((iid == __uuidof(ITfUIElement) || iid == __uuidof(ITfCandidateListUIElement))
            ? __uuidof(ITfCandidateListUIElementBehavior) : iid, out);
    }
    HRESULT STDMETHODCALLTYPE SetSelection(UINT i) override {
        if (i >= words.size()) return E_INVALIDARG;
        auto old = selected;
        auto before = token;
        selected = i;
        auto hr = act(INK_HIGHLIGHT, i);
        if (hr != S_OK && before == token) selected = old;
        return hr;
    }
    // Confirmation follows queued navigation. Number keys always refer to the visible page.
    HRESULT STDMETHODCALLTYPE Finalize() override { return act(INK_FINISH, selected); }
    HRESULT STDMETHODCALLTYPE Abort() override { return act(INK_ESC, selected); }
    HRESULT STDMETHODCALLTYPE FinalizeExactCompositionString() override { return act(INK_COMMIT_RAW, selected); }
    HRESULT STDMETHODCALLTYPE SetIntegrationStyle(GUID) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE GetSelectionStyle(TfIntegratableCandidateListSelectionStyle *style) override {
        if (!style) return E_POINTER;
        *style = STYLE_ACTIVE_SELECTION;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE ShowCandidateNumbers(BOOL *show) override {
        if (!show) return E_POINTER;
        *show = TRUE;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnKeyDown(WPARAM key, LPARAM, BOOL *eat) override {
        if (!eat) return E_POINTER;
        *eat = FALSE;
        if (GetKeyState(VK_CONTROL) < 0 || GetKeyState(VK_MENU) < 0) return S_OK;
        HRESULT hr;
        switch (key) {
        case VK_RETURN: case VK_SPACE: hr = Finalize(); break;
        case VK_ESCAPE: hr = Abort(); break;
        case VK_UP: case VK_DOWN: case VK_PRIOR: case VK_NEXT:
            hr = act(key == VK_UP ? INK_UP : key == VK_DOWN ? INK_DOWN :
                     key == VK_PRIOR ? INK_PREV : INK_NEXT, selected);
            break;
        default:
            if (key < '1' || key > '9' || key-'1' >= words.size()) return S_OK;
            hr = act(INK_PICK, UINT(key-'1'));
        }
        *eat = hr == S_OK;
        return hr;
    }
    HRESULT STDMETHODCALLTYPE GetDescription(BSTR *out) override {
        if (!out) return E_POINTER;
        *out = SysAllocString(L"InkFlow");
        return *out ? S_OK : E_OUTOFMEMORY;
    }
    HRESULT STDMETHODCALLTYPE GetGUID(GUID *out) override {
        if (!out) return E_POINTER;
        *out = {0x942f50a4,0x8cfd,0x43ec,{0xaa,0x20,0x9c,0x6e,0xf6,0xc0,0x60,0x20}};
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE Show(BOOL show) override {
        if (forced && show) return S_FALSE;
        if (!onShow) return S_FALSE;
        if (local() == (show != FALSE)) return S_OK;
        visible = show;
        try {
            auto notify = onShow;
            notify(local());
            return S_OK;
        } catch (...) { return E_FAIL; }
    }
    HRESULT STDMETHODCALLTYPE IsShown(BOOL *out) override {
        if (!out) return E_POINTER;
        *out = visible;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetUpdatedFlags(DWORD *out) override {
        if (!out) return E_POINTER;
        *out = 0x3f; // All six TF_CLUIE fields are supplied with each snapshot.
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetDocumentMgr(ITfDocumentMgr **out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        return document ? document.CopyTo(out) : E_UNEXPECTED;
    }
    HRESULT STDMETHODCALLTYPE GetCount(UINT *out) override {
        if (!out) return E_POINTER;
        *out = UINT(words.size());
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetSelection(UINT *out) override {
        if (!out) return E_POINTER;
        *out = selected;
        return words.empty() ? S_FALSE : S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetString(UINT index, BSTR *out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (index >= words.size()) return E_INVALIDARG;
        const auto &s = words[index];
        *out = SysAllocStringLen(s.data(), UINT(s.size()));
        return *out ? S_OK : E_OUTOFMEMORY;
    }
    HRESULT STDMETHODCALLTYPE GetPageIndex(UINT *starts, UINT capacity, UINT *count) override {
        if (!count || (capacity && !starts)) return E_POINTER;
        *count = words.empty() ? 0 : 1;
        if (capacity && *count) starts[0] = 0;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE SetPageIndex(UINT *starts, UINT count) override {
        if (count && !starts) return E_POINTER;
        return count == 1 && starts[0] == 0 ? S_OK : E_NOTIMPL;
    }
    HRESULT STDMETHODCALLTYPE GetCurrentPage(UINT *out) override {
        if (!out) return E_POINTER;
        *out = 0;
        return words.empty() ? S_FALSE : S_OK;
    }
};
