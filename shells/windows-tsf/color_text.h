#pragma once

#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <string>

// Draws emoji in color, which GDI cannot do.
class ColorText {
public:
    static bool wanted(const std::wstring &text);

    // Loads Direct2D on first use, so that ordinary candidates never pay for it.
    bool prepare(HFONT font);
    SIZE measure(const std::wstring &text) const;
    // False means that nothing was drawn and GDI has to do it.
    bool draw(HDC dc, const RECT &rect, COLORREF color, const std::wstring &text, bool centered);

private:
    Microsoft::WRL::ComPtr<IDWriteTextLayout> layout(const std::wstring &text, float width, float height) const;

    Microsoft::WRL::ComPtr<IDWriteFactory> writer_;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> target_;
    std::wstring family_;
    float size_ = 0;
    bool failed_ = false;
};
