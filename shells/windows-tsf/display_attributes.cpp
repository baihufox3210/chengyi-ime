#include "display_attributes.h"

#include <algorithm>
#include <new>

namespace {

constexpr GUID kPropAttribute =
    {0x34b45670, 0x7526, 0x11d2, {0xa1, 0x47, 0x00, 0x10, 0x5a, 0x27, 0x99, 0xb5}};

enum Kind : ULONG { Input, Target, Corrected, KindCount };

constexpr GUID kGuids[KindCount] = {
    {0x3b0a4f61, 0x52c7, 0x4c0e, {0x8a, 0x19, 0x7d, 0x2e, 0x90, 0x5b, 0xc4, 0x31}},
    {0x9e61d2b4, 0x0f38, 0x47a5, {0xb3, 0x6c, 0x15, 0xa8, 0x4d, 0xf7, 0x20, 0x9a}},
    {0xc57f18e3, 0xa94d, 0x4b62, {0x9d, 0x05, 0xe1, 0x3c, 0x76, 0x82, 0x4b, 0xf0}},
};

constexpr TF_DISPLAYATTRIBUTE attribute(TF_DA_LINESTYLE line, BOOL bold, TF_DA_ATTR_INFO info) {
    return {{TF_CT_NONE, {0}}, {TF_CT_NONE, {0}}, line, bold, {TF_CT_NONE, {0}}, info};
}

constexpr TF_DISPLAYATTRIBUTE kAttributes[KindCount] = {
    attribute(TF_LS_SOLID, FALSE, TF_ATTR_INPUT),
    attribute(TF_LS_SOLID, TRUE, TF_ATTR_TARGET_CONVERTED),
    attribute(TF_LS_DASH, FALSE, TF_ATTR_CONVERTED),
};

constexpr const wchar_t *kDescriptions[KindCount] = {L"組字", L"選字中", L"自動修正"};

class Info final : public ITfDisplayAttributeInfo, private ModuleObject {
public:
    explicit Info(ULONG kind) : kind_(kind) {}

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (iid != IID_IUnknown && iid != IID_ITfDisplayAttributeInfo) return E_NOINTERFACE;
        *out = static_cast<ITfDisplayAttributeInfo *>(this);
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs_; }
    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG refs = --refs_;
        if (!refs) delete this;
        return refs;
    }

    HRESULT STDMETHODCALLTYPE GetGUID(GUID *out) override {
        if (!out) return E_POINTER;
        *out = kGuids[kind_];
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetDescription(BSTR *out) override {
        if (!out) return E_POINTER;
        *out = SysAllocString(kDescriptions[kind_]);
        return *out ? S_OK : E_OUTOFMEMORY;
    }
    HRESULT STDMETHODCALLTYPE GetAttributeInfo(TF_DISPLAYATTRIBUTE *out) override {
        if (!out) return E_POINTER;
        *out = kAttributes[kind_];
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE SetAttributeInfo(const TF_DISPLAYATTRIBUTE *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE Reset() override { return S_OK; }

private:
    std::atomic<ULONG> refs_{1};
    const ULONG kind_;
};

class Enumerator final : public IEnumTfDisplayAttributeInfo, private ModuleObject {
public:
    explicit Enumerator(ULONG next) : next_(next) {}

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (iid != IID_IUnknown && iid != IID_IEnumTfDisplayAttributeInfo) return E_NOINTERFACE;
        *out = static_cast<IEnumTfDisplayAttributeInfo *>(this);
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs_; }
    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG refs = --refs_;
        if (!refs) delete this;
        return refs;
    }

    HRESULT STDMETHODCALLTYPE Clone(IEnumTfDisplayAttributeInfo **out) override {
        if (!out) return E_POINTER;
        *out = new (std::nothrow) Enumerator(next_);
        return *out ? S_OK : E_OUTOFMEMORY;
    }
    HRESULT STDMETHODCALLTYPE Next(ULONG count, ITfDisplayAttributeInfo **out, ULONG *fetched) override {
        if (!out) return E_POINTER;
        ULONG done = 0;
        for (; done < count && next_ < KindCount; ++done, ++next_) {
            out[done] = new (std::nothrow) Info(next_);
            if (!out[done]) break;
        }
        if (fetched) *fetched = done;
        return done == count ? S_OK : S_FALSE;
    }
    HRESULT STDMETHODCALLTYPE Reset() override {
        next_ = 0;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE Skip(ULONG count) override {
        const ULONG left = KindCount - next_;
        next_ += std::min(count, left);
        return count <= left ? S_OK : S_FALSE;
    }

private:
    std::atomic<ULONG> refs_{1};
    ULONG next_;
};

Kind kindOf(uint32_t style) {
    if (style & Highlight) return Target;
    return style & AutoCorrected ? Corrected : Input;
}

} // namespace

HRESULT DisplayAttributes::enumerate(IEnumTfDisplayAttributeInfo **out) {
    if (!out) return E_POINTER;
    *out = new (std::nothrow) Enumerator(0);
    return *out ? S_OK : E_OUTOFMEMORY;
}

HRESULT DisplayAttributes::find(REFGUID guid, ITfDisplayAttributeInfo **out) {
    if (!out) return E_POINTER;
    *out = nullptr;
    for (ULONG kind = 0; kind < KindCount; ++kind) {
        if (guid != kGuids[kind]) continue;
        *out = new (std::nothrow) Info(kind);
        return *out ? S_OK : E_OUTOFMEMORY;
    }
    return E_INVALIDARG;
}

void DisplayAttributes::activate() {
    ComPtr<ITfCategoryMgr> categories;
    if (FAILED(CoCreateInstance(CLSID_TF_CategoryMgr, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(categories.GetAddressOf())))) return;
    for (ULONG kind = 0; kind < KindCount; ++kind) {
        if (FAILED(categories->RegisterGUID(kGuids[kind], &atoms_[kind]))) atoms_[kind] = 0;
    }
}

void DisplayAttributes::apply(ITfContext *context, TfEditCookie cookie, ITfRange *composition,
                              const std::vector<Segment> &segments) const {
    ComPtr<ITfProperty> property;
    if (FAILED(context->GetProperty(kPropAttribute, property.GetAddressOf()))) return;
    LONG start = 0;
    for (const auto &segment : segments) {
        const LONG end = start + static_cast<LONG>(segment.len);
        const auto atom = atoms_[kindOf(segment.style)];
        ComPtr<ITfRange> range;
        LONG shifted = 0;
        if (atom && SUCCEEDED(composition->Clone(range.GetAddressOf())) &&
            SUCCEEDED(range->Collapse(cookie, TF_ANCHOR_START)) &&
            SUCCEEDED(range->ShiftEnd(cookie, end, &shifted, nullptr)) &&
            SUCCEEDED(range->ShiftStart(cookie, start, &shifted, nullptr))) {
            VARIANT value{};
            value.vt = VT_I4;
            value.lVal = static_cast<LONG>(atom);
            property->SetValue(cookie, range.Get(), &value);
        }
        start = end;
    }
}

void DisplayAttributes::clear(ITfContext *context, TfEditCookie cookie, ITfRange *composition) {
    ComPtr<ITfProperty> property;
    if (SUCCEEDED(context->GetProperty(kPropAttribute, property.GetAddressOf()))) {
        property->Clear(cookie, composition);
    }
}
