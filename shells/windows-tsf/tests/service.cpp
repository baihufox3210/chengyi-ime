// Drives the whole text service with a fake document and without the daemon.
#include "fakes.h"
#include "popup.h"

#include <cstdio>
#include <string>

HMODULE module;

namespace {

bool check(bool condition, const char *description) {
    if (!condition) std::fprintf(stderr, "Failed: %s\n", description);
    return condition;
}

class Range final : public Fake<ITfRange> {
public:
    HRESULT STDMETHODCALLTYPE GetText(TfEditCookie, DWORD, WCHAR *, ULONG, ULONG *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SetText(TfEditCookie, DWORD, const WCHAR *, LONG) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetFormattedText(TfEditCookie, IDataObject **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetEmbedded(TfEditCookie, REFGUID, REFIID, IUnknown **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE InsertEmbedded(TfEditCookie, DWORD, IDataObject *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE ShiftStart(TfEditCookie, LONG, LONG *, const TF_HALTCOND *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE ShiftEnd(TfEditCookie, LONG, LONG *, const TF_HALTCOND *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE ShiftStartToRange(TfEditCookie, ITfRange *, TfAnchor) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE ShiftEndToRange(TfEditCookie, ITfRange *, TfAnchor) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE ShiftStartRegion(TfEditCookie, TfShiftDir, BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE ShiftEndRegion(TfEditCookie, TfShiftDir, BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE IsEmpty(TfEditCookie, BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE Collapse(TfEditCookie, TfAnchor) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE IsEqualStart(TfEditCookie, ITfRange *, TfAnchor, BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE IsEqualEnd(TfEditCookie, ITfRange *, TfAnchor, BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE CompareStart(TfEditCookie, ITfRange *, TfAnchor, LONG *result) override {
        *result = 0;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE CompareEnd(TfEditCookie, ITfRange *, TfAnchor, LONG *result) override {
        *result = 0;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE AdjustForInsert(TfEditCookie, ULONG, BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetGravity(TfGravity *, TfGravity *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SetGravity(TfEditCookie, TfGravity, TfGravity) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE Clone(ITfRange **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetContext(ITfContext **) override { return E_NOTIMPL; }
};

// Sinks are only counted: the test calls the service itself.
class Source final : public Fake<ITfSource> {
public:
    HRESULT STDMETHODCALLTYPE AdviseSink(REFIID, IUnknown *, DWORD *cookie) override {
        *cookie = 1;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE UnadviseSink(DWORD) override { return S_OK; }
};

class Keys final : public Fake<ITfKeystrokeMgr> {
public:
    HRESULT STDMETHODCALLTYPE AdviseKeyEventSink(TfClientId, ITfKeyEventSink *, BOOL) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE UnadviseKeyEventSink(TfClientId) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE GetForeground(CLSID *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE TestKeyDown(WPARAM, LPARAM, BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE TestKeyUp(WPARAM, LPARAM, BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE KeyDown(WPARAM, LPARAM, BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE KeyUp(WPARAM, LPARAM, BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetPreservedKey(ITfContext *, const TF_PRESERVEDKEY *, GUID *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE IsPreservedKey(REFGUID, const TF_PRESERVEDKEY *, BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE PreserveKey(TfClientId, REFGUID, const TF_PRESERVEDKEY *, const WCHAR *, ULONG) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE UnpreserveKey(REFGUID, const TF_PRESERVEDKEY *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SetPreservedKeyDescription(REFGUID, const WCHAR *, ULONG) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetPreservedKeyDescription(REFGUID, BSTR *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SimulatePreservedKey(ITfContext *, REFGUID, BOOL *) override { return E_NOTIMPL; }
};

class Manager final : public Fake<ITfThreadMgr> {
public:
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        *out = iid == IID_ITfSource         ? static_cast<void *>(static_cast<ITfSource *>(&source_))
               : iid == IID_ITfKeystrokeMgr ? static_cast<void *>(static_cast<ITfKeystrokeMgr *>(&keys_))
                                            : nullptr;
        return *out ? S_OK : E_NOINTERFACE;
    }
    HRESULT STDMETHODCALLTYPE Activate(TfClientId *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE Deactivate() override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE CreateDocumentMgr(ITfDocumentMgr **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE EnumDocumentMgrs(IEnumTfDocumentMgrs **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetFocus(ITfDocumentMgr **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SetFocus(ITfDocumentMgr *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE AssociateFocus(HWND, ITfDocumentMgr *, ITfDocumentMgr **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE IsThreadFocus(BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetFunctionProvider(REFCLSID, ITfFunctionProvider **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE EnumFunctionProviders(IEnumTfFunctionProviders **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetGlobalCompartment(ITfCompartmentMgr **) override { return E_NOTIMPL; }

private:
    Source source_;
    Keys keys_;
};

class Document final : public Context, public ITfInsertAtSelection {
public:
    using Context::Context;
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        *out = iid == IID_ITfSource              ? static_cast<void *>(static_cast<ITfSource *>(&source_))
               : iid == IID_ITfInsertAtSelection ? static_cast<void *>(static_cast<ITfInsertAtSelection *>(this))
                                                 : nullptr;
        return *out ? S_OK : E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return 2; }
    ULONG STDMETHODCALLTYPE Release() override { return 1; }
    HRESULT STDMETHODCALLTYPE RequestEditSession(TfClientId, ITfEditSession *edit, DWORD, HRESULT *result) override {
        *result = edit->DoEditSession(1);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetSelection(TfEditCookie, ULONG, ULONG, TF_SELECTION *selection, ULONG *count) override {
        *selection = {&range_, {TF_AE_NONE, FALSE}};
        *count = 1;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE SetSelection(TfEditCookie, ULONG, const TF_SELECTION *) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE InsertTextAtSelection(TfEditCookie, DWORD flags, const WCHAR *content, LONG length,
                                                    ITfRange **range) override {
        *range = nullptr;
        if (flags & TF_IAS_QUERYONLY) return E_NOTIMPL; // No compositions here.
        text.append(content, static_cast<size_t>(length));
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE InsertEmbeddedAtSelection(TfEditCookie, DWORD, IDataObject *, ITfRange **) override { return E_NOTIMPL; }

    std::wstring text;

private:
    Source source_;
    Range range_;
};

void press(ITfKeyEventSink *keys, ITfContext *context, WPARAM vk, bool palette = false) {
    BYTE state[256]{};
    if (palette) state[VK_CONTROL] = state[VK_MENU] = 0x80;
    SetKeyboardState(state);
    BOOL eaten = FALSE;
    const LPARAM data = static_cast<LPARAM>(MapVirtualKeyW(static_cast<UINT>(vk), MAPVK_VK_TO_VSC)) << 16 | 1;
    keys->OnTestKeyDown(context, vk, data, &eaten);
    if (eaten) keys->OnKeyDown(context, vk, data, &eaten);
}

bool takes(ITfKeyEventSink *keys, ITfContext *context, WPARAM vk) {
    BYTE state[256]{};
    SetKeyboardState(state);
    BOOL eaten = FALSE;
    keys->OnTestKeyDown(context, vk, static_cast<LPARAM>(MapVirtualKeyW(static_cast<UINT>(vk), MAPVK_VK_TO_VSC)) << 16 | 1, &eaten);
    return eaten;
}

bool testKeypad(ITfKeyEventSink *keys, ITfContext *context) {
    for (WPARAM digit = 0; digit < 10; ++digit) {
        // 3, 4, 6 and 7 are tones, which cannot start a syllable.
        if (digit != 3 && digit != 4 && digit != 6 && digit != 7 &&
            !check(takes(keys, context, '0' + digit), "type Zhuyin with the top row")) return false;
        if (!check(!takes(keys, context, VK_NUMPAD0 + digit), "leave keypad digits to the program")) return false;
    }
    for (const WPARAM vk : {VK_MULTIPLY, VK_ADD, VK_SUBTRACT, VK_DECIMAL, VK_DIVIDE}) {
        if (!check(!takes(keys, context, vk), "leave keypad operators to the program")) return false;
    }
    return true;
}

bool testPalette(ITfKeyEventSink *keys, ITfTextLayoutSink *layout, Document &document) {
    press(keys, &document, 'E', true);
    if (!check(findPopup() != nullptr, "open the emoji palette without the daemon")) return false;

    // Programs that lay out text later have no position to give during the key.
    document.view.layout = TF_E_NOLAYOUT;
    layout->OnLayoutChange(&document, TF_LC_CHANGE, &document.view);
    document.view.layout = S_OK;
    document.view.caret = {300, 260, 301, 284};
    layout->OnLayoutChange(&document, TF_LC_CHANGE, &document.view);
    RECT popup{};
    if (!check(findPopup() && GetWindowRect(findPopup(), &popup) && popup.top >= 284 && popup.top < 300,
               "follow the caret once the text has a layout")) return false;

    // The service looks for the daemon again after two seconds.
    Sleep(2'100);
    press(keys, &document, '1');
    return check(document.text.size() >= 2 && IS_HIGH_SURROGATE(document.text[0]), "choose an emoji after a pause") &&
           check(!findPopup(), "close the palette");
}

} // namespace

int main() {
    module = GetModuleHandleW(nullptr);
    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    SetEnvironmentVariableW(L"CHENGYI_IME_ENDPOINT", L"\\\\.\\pipe\\chengyi-tsf-service-test-without-daemon");
    const HWND owner = CreateWindowExW(0, L"STATIC", L"owner", WS_OVERLAPPEDWINDOW, 100, 100, 700, 500,
                                       nullptr, nullptr, module, nullptr);
    bool passed = false;
    {
        Manager manager;
        Document document(owner);
        ComPtr<ITfTextInputProcessorEx> service;
        ComPtr<ITfKeyEventSink> keys;
        ComPtr<ITfTextLayoutSink> layout;
        passed = check(SUCCEEDED(createTextService(IID_ITfTextInputProcessorEx,
                                                   reinterpret_cast<void **>(service.GetAddressOf()))) &&
                       SUCCEEDED(service.As(&keys)) &&
                       SUCCEEDED(service->QueryInterface(kTextLayoutSink, reinterpret_cast<void **>(layout.GetAddressOf()))) &&
                       SUCCEEDED(service->ActivateEx(&manager, 1, 0)), "activate the service") &&
                 testKeypad(keys.Get(), &document) &&
                 testPalette(keys.Get(), layout.Get(), document);
        if (service) service->Deactivate();
    }
    DestroyWindow(owner);
    CoUninitialize();
    return passed ? 0 : 1;
}
