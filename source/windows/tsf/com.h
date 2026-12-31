#pragma once
#include <windows.h>
#include <msctf.h>
#include <wrl/client.h>
#include <atomic>
#include <new>

using Microsoft::WRL::ComPtr;

#ifndef __ITfTextInputProcessorEx_INTERFACE_DEFINED__
// Some MinGW headers predate the extended activation interface.
struct ITfTextInputProcessorEx : ITfTextInputProcessor {
    virtual HRESULT STDMETHODCALLTYPE ActivateEx(ITfThreadMgr *, TfClientId, DWORD) = 0;
};
__CRT_UUID_DECL(ITfTextInputProcessorEx, 0x6e4e2102, 0xf9cd, 0x433d, 0xb4, 0x96, 0x30, 0x3c, 0xe0, 0x3a, 0x65, 0x07)
#endif

inline constexpr CLSID tipId{0xc7a8aef9,0x02d6,0x48dc,{0xb3,0x61,0x3e,0x54,0x67,0x78,0x4f,0x14}};
inline constexpr GUID profileId{0xb9b3dc75,0xadb5,0x4097,{0x8c,0xad,0x53,0x43,0x44,0xdf,0xcd,0xd2}};
inline HMODULE module;
inline std::atomic_long objects{};

template<class First, class... Rest>
class Object : public First, public Rest... {
    std::atomic_ulong refs{1};
  protected:
    Object() { ++objects; }
    virtual ~Object() { --objects; }
  public:
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override {
        auto n = --refs;
        if (!n)
            delete this;
        return n;
    }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        if (!out)
            return E_POINTER;
        *out = nullptr;
        if (iid == IID_IUnknown || iid == __uuidof(First))
            *out = static_cast<First *>(this);
        ((iid == __uuidof(Rest) ? *out = static_cast<Rest *>(this) : *out), ...);
        if (!*out)
            return E_NOINTERFACE;
        AddRef();
        return S_OK;
    }
};

template<class T>
HRESULT makeObject(REFIID iid, void **out) {
    if (!out)
        return E_POINTER;
    *out = nullptr;
    auto obj = new (std::nothrow) T();
    if (!obj)
        return E_OUTOFMEMORY;
    auto hr = obj->QueryInterface(iid, out);
    obj->Release();
    return hr;
}

HRESULT createTip(REFIID iid, void **out);

#ifndef __ITfTextLayoutSink_INTERFACE_DEFINED__
// The MinGW SDK also omits the TSF layout notification interface.
enum TfLayoutCode { TF_LC_CREATE, TF_LC_CHANGE, TF_LC_DESTROY };
struct ITfTextLayoutSink : IUnknown {
    virtual HRESULT STDMETHODCALLTYPE OnLayoutChange(ITfContext *, TfLayoutCode, ITfContextView *) = 0;
};
__CRT_UUID_DECL(ITfTextLayoutSink, 0x2af2d06a,0xdd5b,0x4927,0xa0,0xb4,0x54,0xf1,0x9c,0x91,0xfa,0xde)
#endif
