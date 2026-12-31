#pragma once
#include "com.h"

#ifndef __ITfDisplayAttributeProvider_INTERFACE_DEFINED__
struct ITfDisplayAttributeProvider : IUnknown {
    virtual HRESULT STDMETHODCALLTYPE EnumDisplayAttributeInfo(IEnumTfDisplayAttributeInfo **) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetDisplayAttributeInfo(REFGUID, ITfDisplayAttributeInfo **) = 0;
};
__CRT_UUID_DECL(ITfDisplayAttributeProvider,0xfee47777,0x163c,0x4769,0x99,0x6a,0x6e,0x9c,0x50,0xad,0x8f,0x54)
#endif

inline constexpr GUID readingId{0x32054aae,0xa3b2,0x4415,{0x90,0xfd,0xb3,0xc5,0xb0,0x0c,0xab,0x08}};
class Reading final : public Object<ITfDisplayAttributeInfo> {
    TF_DISPLAYATTRIBUTE style{};
  public:
    Reading() { Reset(); }
    HRESULT STDMETHODCALLTYPE GetGUID(GUID *id) override {
        if (!id) return E_POINTER;
        *id = readingId;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetDescription(BSTR *s) override {
        if (!s) return E_POINTER;
        *s = SysAllocString(L"InkFlow");
        return *s ? S_OK : E_OUTOFMEMORY;
    }
    HRESULT STDMETHODCALLTYPE GetAttributeInfo(TF_DISPLAYATTRIBUTE *out) override {
        if (!out) return E_POINTER;
        *out = style;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE SetAttributeInfo(const TF_DISPLAYATTRIBUTE *in) override {
        if (!in) return E_POINTER;
        style = *in;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE Reset() override {
        style = {};
        style.lsStyle = TF_LS_DOT;
        style.bAttr = TF_ATTR_INPUT;
        return S_OK;
    }
};

class Readings final : public Object<IEnumTfDisplayAttributeInfo> {
    bool done{};
  public:
    HRESULT STDMETHODCALLTYPE Clone(IEnumTfDisplayAttributeInfo **out) override {
        if (!out) return E_POINTER;
        auto copy = new (std::nothrow) Readings;
        if (!copy) return E_OUTOFMEMORY;
        copy->done = done;
        *out = copy;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE Next(ULONG n, ITfDisplayAttributeInfo **out, ULONG *got) override {
        if (!out || (!got && n != 1)) return E_POINTER;
        if (got) *got = 0;
        if (!n) return S_OK;
        if (done) return S_FALSE;
        *out = new (std::nothrow) Reading;
        if (!*out) return E_OUTOFMEMORY;
        done = true;
        if (got) *got = 1;
        return n == 1 ? S_OK : S_FALSE;
    }
    HRESULT STDMETHODCALLTYPE Reset() override { done = false; return S_OK; }
    HRESULT STDMETHODCALLTYPE Skip(ULONG n) override {
        if (!n) return S_OK;
        bool ok = !done && n == 1;
        done = true;
        return ok ? S_OK : S_FALSE;
    }
};

inline void markReading(TfEditCookie ec, ITfRange *range, TfGuidAtom atom = 0) {
    ComPtr<ITfContext> ctx;
    ComPtr<ITfProperty> prop;
    if (range && SUCCEEDED(range->GetContext(ctx.GetAddressOf())) && ctx &&
        SUCCEEDED(ctx->GetProperty(GUID_PROP_ATTRIBUTE, prop.GetAddressOf())) && prop) {
        if (!atom) { prop->Clear(ec, range); return; }
        VARIANT v{};
        v.vt = VT_I4;
        v.lVal = LONG(atom);
        prop->SetValue(ec, range, &v);
    }
}
