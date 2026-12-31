#include "candidate_ui.h"

#include <algorithm>
#include <new>
#include <utility>

namespace {
constexpr GUID kCandidateUi =
    {0xf4b2a6e0, 0x76c3, 0x4665, {0x97, 0xe6, 0x63, 0xe7, 0xfd, 0x66, 0x5a, 0x58}};
}

void CandidateElement::update(ITfDocumentMgr *document, std::vector<std::wstring> items, UINT selected,
                              UINT pageSize) {
    document_ = document;
    items_ = std::move(items);
    selected_ = selected;
    pageSize_ = std::max(pageSize, 1u);
}

UINT CandidateElement::pages() const {
    return static_cast<UINT>((items_.size() + pageSize_ - 1) / pageSize_);
}

HRESULT STDMETHODCALLTYPE CandidateElement::QueryInterface(REFIID iid, void **out) {
    if (!out) return E_POINTER;
    *out = nullptr;
    if (iid != IID_IUnknown && iid != IID_ITfUIElement && iid != IID_ITfCandidateListUIElement) {
        return E_NOINTERFACE;
    }
    *out = static_cast<ITfCandidateListUIElement *>(this);
    AddRef();
    return S_OK;
}

ULONG STDMETHODCALLTYPE CandidateElement::AddRef() { return ++refs_; }
ULONG STDMETHODCALLTYPE CandidateElement::Release() {
    const ULONG remaining = --refs_;
    if (!remaining) delete this;
    return remaining;
}

HRESULT STDMETHODCALLTYPE CandidateElement::GetDescription(BSTR *out) {
    if (!out) return E_POINTER;
    *out = SysAllocString(kName);
    return *out ? S_OK : E_OUTOFMEMORY;
}

HRESULT STDMETHODCALLTYPE CandidateElement::GetGUID(GUID *out) {
    if (!out) return E_POINTER;
    *out = kCandidateUi;
    return S_OK;
}

HRESULT STDMETHODCALLTYPE CandidateElement::Show(BOOL show) {
    shown_ = show;
    return S_OK;
}

HRESULT STDMETHODCALLTYPE CandidateElement::IsShown(BOOL *out) {
    if (!out) return E_POINTER;
    *out = shown_;
    return S_OK;
}

HRESULT STDMETHODCALLTYPE CandidateElement::GetUpdatedFlags(DWORD *out) {
    if (!out) return E_POINTER;
    *out = 0x3f; // All six TF_CLUIE_* fields may have changed.
    return S_OK;
}

HRESULT STDMETHODCALLTYPE CandidateElement::GetDocumentMgr(ITfDocumentMgr **out) {
    if (!out) return E_POINTER;
    return document_.CopyTo(out);
}

HRESULT STDMETHODCALLTYPE CandidateElement::GetCount(UINT *out) {
    if (!out) return E_POINTER;
    *out = static_cast<UINT>(items_.size());
    return S_OK;
}

HRESULT STDMETHODCALLTYPE CandidateElement::GetSelection(UINT *out) {
    if (!out) return E_POINTER;
    *out = selected_;
    return S_OK;
}

HRESULT STDMETHODCALLTYPE CandidateElement::GetString(UINT index, BSTR *out) {
    if (!out) return E_POINTER;
    *out = nullptr;
    if (index >= items_.size()) return E_INVALIDARG;
    const auto &text = items_[index];
    *out = SysAllocStringLen(text.data(), static_cast<UINT>(text.size()));
    return *out ? S_OK : E_OUTOFMEMORY;
}

HRESULT STDMETHODCALLTYPE CandidateElement::GetPageIndex(UINT *index, UINT size, UINT *count) {
    if (!count || (size && !index)) return E_POINTER;
    *count = pages();
    for (UINT page = 0; page < std::min(size, *count); ++page) index[page] = page * pageSize_;
    return S_OK;
}

HRESULT STDMETHODCALLTYPE CandidateElement::SetPageIndex(UINT *index, UINT count) {
    if (count && !index) return E_POINTER;
    if (count != pages()) return E_INVALIDARG;
    for (UINT page = 0; page < count; ++page) {
        if (index[page] != page * pageSize_) return E_INVALIDARG;
    }
    return S_OK;
}

HRESULT STDMETHODCALLTYPE CandidateElement::GetCurrentPage(UINT *out) {
    if (!out) return E_POINTER;
    *out = selected_ / pageSize_;
    return S_OK;
}

CandidateUi::~CandidateUi() { clear(); }

void CandidateUi::setManager(ITfThreadMgr *manager) {
    clear();
    manager_.Reset();
    if (manager) manager->QueryInterface(IID_PPV_ARGS(manager_.GetAddressOf()));
}

bool CandidateUi::present(ITfContext *context, std::vector<std::wstring> items, UINT selected,
                          UINT pageSize, bool allowPopup) {
    if (!manager_ || items.empty()) {
        clear();
        return allowPopup;
    }
    ComPtr<ITfDocumentMgr> document;
    if (FAILED(context->GetDocumentMgr(document.GetAddressOf()))) return allowPopup;
    if (!element_) element_.Attach(new (std::nothrow) CandidateElement);
    if (!element_) return allowPopup;
    element_->update(document.Get(), std::move(items), selected, pageSize);
    if (id_ == TF_INVALID_COOKIE) {
        popup_ = allowPopup;
        DWORD id = TF_INVALID_COOKIE;
        if (SUCCEEDED(manager_->BeginUIElement(element_.Get(), &popup_, &id))) id_ = id;
    } else {
        manager_->UpdateUIElement(id_);
    }
    return allowPopup && popup_;
}

void CandidateUi::clear() {
    const DWORD id = std::exchange(id_, TF_INVALID_COOKIE);
    if (manager_ && id != TF_INVALID_COOKIE) manager_->EndUIElement(id);
    element_.Reset();
    popup_ = TRUE;
}
