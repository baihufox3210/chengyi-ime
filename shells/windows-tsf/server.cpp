#include "tsf.h"

#include <new>
#include <cwchar>
#include <iterator>

HMODULE module;

namespace {

std::atomic<long> locks{};

class ClassFactory final : public IClassFactory, private ModuleObject {
public:
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (iid != IID_IUnknown && iid != IID_IClassFactory) return E_NOINTERFACE;
        *out = static_cast<IClassFactory *>(this);
        AddRef();
        return S_OK;
    }

    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs_; }
    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG refs = --refs_;
        if (!refs) delete this;
        return refs;
    }

    HRESULT STDMETHODCALLTYPE CreateInstance(IUnknown *outer, REFIID iid, void **out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        return outer ? CLASS_E_NOAGGREGATION : createTextService(iid, out);
    }

    HRESULT STDMETHODCALLTYPE LockServer(BOOL lock) override {
        if (lock) ++locks;
        else --locks;
        return S_OK;
    }

private:
    std::atomic<ULONG> refs_{1};
};

struct ComInitialization {
    const HRESULT hr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    ~ComInitialization() {
        if (SUCCEEDED(hr)) CoUninitialize();
    }
    bool usable() const { return SUCCEEDED(hr) || hr == RPC_E_CHANGED_MODE; }
};

constexpr wchar_t kClassRoot[] = L"SOFTWARE\\Classes\\CLSID\\";
constexpr size_t kClassKeySize = std::size(kClassRoot) + 38;

void classPath(wchar_t (&path)[kClassKeySize]) {
    std::wmemcpy(path, kClassRoot, std::size(kClassRoot));
    StringFromGUID2(kTextService, path + std::size(kClassRoot) - 1, 39);
}

HRESULT removeClass() {
    wchar_t path[kClassKeySize];
    classPath(path);
    const LSTATUS status = RegDeleteTreeW(HKEY_LOCAL_MACHINE, path);
    if (status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND) return S_OK;
    return HRESULT_FROM_WIN32(status);
}

HRESULT registerClass(const wchar_t *dll, DWORD len, bool &created) {
    wchar_t path[kClassKeySize];
    classPath(path);
    HKEY clsid = nullptr;
    DWORD disposition = 0;
    auto status = RegCreateKeyExW(HKEY_LOCAL_MACHINE, path, 0, nullptr, 0, KEY_WRITE, nullptr,
                                  &clsid, &disposition);
    if (status != ERROR_SUCCESS) return HRESULT_FROM_WIN32(status);
    created = disposition == REG_CREATED_NEW_KEY;
    status = RegSetValueExW(clsid, nullptr, 0, REG_SZ, reinterpret_cast<const BYTE *>(kName),
                            sizeof(kName));
    HKEY server = nullptr;
    if (status == ERROR_SUCCESS) {
        status = RegCreateKeyExW(clsid, L"InprocServer32", 0, nullptr, 0, KEY_SET_VALUE, nullptr,
                                 &server, nullptr);
    }
    if (status == ERROR_SUCCESS) {
        status = RegSetValueExW(server, nullptr, 0, REG_SZ, reinterpret_cast<const BYTE *>(dll),
                                (len + 1) * sizeof(wchar_t));
    }
    if (status == ERROR_SUCCESS) {
        constexpr wchar_t apartment[] = L"Apartment";
        status = RegSetValueExW(server, L"ThreadingModel", 0, REG_SZ,
                                reinterpret_cast<const BYTE *>(apartment), sizeof(apartment));
    }
    if (server) RegCloseKey(server);
    RegCloseKey(clsid);
    return HRESULT_FROM_WIN32(status);
}

HRESULT openProfiles(ITfInputProcessorProfileMgr **profiles) {
    return CoCreateInstance(CLSID_TF_InputProcessorProfiles, nullptr, CLSCTX_INPROC_SERVER,
                            IID_PPV_ARGS(profiles));
}

HRESULT openCategories(ITfCategoryMgr **categories) {
    return CoCreateInstance(CLSID_TF_CategoryMgr, nullptr, CLSCTX_INPROC_SERVER,
                            IID_PPV_ARGS(categories));
}

} // namespace

extern "C" BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, LPVOID) {
    if (reason == DLL_PROCESS_ATTACH) module = instance;
    return TRUE;
}

extern "C" HRESULT WINAPI DllGetClassObject(REFCLSID clsid, REFIID iid, void **out) {
    if (!out) return E_POINTER;
    *out = nullptr;
    if (clsid != kTextService) return CLASS_E_CLASSNOTAVAILABLE;
    auto *factory = new (std::nothrow) ClassFactory;
    if (!factory) return E_OUTOFMEMORY;
    const auto hr = factory->QueryInterface(iid, out);
    factory->Release();
    return hr;
}

extern "C" HRESULT WINAPI DllCanUnloadNow() {
    return ModuleObject::count == 0 && locks == 0 ? S_OK : S_FALSE;
}

extern "C" HRESULT WINAPI DllRegisterServer() {
    wchar_t dll[32768];
    const DWORD len = GetModuleFileNameW(module, dll, static_cast<DWORD>(std::size(dll)));
    if (!len || len == std::size(dll)) return E_FAIL;
    const ComInitialization com;
    if (!com.usable()) return com.hr;

    ComPtr<ITfInputProcessorProfileMgr> profiles;
    auto hr = openProfiles(profiles.GetAddressOf());
    if (FAILED(hr)) return hr;
    ComPtr<ITfCategoryMgr> categories;
    hr = openCategories(categories.GetAddressOf());
    if (FAILED(hr)) return hr;
    bool created = false;
    hr = registerClass(dll, len, created);
    if (FAILED(hr)) {
        if (created) removeClass();
        return hr;
    }
    hr = profiles->RegisterProfile(kTextService, kLanguage, kLanguageProfile, kName,
                                   static_cast<ULONG>(std::size(kName) - 1),
                                   dll, len, 0, nullptr, 0, TRUE, 0);
    if (SUCCEEDED(hr)) {
        hr = categories->RegisterCategory(kTextService, GUID_TFCAT_TIP_KEYBOARD, kTextService);
        if (FAILED(hr) && created) {
            profiles->UnregisterProfile(kTextService, kLanguage, kLanguageProfile, 0);
        }
    }
    if (FAILED(hr) && created) removeClass();
    return hr;
}

extern "C" HRESULT WINAPI DllUnregisterServer() {
    const ComInitialization com;
    if (!com.usable()) return com.hr;
    ComPtr<ITfCategoryMgr> categories;
    auto category = openCategories(categories.GetAddressOf());
    if (SUCCEEDED(category)) {
        category = categories->UnregisterCategory(kTextService, GUID_TFCAT_TIP_KEYBOARD, kTextService);
    }
    ComPtr<ITfInputProcessorProfileMgr> profiles;
    auto profile = openProfiles(profiles.GetAddressOf());
    if (SUCCEEDED(profile)) profile = profiles->UnregisterProfile(kTextService, kLanguage, kLanguageProfile, 0);
    const auto clsid = removeClass();
    if (FAILED(profile)) return profile;
    if (FAILED(category)) return category;
    return clsid;
}
