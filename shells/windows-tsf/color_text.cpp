#include "color_text.h"

#include <algorithm>
#include <cmath>
#include <cstdlib>
#include <iterator>

using Microsoft::WRL::ComPtr;

namespace {

constexpr wchar_t kEmojiFont[] = L"Segoe UI Emoji";

struct Range {
    wchar_t first, last;
};

// Characters below U+10000 that Unicode shows as emoji without a variation selector.
constexpr Range kEmoji[] = {
    {0x231a, 0x231b}, {0x23e9, 0x23ec}, {0x23f0, 0x23f0}, {0x23f3, 0x23f3}, {0x25fd, 0x25fe}, {0x2614, 0x2615},
    {0x2648, 0x2653}, {0x267f, 0x267f}, {0x2693, 0x2693}, {0x26a1, 0x26a1}, {0x26aa, 0x26ab}, {0x26bd, 0x26be},
    {0x26c4, 0x26c5}, {0x26ce, 0x26ce}, {0x26d4, 0x26d4}, {0x26ea, 0x26ea}, {0x26f2, 0x26f3}, {0x26f5, 0x26f5},
    {0x26fa, 0x26fa}, {0x26fd, 0x26fd}, {0x2705, 0x2705}, {0x270a, 0x270b}, {0x2728, 0x2728}, {0x274c, 0x274c},
    {0x274e, 0x274e}, {0x2753, 0x2755}, {0x2757, 0x2757}, {0x2795, 0x2797}, {0x27b0, 0x27b0}, {0x27bf, 0x27bf},
    {0x2b1b, 0x2b1c}, {0x2b50, 0x2b50}, {0x2b55, 0x2b55},
};

bool emoji(wchar_t unit) {
    // U+1F000 to U+1FBFF, and the selector that asks for the emoji form.
    return (unit >= 0xd83c && unit <= 0xd83e) || unit == 0xfe0f ||
           std::any_of(std::begin(kEmoji), std::end(kEmoji),
                       [unit](const Range &range) { return unit >= range.first && unit <= range.last; });
}

template <typename Function>
Function systemFunction(const wchar_t *dll, const char *name) {
    // Never unloaded: the objects made by these libraries can outlive any one window.
    const HMODULE library = LoadLibraryExW(dll, nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    const auto address = library ? GetProcAddress(library, name) : nullptr;
    return reinterpret_cast<Function>(reinterpret_cast<void (WINAPI *)()>(address));
}

} // namespace

bool ColorText::wanted(const std::wstring &text) { return std::any_of(text.begin(), text.end(), emoji); }

bool ColorText::prepare(HFONT font) {
    if (failed_) return false;
    LOGFONTW info{};
    if (!GetObjectW(font, sizeof(info), &info) || !info.lfHeight) return false;
    family_ = info.lfFaceName;
    size_ = static_cast<float>(std::abs(info.lfHeight));
    if (writer_ && target_) return true;

    failed_ = true;
    using CreateWriter = HRESULT (WINAPI *)(DWRITE_FACTORY_TYPE, REFIID, IUnknown **);
    using CreateDrawer = HRESULT (WINAPI *)(D2D1_FACTORY_TYPE, REFIID, const D2D1_FACTORY_OPTIONS *, void **);
    if (!writer_) {
        const auto create = systemFunction<CreateWriter>(L"dwrite.dll", "DWriteCreateFactory");
        if (!create || FAILED(create(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                                     reinterpret_cast<IUnknown **>(writer_.GetAddressOf())))) return false;
    }
    ComPtr<ID2D1Factory> drawer;
    const auto create = systemFunction<CreateDrawer>(L"d2d1.dll", "D2D1CreateFactory");
    if (!create || FAILED(create(D2D1_FACTORY_TYPE_SINGLE_THREADED, __uuidof(ID2D1Factory), nullptr,
                                 reinterpret_cast<void **>(drawer.GetAddressOf())))) return false;
    // At 96 DPI one unit is one pixel. Software rendering needs no graphics device in the host program.
    D2D1_RENDER_TARGET_PROPERTIES properties{};
    properties.type = D2D1_RENDER_TARGET_TYPE_SOFTWARE;
    properties.pixelFormat = {DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE};
    properties.dpiX = properties.dpiY = 96;
    if (FAILED(drawer->CreateDCRenderTarget(&properties, target_.GetAddressOf()))) return false;
    failed_ = false;
    return true;
}

ComPtr<IDWriteTextLayout> ColorText::layout(const std::wstring &text, float width, float height) const {
    ComPtr<IDWriteTextFormat> format;
    ComPtr<IDWriteTextLayout> result;
    if (!writer_ || FAILED(writer_->CreateTextFormat(family_.c_str(), nullptr, DWRITE_FONT_WEIGHT_NORMAL,
                                                     DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size_,
                                                     L"zh-TW", format.GetAddressOf()))) return result;
    format->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    const auto length = static_cast<UINT32>(text.size());
    if (FAILED(writer_->CreateTextLayout(text.c_str(), length, format.Get(), width, height,
                                         result.GetAddressOf()))) return result;
    // The interface font may have its own black glyphs for some emoji. Give each run of them, with the
    // joiners and selectors in between, to the emoji font.
    for (UINT32 i = 0; i < length;) {
        if (!emoji(text[i]) && !(i + 1 < length && text[i + 1] == 0xfe0f)) {
            ++i;
            continue;
        }
        const UINT32 start = i;
        while (i < length && (emoji(text[i]) || IS_LOW_SURROGATE(text[i]) || text[i] == 0x200d ||
                              text[i] == 0x20e3 || text[i] == 0xdb40 ||
                              (i + 1 < length && text[i + 1] == 0xfe0f))) ++i;
        result->SetFontFamilyName(kEmojiFont, {start, i - start});
    }
    return result;
}

SIZE ColorText::measure(const std::wstring &text) const {
    DWRITE_TEXT_METRICS metrics{};
    const auto lines = layout(text, 4096, 4096);
    if (!lines || FAILED(lines->GetMetrics(&metrics))) return {};
    return {static_cast<LONG>(std::ceil(metrics.widthIncludingTrailingWhitespace)),
            static_cast<LONG>(std::ceil(metrics.height))};
}

bool ColorText::draw(HDC dc, const RECT &rect, COLORREF color, const std::wstring &text, bool centered) {
    const auto width = static_cast<float>(rect.right - rect.left);
    const auto lines = layout(text, width, static_cast<float>(rect.bottom - rect.top));
    if (!lines || !target_ || FAILED(target_->BindDC(dc, &rect))) return false;
    DWRITE_TEXT_METRICS metrics{};
    if (centered && SUCCEEDED(lines->GetMetrics(&metrics)) && metrics.width <= width) {
        lines->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    }
    ComPtr<ID2D1SolidColorBrush> brush;
    const D2D1_COLOR_F paint{GetRValue(color) / 255.0f, GetGValue(color) / 255.0f, GetBValue(color) / 255.0f, 1};
    if (FAILED(target_->CreateSolidColorBrush(&paint, nullptr, brush.GetAddressOf()))) return false;
    // ClearType would need an opaque background that Direct2D itself has drawn.
    target_->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
    target_->BeginDraw();
    target_->DrawTextLayout({0, 0}, lines.Get(), brush.Get(),
                            static_cast<D2D1_DRAW_TEXT_OPTIONS>(D2D1_DRAW_TEXT_OPTIONS_CLIP |
                                                                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT));
    if (SUCCEEDED(target_->EndDraw())) return true;
    // Make a new target next time.
    target_.Reset();
    return false;
}
