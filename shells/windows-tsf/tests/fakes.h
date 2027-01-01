#pragma once

// Fake TSF objects for the tests. They live on the stack.
#include "tsf.h"

template <typename Interface>
class Fake : public Interface {
public:
    virtual ~Fake() = default;
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID, void **out) override {
        *out = nullptr;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return 2; }
    ULONG STDMETHODCALLTYPE Release() override { return 1; }
};

class View : public Fake<ITfContextView> {
public:
    explicit View(HWND window) : window_(window) {}
    HRESULT STDMETHODCALLTYPE GetRangeFromPoint(TfEditCookie, const POINT *, DWORD, ITfRange **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetTextExt(TfEditCookie, ITfRange *, RECT *rect, BOOL *clipped) override {
        *rect = caret;
        *clipped = clip;
        return layout;
    }
    HRESULT STDMETHODCALLTYPE GetScreenExt(RECT *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetWnd(HWND *window) override {
        *window = window_;
        return S_OK;
    }

    RECT caret{200, 200, 201, 224};
    BOOL clip = FALSE;
    HRESULT layout = S_OK;

private:
    HWND window_;
};

class Context : public Fake<ITfContext> {
public:
    explicit Context(HWND window) : view(window) {}
    HRESULT STDMETHODCALLTYPE RequestEditSession(TfClientId, ITfEditSession *, DWORD, HRESULT *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE InWriteSession(TfClientId, BOOL *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetSelection(TfEditCookie, ULONG, ULONG, TF_SELECTION *, ULONG *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SetSelection(TfEditCookie, ULONG, const TF_SELECTION *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetStart(TfEditCookie, ITfRange **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetEnd(TfEditCookie, ITfRange **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetActiveView(ITfContextView **out) override {
        *out = &view;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE EnumViews(IEnumTfContextViews **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetStatus(TF_STATUS *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetProperty(REFGUID, ITfProperty **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetAppProperty(REFGUID, ITfReadOnlyProperty **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE TrackProperties(const GUID **, ULONG, const GUID **, ULONG, ITfReadOnlyProperty **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE EnumProperties(IEnumTfProperties **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetDocumentMgr(ITfDocumentMgr **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE CreateRangeBackup(TfEditCookie, ITfRange *, ITfRangeBackup **) override { return E_NOTIMPL; }

    View view;
};

inline HWND findPopup(bool notice = false) {
    struct Search {
        HWND found;
        LONG topmost;
    } search{nullptr, notice ? WS_EX_TOPMOST : 0};
    EnumThreadWindows(GetCurrentThreadId(), [](HWND window, LPARAM data) -> BOOL {
        wchar_t name[16];
        auto &wanted = *reinterpret_cast<Search *>(data);
        if (IsWindowVisible(window) && GetClassNameW(window, name, 16) && !lstrcmpiW(name, L"STATIC") &&
            (GetWindowLongW(window, GWL_EXSTYLE) & WS_EX_TOPMOST) == wanted.topmost) {
            wanted.found = window;
            return FALSE;
        }
        return TRUE;
    }, reinterpret_cast<LPARAM>(&search));
    return search.found;
}
