#include "tsf.h"

#include <new>
#include <cwchar>
#include <iterator>
#include <string_view>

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

namespace {

constexpr GUID kUiElementCategory =
    {0x49d2f9cf, 0x1f5e, 0x11d7, {0xa6, 0xd3, 0x00, 0x06, 0x5b, 0x84, 0x43, 0x5c}};
constexpr GUID kImmersiveCategory =
    {0x13a016df, 0x560b, 0x46cd, {0x94, 0x7a, 0x4c, 0x3a, 0xf1, 0xe0, 0xe3, 0x5d}};
constexpr GUID kDisplayAttributeCategory =
    {0x046b8c80, 0x1647, 0x40f7, {0x9b, 0x21, 0xb9, 0x3b, 0x81, 0xaa, 0xbc, 0x1b}};
constexpr const GUID *kCategories[] = {
    &GUID_TFCAT_TIP_KEYBOARD, &kUiElementCategory, &kImmersiveCategory, &kDisplayAttributeCategory,
};

HRESULT registerServer(bool comOnly, bool forwarder) {
    wchar_t dll[32768];
    const DWORD len = GetModuleFileNameW(module, dll, static_cast<DWORD>(std::size(dll)));
    if (!len || len == std::size(dll)) return E_FAIL;
    wchar_t shim[32768];
    const wchar_t *server = dll;
    DWORD serverLen = len;
    if (forwarder) {
        const auto folder = std::wstring_view(dll, len).find_last_of(L"\\/");
        if (folder == std::wstring_view::npos) return E_FAIL;
        constexpr wchar_t name[] = L"chengyi-tsf.dll";
        if (folder + 1 + std::size(name) > std::size(shim)) return E_FAIL;
        std::wmemcpy(shim, dll, folder + 1);
        std::wmemcpy(shim + folder + 1, name, std::size(name));
        if (GetFileAttributesW(shim) == INVALID_FILE_ATTRIBUTES) {
            return HRESULT_FROM_WIN32(GetLastError());
        }
        server = shim;
        serverLen = static_cast<DWORD>(folder + std::size(name));
    }

    if (comOnly) {
        bool created = false;
        const auto hr = registerClass(server, serverLen, created);
        if (FAILED(hr) && created) removeClass();
        return hr;
    }

    const ComInitialization com;
    if (!com.usable()) return com.hr;
    ComPtr<ITfInputProcessorProfileMgr> profiles;
    auto hr = openProfiles(profiles.GetAddressOf());
    if (FAILED(hr)) return hr;
    ComPtr<ITfCategoryMgr> categories;
    hr = openCategories(categories.GetAddressOf());
    if (FAILED(hr)) return hr;

    bool created = false;
    hr = registerClass(server, serverLen, created);
    if (FAILED(hr)) {
        if (created) removeClass();
        return hr;
    }
    hr = profiles->RegisterProfile(kTextService, kLanguage, kLanguageProfile, kName,
                                   static_cast<ULONG>(std::size(kName) - 1),
                                   dll, len, 0, nullptr, 0, TRUE, 0);
    if (SUCCEEDED(hr)) {
        for (const GUID *category : kCategories) {
            hr = categories->RegisterCategory(kTextService, *category, kTextService);
            if (FAILED(hr)) break;
        }
        if (FAILED(hr) && created) {
            for (const GUID *category : kCategories) {
                categories->UnregisterCategory(kTextService, *category, kTextService);
            }
            profiles->UnregisterProfile(kTextService, kLanguage, kLanguageProfile, 0);
        }
    }
    if (FAILED(hr) && created) removeClass();
    return hr;
}

} // namespace

extern "C" HRESULT WINAPI DllRegisterServer() {
    return registerServer(false, false);
}

extern "C" HRESULT WINAPI DllUnregisterServer() {
    const ComInitialization com;
    if (!com.usable()) return com.hr;
    ComPtr<ITfCategoryMgr> categories;
    auto category = openCategories(categories.GetAddressOf());
    if (SUCCEEDED(category)) {
        // Older builds only registered the keyboard category. Remove the profile even if
        // a category is absent.
        for (const GUID *guid : kCategories) {
            if (const auto hr = categories->UnregisterCategory(kTextService, *guid, kTextService);
                FAILED(hr) && guid == &GUID_TFCAT_TIP_KEYBOARD) category = hr;
        }
    }
    ComPtr<ITfInputProcessorProfileMgr> profiles;
    auto profile = openProfiles(profiles.GetAddressOf());
    if (SUCCEEDED(profile)) profile = profiles->UnregisterProfile(kTextService, kLanguage, kLanguageProfile, 0);
    const auto clsid = removeClass();
    if (FAILED(profile)) return profile;
    if (FAILED(category)) return category;
    return clsid;
}


extern "C" HRESULT WINAPI DllInstall(BOOL install, LPCWSTR options) {
    const std::wstring_view mode = options ? options : L"";
    if (install && mode == L"check-user") {
        const ComInitialization com;
        if (!com.usable()) return com.hr;
        ComPtr<ITfInputProcessorProfiles> profiles;
        auto hr = CoCreateInstance(CLSID_TF_InputProcessorProfiles, nullptr, CLSCTX_INPROC_SERVER,
                                   IID_PPV_ARGS(profiles.GetAddressOf()));
        if (FAILED(hr)) return hr;
        BOOL enabled = FALSE;
        hr = profiles->IsEnabledLanguageProfile(kTextService, kLanguage, kLanguageProfile, &enabled);
        if (FAILED(hr)) return hr;
        return enabled ? S_OK : E_FAIL;
    }
    if (mode == L"com-only") {
        return install ? registerServer(true, false) : removeClass();
    }
    if (mode == L"arm64x") {
        return install ? registerServer(false, true) : DllUnregisterServer();
    }
    return E_INVALIDARG;
}
