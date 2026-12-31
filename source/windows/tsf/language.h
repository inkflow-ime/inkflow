#pragma once
#include "com.h"
#include "mode_icon.h"
#include <ctfutb.h>
#include <functional>

#ifndef __ITfLangBarItemButton_INTERFACE_DEFINED__
enum TfLBIClick { TF_LBI_CLK_RIGHT = 1, TF_LBI_CLK_LEFT };
struct ITfMenu;
struct ITfLangBarItemButton : ITfLangBarItem {
    virtual HRESULT STDMETHODCALLTYPE OnClick(TfLBIClick, POINT, const RECT *) = 0;
    virtual HRESULT STDMETHODCALLTYPE InitMenu(ITfMenu *) = 0;
    virtual HRESULT STDMETHODCALLTYPE OnMenuSelect(UINT) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetIcon(HICON *) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetText(BSTR *) = 0;
};
__CRT_UUID_DECL(ITfLangBarItemButton,0x28c7f1d0,0xde25,0x11d2,0xaf,0xdd,0x00,0x10,0x5a,0x27,0x99,0xb5)
#endif

class Language final : public Object<ITfLangBarItemButton, ITfSource, ITfCompartmentEventSink> {
    static constexpr GUID conversion{0xccf05dd8,0x4a87,0x11d7,{0xa6,0xe2,0,6,0x5b,0x84,0x43,0x5c}};
    struct Watch {
        ComPtr<ITfCompartment> flag;
        ComPtr<ITfSource> source;
        DWORD cookie = TF_INVALID_COOKIE;
        bool read(LONG &n) {
            VARIANT v{};
            if (!flag || flag->GetValue(&v) != S_OK) return false;
            bool ok = v.vt == VT_I4;
            if (ok) n = v.lVal;
            VariantClear(&v);
            return ok;
        }
    } watches[2];
    ComPtr<ITfLangBarItemMgr> bar;
    ComPtr<ITfLangBarItemSink> listener;
    TfClientId client{};
    bool writing{}, chinese = true, requested = true, initialized{};
    std::function<void(bool)> change;
  public:
    void start(ITfThreadMgr *mgr, TfClientId id, std::function<void(bool)> callback) {
        client = id;
        change = std::move(callback);
        ComPtr<ITfCompartmentMgr> flags;
        if (SUCCEEDED(mgr->QueryInterface(IID_PPV_ARGS(flags.GetAddressOf())))) {
            for (unsigned i=0; i<2; ++i) {
                auto &w = watches[i];
                if (SUCCEEDED(flags->GetCompartment(i ? conversion : GUID_COMPARTMENT_KEYBOARD_OPENCLOSE,
                                                  w.flag.GetAddressOf())) && w.flag && SUCCEEDED(w.flag.As(&w.source)))
                    w.source->AdviseSink(__uuidof(ITfCompartmentEventSink),
                        static_cast<ITfCompartmentEventSink *>(this), &w.cookie);
            }
        }
        if (SUCCEEDED(mgr->QueryInterface(IID_PPV_ARGS(bar.GetAddressOf()))) && FAILED(bar->AddItem(this)))
            bar.Reset();
    }
    void stop() {
        change = {};
        if (bar) bar->RemoveItem(this);
        bar.Reset();
        listener.Reset();
        for (auto &w : watches) {
            if (w.source && w.cookie != TF_INVALID_COOKIE) w.source->UnadviseSink(w.cookie);
            w = {};
        }
    }
    void sync(bool value, bool force) {
        if (writing || (!force && initialized && chinese == value)) return;
        ComPtr<Language> keep(this);
        writing = initialized = true;
        requested = chinese = value;
        for (auto &w : watches) {
            if (!w.flag) continue;
            LONG n{};
            if (w.read(n) && bool(n & 1) == value) continue;
            VARIANT v{};
            v.vt = VT_I4;
            v.lVal = (n & ~1L) | LONG(value);
            if (w.flag) w.flag->SetValue(client, &v);
        }
        if (listener) listener->OnUpdate(7); // TF_LBI_ICON | TEXT | TOOLTIP
        writing = false;
    }
    HRESULT STDMETHODCALLTYPE OnChange(REFGUID id) override {
        if (writing || !change || (id != conversion && id != GUID_COMPARTMENT_KEYBOARD_OPENCLOSE)) return S_OK;
        LONG n{};
        // A second notification may revoke a switch still waiting for a write lock.
        if (watches[id == conversion].read(n) && bool(n & 1) != requested) {
            auto cb = change;
            requested = (n & 1) != 0;
            if (cb) cb(requested);
        }
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id, void **out) override {
        return Object::QueryInterface(id == __uuidof(ITfLangBarItem) ? __uuidof(ITfLangBarItemButton) : id, out);
    }
    HRESULT STDMETHODCALLTYPE AdviseSink(REFIID id, IUnknown *p, DWORD *cookie) override {
        if (!p || !cookie) return E_POINTER;
        if (listener || id != __uuidof(ITfLangBarItemSink)) return E_NOINTERFACE;
        auto hr = p->QueryInterface(IID_PPV_ARGS(listener.GetAddressOf()));
        if (SUCCEEDED(hr)) *cookie = 1;
        return hr;
    }
    HRESULT STDMETHODCALLTYPE UnadviseSink(DWORD cookie) override {
        if (cookie != 1 || !listener) return E_INVALIDARG;
        listener.Reset();
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetInfo(TF_LANGBARITEMINFO *info) override {
        if (!info) return E_POINTER;
        *info = {tipId, profileId, 0x10000, 0, L"InkFlow"}; // TF_LBI_STYLE_BTN_BUTTON
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetStatus(DWORD *out) override {
        if (!out) return E_POINTER;
        *out = 0;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE Show(BOOL) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE GetTooltipString(BSTR *out) override { return GetText(out); }
    HRESULT STDMETHODCALLTYPE GetText(BSTR *out) override {
        if (!out) return E_POINTER;
        *out = SysAllocString(chinese ? L"中" : L"EN");
        return *out ? S_OK : E_OUTOFMEMORY;
    }
    HRESULT STDMETHODCALLTYPE GetIcon(HICON *out) override {
        if (!out) return E_POINTER;
        *out = status::glyph(chinese ? status::Chinese : status::English);
        return *out ? S_OK : E_FAIL;
    }
    HRESULT STDMETHODCALLTYPE OnClick(TfLBIClick click, POINT, const RECT *) override {
        auto cb = change;
        if (cb && click == TF_LBI_CLK_LEFT) {
            requested = !requested;
            cb(requested);
        }
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE InitMenu(ITfMenu *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE OnMenuSelect(UINT) override { return E_NOTIMPL; }
};
