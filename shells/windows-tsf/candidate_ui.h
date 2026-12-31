#pragma once

#include "tsf.h"
#include <string>
#include <vector>

// MinGW provides ITfUIElement and ITfUIElementMgr, but some releases omit this interface.
#ifndef __ITfCandidateListUIElement_INTERFACE_DEFINED__
inline constexpr IID IID_ITfCandidateListUIElement =
    {0xea1ea138, 0x19df, 0x11d7, {0xa6, 0xd2, 0x00, 0x06, 0x5b, 0x84, 0x43, 0x5c}};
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
#endif

class CandidateElement final : public ITfCandidateListUIElement, private ModuleObject {
public:
    void update(ITfDocumentMgr *document, std::vector<std::wstring> items, UINT selected,
                UINT pageSize);
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override;
    ULONG STDMETHODCALLTYPE AddRef() override;
    ULONG STDMETHODCALLTYPE Release() override;
    HRESULT STDMETHODCALLTYPE GetDescription(BSTR *out) override;
    HRESULT STDMETHODCALLTYPE GetGUID(GUID *out) override;
    HRESULT STDMETHODCALLTYPE Show(BOOL show) override;
    HRESULT STDMETHODCALLTYPE IsShown(BOOL *out) override;
    HRESULT STDMETHODCALLTYPE GetUpdatedFlags(DWORD *out) override;
    HRESULT STDMETHODCALLTYPE GetDocumentMgr(ITfDocumentMgr **out) override;
    HRESULT STDMETHODCALLTYPE GetCount(UINT *out) override;
    HRESULT STDMETHODCALLTYPE GetSelection(UINT *out) override;
    HRESULT STDMETHODCALLTYPE GetString(UINT index, BSTR *out) override;
    HRESULT STDMETHODCALLTYPE GetPageIndex(UINT *index, UINT size, UINT *count) override;
    HRESULT STDMETHODCALLTYPE SetPageIndex(UINT *index, UINT count) override;
    HRESULT STDMETHODCALLTYPE GetCurrentPage(UINT *out) override;

private:
    std::atomic<ULONG> refs_{1};
    ComPtr<ITfDocumentMgr> document_;
    std::vector<std::wstring> items_;
    UINT pages() const;

    UINT selected_ = 0;
    UINT pageSize_ = 9;
    BOOL shown_ = FALSE;
};

class CandidateUi {
public:
    ~CandidateUi();
    void setManager(ITfThreadMgr *manager);
    bool present(ITfContext *context, std::vector<std::wstring> items, UINT selected,
                 UINT pageSize, bool allowPopup);
    void clear();

private:
    ComPtr<ITfUIElementMgr> manager_;
    ComPtr<CandidateElement> element_;
    DWORD id_ = TF_INVALID_COOKIE;
    BOOL popup_ = TRUE;
};
