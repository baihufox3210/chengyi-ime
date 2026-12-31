// Exercises the candidate and notice windows with a fake document.
#include "display_attributes.h"
#include "popup.h"
#include "fakes.h"

#include <cstdio>
#include <cstring>
#include <string_view>
#include <utility>

HMODULE module;

namespace {

bool check(bool condition, const char *description) {
    if (!condition) std::fprintf(stderr, "Failed: %s\n", description);
    return condition;
}

// Counts the yellow pixels of a window, which only colored emoji have. Saves a bitmap file if there is a path.
int inspect(HWND window, const wchar_t *path) {
    RECT client{};
    GetClientRect(window, &client);
    UpdateWindow(window);
    HDC dc = GetDC(window);
    HDC memory = CreateCompatibleDC(dc);
    BITMAPINFO info{};
    info.bmiHeader = {sizeof(BITMAPINFOHEADER), client.right, client.bottom, 1, 32, BI_RGB, 0, 0, 0, 0, 0};
    void *pixels = nullptr;
    HBITMAP bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &pixels, nullptr, 0);
    const auto old = SelectObject(memory, bitmap);
    BitBlt(memory, 0, 0, client.right, client.bottom, dc, 0, 0, SRCCOPY);
    GdiFlush();
    int yellow = 0;
    for (LONG i = 0; i < client.right * client.bottom; ++i) {
        const auto *pixel = static_cast<const BYTE *>(pixels) + i * 4; // Blue, green, red.
        yellow += pixel[2] > 200 && pixel[1] > 140 && pixel[0] < 120;
    }
    const DWORD size = static_cast<DWORD>(client.right * client.bottom * 4);
    const DWORD offset = sizeof(BITMAPFILEHEADER) + sizeof(BITMAPINFOHEADER);
    const BITMAPFILEHEADER header{0x4d42, offset + size, 0, 0, offset};
    if (path) {
        HANDLE file = CreateFileW(path, GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        DWORD written = 0;
        WriteFile(file, &header, sizeof(header), &written, nullptr);
        WriteFile(file, &info.bmiHeader, sizeof(info.bmiHeader), &written, nullptr);
        WriteFile(file, pixels, size, &written, nullptr);
        CloseHandle(file);
    }
    SelectObject(memory, old);
    DeleteObject(bitmap);
    DeleteDC(memory);
    ReleaseDC(window, dc);
    return yellow;
}

bool hasEmojiFont() {
    HDC dc = GetDC(nullptr);
    LOGFONTW font{};
    font.lfCharSet = DEFAULT_CHARSET;
    lstrcpynW(font.lfFaceName, L"Segoe UI Emoji", LF_FACESIZE);
    bool found = false;
    EnumFontFamiliesExW(dc, &font, [](const LOGFONTW *, const TEXTMETRICW *, DWORD, LPARAM data) {
        *reinterpret_cast<bool *>(data) = true;
        return 0;
    }, reinterpret_cast<LPARAM>(&found), 0);
    ReleaseDC(nullptr, dc);
    return found;
}

// Clicks every spot on a grid and returns the distinct keys, in reading order.
std::wstring clickAll(std::wstring &log) {
    log.clear();
    const HWND window = findPopup();
    if (!window) return log;
    RECT client{};
    GetClientRect(window, &client);
    for (int y = 1; y < client.bottom; y += 6) {
        for (int x = 1; x < client.right; x += 6) SendMessageW(window, WM_LBUTTONUP, 0, MAKELPARAM(x, y));
    }
    std::wstring keys;
    for (const wchar_t key : log) {
        if (keys.find(key) == std::wstring::npos) keys += key;
    }
    return keys;
}

bool testEmojiDetection() {
    for (const auto *text : {L"😀", L"❤️", L"⭐", L"讚👍", L"1️⃣"}) {
        if (!check(ColorText::wanted(text), "recognize an emoji")) return false;
    }
    for (const auto *text : {L"你好", L"𠮷", L"(＾▽＾)♡", L"★", L"→"}) {
        if (!check(!ColorText::wanted(text), "leave ordinary text to GDI")) return false;
    }
    return true;
}

bool testAttributes() {
    ComPtr<IEnumTfDisplayAttributeInfo> all;
    if (!check(DisplayAttributes::enumerate(all.GetAddressOf()) == S_OK, "enumerate display attributes")) return false;
    int count = 0;
    ComPtr<ITfDisplayAttributeInfo> info;
    while (all->Next(1, info.ReleaseAndGetAddressOf(), nullptr) == S_OK) {
        GUID guid{};
        ComPtr<ITfDisplayAttributeInfo> same;
        TF_DISPLAYATTRIBUTE attribute{};
        if (!check(info->GetGUID(&guid) == S_OK && DisplayAttributes::find(guid, same.GetAddressOf()) == S_OK &&
                   same->GetAttributeInfo(&attribute) == S_OK && attribute.lsStyle != TF_LS_NONE,
                   "look up an underlined display attribute")) return false;
        ++count;
    }
    ComPtr<ITfDisplayAttributeInfo> none;
    return check(count == 3, "three display attributes") &&
           check(DisplayAttributes::find(IID_IUnknown, none.GetAddressOf()) == E_INVALIDARG, "reject unknown attributes");
}

bool testPopups(bool capture) {
    const HWND owner = CreateWindowExW(0, L"STATIC", L"owner", WS_OVERLAPPEDWINDOW, 100, 100, 700, 500,
                                       nullptr, nullptr, module, nullptr);
    Context context(owner);
    std::wstring log;
    CandidateWindow candidates([&](uint32_t ch, NamedKey named) {
        log += named == NamedKey::PageUp ? L'<' : named == NamedKey::PageDown ? L'>' : static_cast<wchar_t>(ch);
    });

    CandidatePage words{{L"你好", L"妳好", L"擬好", L"泥"}, 1, 0, 3, false, {}};
    candidates.show(&context, 0, nullptr, words);
    inspect(findPopup(), capture ? L"words.bmp" : nullptr);
    if (!check(clickAll(log) == L"<>1234", "click every word and both page buttons")) return false;
    words.pages = 1;
    candidates.show(&context, 0, nullptr, words);
    if (!check(clickAll(log) == L"1234", "a single page has no page buttons")) return false;

    CandidatePage symbols{{L"😀", L"👨‍👩‍👧", L"⭐", L"❤️", L"讚👍", L"(｡•̀ᴗ-)✧", L"¯\\_(ツ)_/¯"}, 0, 0, 2, true,
                          L"搜尋／點選符號"};
    candidates.show(&context, 0, nullptr, symbols);
    const int yellow = inspect(findPopup(), capture ? L"symbols.bmp" : nullptr);
    if (!hasEmojiFont()) std::puts("Skipped the emoji colors: Segoe UI Emoji is not installed.");
    else if (!check(yellow > 50, "draw emoji in color")) return false;
    if (!check(clickAll(log) == L"1234567<>", "click every symbol and both page buttons")) return false;
    candidates.show(&context, 0, nullptr, {{}, 0, 0, 0, true, L"搜尋 zz"});
    if (!check(candidates.visible() && clickAll(log).empty(), "an empty search shows its text")) return false;
    candidates.show(&context, 0, nullptr, {});
    if (!check(!candidates.visible(), "an empty page closes the window")) return false;

    // A caret at the edge of a scrolled line is only partly visible.
    context.view.clip = TRUE;
    candidates.show(&context, 0, nullptr, words);
    if (!check(candidates.visible(), "show candidates at a clipped caret")) return false;
    context.view.clip = FALSE;

    // Windowless controls have no window of their own.
    Context windowless(nullptr);
    ShowWindow(owner, SW_SHOWNA);
    SetFocus(owner);
    candidates.show(&windowless, 0, nullptr, words);
    if (!check(GetFocus() == owner && candidates.visible(), "show candidates in a windowless control")) return false;
    candidates.show(&context, 0, nullptr, {});

    // A click can close the window that is handling it.
    CandidateWindow *self = nullptr;
    int clicks = 0;
    CandidateWindow closing([&](uint32_t, NamedKey) {
        ++clicks;
        self->clear();
    });
    self = &closing;
    closing.show(&context, 0, nullptr, words);
    clickAll(log);
    if (!check(clicks == 1 && !closing.visible(), "close the window from its own click")) return false;

    NoticeWindow notice;
    notice.show(L"組字已滿，請先按 Enter 送出文字或刪除部分內容。這是一段較長的說明，用來確認文字會自動換行。");
    inspect(findPopup(true), capture ? L"notice.bmp" : nullptr);
    if (!check(notice.visible(), "show a notice")) return false;

    // Losing the owner takes the popup with it.
    candidates.show(&context, 0, nullptr, words);
    DestroyWindow(owner);
    return check(!candidates.visible(), "forget a window that was destroyed with its owner");
}

} // namespace

int main(int argc, char **argv) {
    module = GetModuleHandleW(nullptr);
    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    // "capture" saves each window as a bitmap in the current directory.
    const bool passed = testAttributes() && testEmojiDetection() && testPopups(argc > 1 && !std::strcmp(argv[1], "capture"));
    CoUninitialize();
    return passed ? 0 : 1;
}
