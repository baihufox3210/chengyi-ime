#pragma once

#include <windows.h>
#include <msctf.h>
#include <wrl/client.h>

#include <atomic>

using Microsoft::WRL::ComPtr;

inline constexpr CLSID kTextService =
    {0x1fc34c90, 0x3112, 0x45ed, {0x9e, 0x84, 0xdd, 0x4b, 0x50, 0x59, 0xe8, 0x86}};
inline constexpr GUID kLanguageProfile =
    {0x261469a0, 0xb4f8, 0x4619, {0xb7, 0x75, 0x63, 0xad, 0x3d, 0x36, 0x57, 0xe8}};
inline constexpr IID kTextLayoutSink =
    {0x2af2d06a, 0xdd5b, 0x4927, {0xa0, 0xb4, 0x54, 0xf1, 0x9c, 0x91, 0xfa, 0xde}};
inline constexpr IID kDisplayAttributeProvider =
    {0xfee47777, 0x163c, 0x4769, {0x99, 0x6a, 0x6e, 0x9c, 0x50, 0xad, 0x8f, 0x54}};
inline constexpr wchar_t kName[] = L"澄意注音";
inline constexpr LANGID kLanguage = MAKELANGID(LANG_CHINESE, SUBLANG_CHINESE_TRADITIONAL);

extern HMODULE module;

class ModuleObject {
public:
    ModuleObject() { ++count; }
    ~ModuleObject() { --count; }
    ModuleObject(const ModuleObject &) = delete;
    ModuleObject &operator=(const ModuleObject &) = delete;
    static inline std::atomic<long> count{};
};

HRESULT createTextService(REFIID iid, void **out);

// Older MinGW headers omit this interface from the Windows SDK's msctf.h.
#ifndef __ITfTextInputProcessorEx_INTERFACE_DEFINED__
inline constexpr IID IID_ITfTextInputProcessorEx =
    {0x6e4e2102, 0xf9cd, 0x433d, {0xb4, 0x96, 0x30, 0x3c, 0xe0, 0x3a, 0x65, 0x07}};
struct ITfTextInputProcessorEx : ITfTextInputProcessor {
    virtual HRESULT STDMETHODCALLTYPE ActivateEx(ITfThreadMgr *, TfClientId, DWORD) = 0;
};
#endif

#ifndef __ITfTextLayoutSink_INTERFACE_DEFINED__
enum TfLayoutCode { TF_LC_CREATE, TF_LC_CHANGE, TF_LC_DESTROY };
struct ITfTextLayoutSink : IUnknown {
    virtual HRESULT STDMETHODCALLTYPE OnLayoutChange(ITfContext *, TfLayoutCode, ITfContextView *) = 0;
};
#endif

#ifndef __ITfDisplayAttributeProvider_INTERFACE_DEFINED__
struct ITfDisplayAttributeProvider : IUnknown {
    virtual HRESULT STDMETHODCALLTYPE EnumDisplayAttributeInfo(IEnumTfDisplayAttributeInfo **) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetDisplayAttributeInfo(REFGUID, ITfDisplayAttributeInfo **) = 0;
};
#endif
