#include "frontend.h"
#include "tsf.h"

#include <cstdio>
#include <memory>
#include <string_view>

namespace {

bool check(bool condition, const char *description) {
    if (!condition) std::fprintf(stderr, "Failed: %s\n", description);
    return condition;
}

template <typename Function>
Function loadExport(HMODULE dll, const char *name) {
    const auto address = GetProcAddress(dll, name);
    // Cast through the generic Windows function pointer before assigning a signature.
    return reinterpret_cast<Function>(reinterpret_cast<void (WINAPI *)()>(address));
}

bool testClassFactory(HMODULE dll) {
    using GetFactory = HRESULT (WINAPI *)(REFCLSID, REFIID, void **);
    using CanUnload = HRESULT (WINAPI *)();
    const auto create = loadExport<GetFactory>(dll, "DllGetClassObject");
    const auto canUnload = loadExport<CanUnload>(dll, "DllCanUnloadNow");
    if (!check(create && canUnload && GetProcAddress(dll, "DllRegisterServer") &&
               GetProcAddress(dll, "DllUnregisterServer"), "resolve COM and registration exports")) {
        return false;
    }

    ComPtr<IClassFactory> factory;
    if (!check(canUnload() == S_OK, "unused DLL can unload") ||
        !check(create(kTextService, IID_PPV_ARGS(factory.GetAddressOf())) == S_OK && factory,
               "create COM class factory") ||
        !check(canUnload() == S_FALSE, "class factory pins DLL")) return false;

    ComPtr<ITfTextInputProcessorEx> tip;
    if (!check(factory->CreateInstance(nullptr, IID_ITfTextInputProcessorEx,
                                       reinterpret_cast<void **>(tip.GetAddressOf())) == S_OK && tip,
               "create TSF text service")) return false;
    ComPtr<ITfDisplayAttributeProvider> attributes;
    if (!check(tip->QueryInterface(kDisplayAttributeProvider,
                                   reinterpret_cast<void **>(attributes.GetAddressOf())) == S_OK,
               "provide display attributes")) return false;
    attributes.Reset();
    factory.Reset();
    if (!check(canUnload() == S_FALSE, "text service pins DLL")) return false;
    tip.Reset();
    return check(canUnload() == S_OK, "DLL can unload after releasing the text service");
}

bool testDll() {
    const auto dll = LoadLibraryExW(L"chengyi-tsf.dll", nullptr,
                                    LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!dll) {
        std::fprintf(stderr, "LoadLibraryExW failed: %lu\n", GetLastError());
        return false;
    }
    const bool passed = testClassFactory(dll);
    FreeLibrary(dll);
    return passed;
}

std::u16string_view textView(Text text) {
    return text.len ? std::u16string_view(text.data, text.len) : std::u16string_view{};
}

bool testFrontend(bool connectDaemon) {
    std::unique_ptr<Frontend, decltype(&chengyi_tsf_free)> frontend(
        chengyi_tsf_new(u".", 1), chengyi_tsf_free);
    if (!check(frontend != nullptr, "initialize frontend with the sample dictionaries")) return false;

    if (connectDaemon) {
        constexpr std::u16string_view app = u"chengyi-windows-smoke";
        chengyi_tsf_focus(frontend.get(), app.data(), app.size(), true);
        if (!check(chengyi_tsf_has_remote(frontend.get()), "connect to the Windows daemon")) return false;
    }

    constexpr std::u16string_view left = u"昨天𠮷";
    constexpr std::u16string_view right = u"。";
    chengyi_tsf_surrounding(frontend.get(), left.data(), left.size(), right.data(), right.size());
    if (!check(chengyi_tsf_has_remote(frontend.get()) == connectDaemon,
               "keep the daemon connection after sending the surrounding text")) return false;

    UpdateView update{};
    const auto send = [&](uint32_t ch, NamedKey named = NamedKey::None, uint32_t mods = 0) {
        const auto key = static_cast<uint32_t>(named);
        return chengyi_tsf_test_key(frontend.get(), ch, key, mods) &&
               chengyi_tsf_key(frontend.get(), ch, key, mods, &update);
    };
    for (const char ch : std::string_view("su3cl3")) {
        if (!check(send(ch), "consume a Zhuyin key")) return false;
    }
    if (!check(textView(update.preedit) == u"你好" && update.cursor == 2,
               "preedit text and UTF-16 caret cross the C ABI") ||
        !check(update.segmentCount > 0 && chengyi_tsf_segment(frontend.get(), 0).len > 0,
               "read preedit segments across the C ABI") ||
        !check(send(0, NamedKey::Down) && update.candidateCount > 0 &&
               update.selected < update.candidateCount, "open the candidate list") ||
        !check(!textView(chengyi_tsf_candidate(frontend.get(), update.selected)).empty(),
               "read candidate text across the C ABI") ||
        !check(update.pageSize == 9, "read the candidate page size across the C ABI") ||
        !check(send('1') && update.candidateCount == 0, "select a candidate with 1")) return false;

    for (const char ch : std::string_view(" OK")) {
        if (!check(send(ch), "consume an English input key")) return false;
    }
    if (!check(send(0, NamedKey::Enter), "commit with Enter")) return false;
    const auto committed = textView(update.commit);
    if (!check(committed.starts_with(u"你好") && committed.ends_with(u"OK"), "commit mixed text") ||
        !check(update.preedit.data && !update.preedit.len, "return an explicit preedit clear")) return false;

    constexpr auto regular = static_cast<uint32_t>(NamedKey::None);
    if (!check(send('.', NamedKey::None, Ctrl) && textView(update.commit) == u"。",
               "Ctrl+period commits a fullwidth period") ||
        !check(send('s') && send('u') && send('3'), "compose before typing punctuation") ||
        !check(send(',', NamedKey::None, Ctrl) && textView(update.preedit) == u"你，",
               "Ctrl+comma adds fullwidth punctuation to the composition") ||
        !check(!chengyi_tsf_test_key(frontend.get(), 'A', regular, Ctrl), "Ctrl+A belongs to the application")) {
        return false;
    }
    if (!check(!chengyi_tsf_key(frontend.get(), 'A', regular, Ctrl, &update) &&
               textView(update.commit) == u"你，" && update.preedit.data && !update.preedit.len,
               "Ctrl+A ends the composition and passes through")) return false;
    if (!connectDaemon) return true;

    // Leaving a field mid-composition must not leak into the next one.
    if (!check(send('s') && send('u') && send('3'), "compose before leaving the field")) return false;
    chengyi_tsf_reset(frontend.get());
    constexpr std::u16string_view next = u"chengyi-windows-smoke";
    chengyi_tsf_focus(frontend.get(), next.data(), next.size(), true);
    if (!check(chengyi_tsf_has_remote(frontend.get()) &&
               !chengyi_tsf_test_key(frontend.get(), 0, static_cast<uint32_t>(NamedKey::Enter), 0),
               "reconnect with an empty composition")) return false;

    // smoke-daemon.ps1 installs the bundled symbol plugins for the daemon and this client.
    return check(!chengyi_tsf_test_key(frontend.get(), 'l', regular, Ctrl | Alt),
                 "an unassigned Ctrl+Alt shortcut belongs to the application") &&
           check(send('e', NamedKey::None, Ctrl | Alt) && update.candidateCount > 0 && update.picker &&
                 !textView(update.hint).empty(),
                 "Ctrl+Alt+E opens the emoji palette") &&
           check(send('q') && send('q') && send('q') && update.candidateCount == 0 &&
                 send(0, NamedKey::Backspace) && send(0, NamedKey::Backspace) &&
                 send(0, NamedKey::Backspace) && update.candidateCount > 0,
                 "a palette search without matches keeps the keyboard") &&
           check(send('1') && !textView(update.commit).empty() && update.candidateCount == 0,
                 "commit a symbol from the palette");
}

} // namespace

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    const std::string_view test = argv[1];
    if (test == "dll") return testDll() ? 0 : 1;
    if (test == "frontend") return testFrontend(false) ? 0 : 1;
    if (test == "daemon") return testFrontend(true) ? 0 : 1;
    return 2;
}
