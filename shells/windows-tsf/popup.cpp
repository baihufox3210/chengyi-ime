#include "popup.h"

#include <commctrl.h>
#include <dwmapi.h>

#include <algorithm>
#include <iterator>
#include <utility>

namespace {

constexpr UINT_PTR kTimer = 1;
constexpr UINT kNoticeMs = 8'000;
constexpr UINT kSingleLine = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;

// Older Windows SDKs do not name these Windows 11 attributes.
constexpr DWORD kCornerPreference = 33;
constexpr DWORD kBorderColor = 34;
constexpr DWORD kRoundCorners = 2;

bool darkMode() {
    DWORD light = 1;
    DWORD size = sizeof(light);
    RegGetValueW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
                 L"AppsUseLightTheme", RRF_RT_REG_DWORD, nullptr, &light, &size);
    return light == 0;
}

void fill(HDC dc, const RECT &rect, COLORREF color) {
    SetDCBrushColor(dc, color);
    FillRect(dc, &rect, static_cast<HBRUSH>(GetStockObject(DC_BRUSH)));
}

void fillRound(HDC dc, const RECT &rect, COLORREF color, int radius) {
    const auto brush = SelectObject(dc, GetStockObject(DC_BRUSH));
    const auto pen = SelectObject(dc, GetStockObject(NULL_PEN));
    SetDCBrushColor(dc, color);
    RoundRect(dc, rect.left, rect.top, rect.right + 1, rect.bottom + 1, radius, radius);
    SelectObject(dc, pen);
    SelectObject(dc, brush);
}

} // namespace

HWND viewWindow(ITfContextView *view) {
    HWND window = nullptr;
    return SUCCEEDED(view->GetWnd(&window)) && window ? window : GetFocus();
}

bool caretRect(ITfContextView *view, TfEditCookie cookie, ITfRange *caret, HWND owner, RECT *rect,
               bool partial) {
    BOOL clipped = FALSE;
    if (SUCCEEDED(view->GetTextExt(cookie, caret, rect, &clipped))) {
        return (partial || !clipped) && (rect->left || rect->top || !IsRectEmpty(rect));
    }
    GUITHREADINFO gui{};
    gui.cbSize = sizeof(gui);
    if (!GetGUIThreadInfo(GetCurrentThreadId(), &gui) || !gui.hwndCaret ||
        GetAncestor(gui.hwndCaret, GA_ROOT) != GetAncestor(owner, GA_ROOT)) {
        return false;
    }
    *rect = gui.rcCaret;
    MapWindowPoints(gui.hwndCaret, nullptr, reinterpret_cast<POINT *>(rect), 2);
    return true;
}

void Popup::clear() {
    if (window_) DestroyWindow(std::exchange(window_, nullptr));
    owner_ = nullptr;
    if (font_) DeleteObject(font_);
    if (small_) DeleteObject(small_);
    font_ = small_ = nullptr;
    dpi_ = 0;
}

bool Popup::open(HWND owner, UINT dpi, DWORD extraStyle) {
    if (!dpi) dpi = 96;
    if (owner_ != owner || dpi_ != dpi) clear();
    if (window_) return true;
    NONCLIENTMETRICSW metrics{};
    metrics.cbSize = sizeof(metrics);
    LOGFONTW font{};
    if (SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, metrics.cbSize, &metrics, 0, dpi)) {
        font = metrics.lfMessageFont;
    } else {
        GetObjectW(GetStockObject(DEFAULT_GUI_FONT), sizeof(font), &font);
    }
    small_ = CreateFontIndirectW(&font);
    font.lfHeight = MulDiv(font.lfHeight, 4, 3);
    font_ = CreateFontIndirectW(&font);
    // A subclassed system class leaves nothing registered when the DLL unloads.
    window_ = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | extraStyle, L"STATIC", nullptr, WS_POPUP,
                              0, 0, 0, 0, owner, nullptr, module, nullptr);
    if (!window_ || !SetWindowSubclass(window_, dispatch, 1, reinterpret_cast<DWORD_PTR>(this))) {
        clear();
        return false;
    }
    owner_ = owner;
    dpi_ = dpi;
    rounded_ = SUCCEEDED(DwmSetWindowAttribute(window_, kCornerPreference, &kRoundCorners, sizeof(kRoundCorners)));
    return true;
}

void Popup::place(int x, int y, int width, int height) {
    if (rounded_) {
        const COLORREF border = colors().border;
        DwmSetWindowAttribute(window_, kBorderColor, &border, sizeof(border));
    }
    SetWindowPos(window_, HWND_TOP, x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    InvalidateRect(window_, nullptr, FALSE);
}

SIZE Popup::measure(HFONT font, const std::wstring &text) const {
    SIZE size{};
    HDC dc = GetDC(window_);
    if (!dc) return size;
    const auto old = SelectObject(dc, font);
    RECT rect{};
    DrawTextW(dc, text.c_str(), static_cast<int>(text.size()), &rect, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    if (old) SelectObject(dc, old);
    ReleaseDC(window_, dc);
    return {rect.right, rect.bottom};
}

void Popup::draw(HDC dc, HFONT font, COLORREF color, const std::wstring &text, RECT rect, UINT format) const {
    const auto old = SelectObject(dc, font);
    SetTextColor(dc, color);
    DrawTextW(dc, text.c_str(), static_cast<int>(text.size()), &rect, format);
    if (old) SelectObject(dc, old);
}

// The manager's palette (shells/manager/qml/Theme.qml).
Popup::Colors Popup::colors() {
    HIGHCONTRASTW contrast{};
    contrast.cbSize = sizeof(contrast);
    if (SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof(contrast), &contrast, 0) &&
        (contrast.dwFlags & HCF_HIGHCONTRASTON)) {
        const auto text = GetSysColor(COLOR_WINDOWTEXT);
        const auto window = GetSysColor(COLOR_WINDOW);
        return {window, text, text, text, GetSysColor(COLOR_HIGHLIGHTTEXT), GetSysColor(COLOR_HIGHLIGHT), window};
    }
    if (darkMode()) {
        return {RGB(0x25, 0x2c, 0x39), RGB(0x38, 0x42, 0x52), RGB(0xf2, 0xf5, 0xfa), RGB(0xb2, 0xbc, 0xcd),
                RGB(0xad, 0xca, 0xfb), RGB(0x35, 0x3f, 0x50), RGB(0x2d, 0x35, 0x44)};
    }
    return {RGB(0xff, 0xff, 0xff), RGB(0xd8, 0xe0, 0xeb), RGB(0x18, 0x23, 0x35), RGB(0x4c, 0x5b, 0x70),
            RGB(0x35, 0x5c, 0x8c), RGB(0xe4, 0xeb, 0xf4), RGB(0xf0, 0xf3, 0xf8)};
}

void Popup::paintWindow() {
    PAINTSTRUCT paintStruct{};
    HDC dc = BeginPaint(window_, &paintStruct);
    if (!dc) return;
    RECT client{};
    GetClientRect(window_, &client);
    HDC memory = CreateCompatibleDC(dc);
    HBITMAP bitmap = CreateCompatibleBitmap(dc, client.right, client.bottom);
    if (memory && bitmap) {
        const auto old = SelectObject(memory, bitmap);
        const auto palette = colors();
        fill(memory, client, palette.surface);
        SetBkMode(memory, TRANSPARENT);
        paint(memory, palette);
        if (!rounded_) {
            SetDCBrushColor(memory, palette.border);
            FrameRect(memory, &client, static_cast<HBRUSH>(GetStockObject(DC_BRUSH)));
        }
        BitBlt(dc, 0, 0, client.right, client.bottom, memory, 0, 0, SRCCOPY);
        SelectObject(memory, old);
    }
    if (bitmap) DeleteObject(bitmap);
    if (memory) DeleteDC(memory);
    EndPaint(window_, &paintStruct);
}

LRESULT CALLBACK Popup::dispatch(HWND window, UINT message, WPARAM wparam, LPARAM lparam, UINT_PTR,
                                 DWORD_PTR data) {
    auto &popup = *reinterpret_cast<Popup *>(data);
    const POINT point{static_cast<short>(LOWORD(lparam)), static_cast<short>(HIWORD(lparam))};
    switch (message) {
    case WM_NCDESTROY:
        // The owner can close first and take the popup with it.
        RemoveWindowSubclass(window, dispatch, 1);
        if (popup.window_ == window) popup.window_ = nullptr;
        break;
    case WM_ERASEBKGND:
        return 1;
    case WM_PAINT:
        popup.paintWindow();
        return 0;
    case WM_NCHITTEST:
        return HTCLIENT; // STATIC lets clicks through by default.
    case WM_MOUSEACTIVATE:
        return MA_NOACTIVATE;
    case WM_SETCURSOR:
        SetCursor(LoadCursorW(nullptr, reinterpret_cast<LPCWSTR>(IDC_ARROW)));
        return TRUE;
    case WM_MOUSEMOVE: {
        TRACKMOUSEEVENT track{sizeof(track), TME_LEAVE, window, 0};
        TrackMouseEvent(&track);
        popup.hover(point);
        return 0;
    }
    case WM_MOUSELEAVE:
        popup.hover({-1, -1});
        return 0;
    case WM_LBUTTONUP:
        popup.click(point);
        return 0;
    case WM_TIMER:
        if (wparam != kTimer) break;
        popup.timer();
        return 0;
    default:
        break;
    }
    return DefSubclassProc(window, message, wparam, lparam);
}

void CandidateWindow::show(ITfContext *context, TfEditCookie cookie, ITfRange *caret, CandidatePage page) {
    ComPtr<ITfContextView> view;
    HWND owner = nullptr;
    RECT anchor{};
    if (page.empty() || FAILED(context->GetActiveView(view.GetAddressOf())) ||
        !(owner = viewWindow(view.Get())) || !caretRect(view.Get(), cookie, caret, owner, &anchor, true) ||
        !open(owner, GetDpiForWindow(owner), 0)) {
        clear();
        return;
    }
    page_ = std::move(page);

    MONITORINFO monitor{};
    monitor.cbSize = sizeof(monitor);
    const bool bounded = GetMonitorInfoW(MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST), &monitor);
    const RECT &work = monitor.rcWork;
    const int limit = scale(640);
    const SIZE size = layout(bounded ? std::min(limit, static_cast<int>(work.right - work.left)) : limit);
    int x = anchor.left;
    int y = anchor.bottom + scale(4);
    if (bounded) {
        x = std::max(static_cast<int>(work.left), std::min(x, static_cast<int>(work.right - size.cx)));
        if (y + size.cy > work.bottom) {
            y = std::max(static_cast<int>(work.top), static_cast<int>(anchor.top - size.cy) - scale(4));
        }
    }
    // Keep the highlight in step with the new contents under a resting pointer.
    POINT pointer{};
    GetCursorPos(&pointer);
    hovered_ = hitAt({pointer.x - x, pointer.y - y});
    place(x, y, size.cx, size.cy);
}

void CandidateWindow::addPager(int right, int top, int size) {
    hits_.push_back({{right - 2 * size, top, right - size, top + size}, 0, NamedKey::PageUp});
    hits_.push_back({{right - size, top, right, top + size}, 0, NamedKey::PageDown});
}

int CandidateWindow::itemWidth(const std::wstring &text) {
    if (ColorText::wanted(text) && colorText_.prepare(font_)) {
        if (const auto size = colorText_.measure(text); size.cx) return size.cx;
    }
    return measure(font_, text).cx;
}

void CandidateWindow::drawItem(HDC dc, COLORREF color, const std::wstring &text, const RECT &rect, bool centered) {
    if (ColorText::wanted(text) && colorText_.prepare(font_) && colorText_.draw(dc, rect, color, text, centered)) {
        return;
    }
    draw(dc, font_, color, text, rect, kSingleLine | DT_END_ELLIPSIS | (centered ? DT_CENTER : 0u));
}

SIZE CandidateWindow::layout(int maxWidth) {
    const int pad = scale(6);
    const int inset = scale(8);
    const int line = measure(font_, L"國").cy + scale(8);
    const int button = measure(small_, L"國").cy + scale(8);
    const std::wstring caption = page_.picker ? page_.hint
        : L"第 " + std::to_wstring(page_.page + 1) + L"/" + std::to_wstring(page_.pages) + L" 頁";
    const int captionWidth = measure(small_, caption).cx + 2 * inset;
    const bool paged = page_.pages > 1;
    int width = captionWidth + (paged ? 2 * button : 0);
    hits_.clear();

    if (page_.picker) {
        // Symbols flow in lines above the search text.
        labelWidth_ = 0;
        int x = pad;
        int y = pad;
        for (size_t i = 0; i < page_.items.size(); ++i) {
            const int cell = std::min(maxWidth - 2 * pad,
                                      std::max<int>(line, itemWidth(page_.items[i]) + 2 * inset));
            if (x > pad && x + cell > maxWidth - pad) {
                x = pad;
                y += line;
            }
            hits_.push_back({{x, y, x + cell, y + line}, static_cast<uint32_t>('1' + i), NamedKey::None});
            x += cell;
            width = std::max(width, x - pad);
        }
        if (!hits_.empty()) y += line;
        caption_ = {pad, y, pad + width, y + button};
        if (paged) addPager(pad + width, y, button);
        return {width + 2 * pad, y + button + pad};
    }

    labelWidth_ = measure(small_, L"9").cx + inset;
    for (const auto &item : page_.items) {
        width = std::max<int>(width, inset + labelWidth_ + itemWidth(item) + inset);
    }
    width = std::min(width, maxWidth - 2 * pad);
    caption_ = {pad, pad, pad + width, pad + button};
    int y = pad + button;
    for (size_t i = 0; i < page_.items.size(); ++i, y += line) {
        hits_.push_back({{pad, y, pad + width, y + line}, static_cast<uint32_t>('1' + i), NamedKey::None});
    }
    if (paged) addPager(pad + width, pad, button);
    return {width + 2 * pad, y + pad};
}

int CandidateWindow::hitAt(POINT point) const {
    const auto hit = std::find_if(hits_.begin(), hits_.end(),
                                  [&](const Hit &item) { return PtInRect(&item.rect, point) != FALSE; });
    return hit == hits_.end() ? -1 : static_cast<int>(hit - hits_.begin());
}

void CandidateWindow::hover(POINT point) {
    const int hit = hitAt(point);
    if (hit == hovered_) return;
    hovered_ = hit;
    InvalidateRect(window_, nullptr, FALSE);
}

void CandidateWindow::click(POINT point) {
    const int index = hitAt(point);
    if (index < 0) return;
    const auto [rect, ch, named] = hits_[static_cast<size_t>(index)];
    select_(ch, named);
}

void CandidateWindow::paint(HDC dc, const Colors &colors) {
    RECT caption = caption_;
    caption.left += scale(8);
    draw(dc, small_, colors.dim,
         page_.picker ? page_.hint
                      : L"第 " + std::to_wstring(page_.page + 1) + L"/" + std::to_wstring(page_.pages) + L" 頁",
         caption, kSingleLine);
    for (size_t i = 0; i < hits_.size(); ++i) {
        const auto &hit = hits_[i];
        const bool item = i < page_.items.size();
        const bool selected = item && i == page_.selected;
        if (selected || static_cast<int>(i) == hovered_) {
            fillRound(dc, hit.rect, selected ? colors.selection : colors.hover, scale(8));
        }
        const auto color = selected ? colors.accent : colors.text;
        if (!item) {
            draw(dc, font_, colors.dim, hit.named == NamedKey::PageUp ? L"‹" : L"›", hit.rect,
                 kSingleLine | DT_CENTER);
        } else if (page_.picker) {
            drawItem(dc, color, page_.items[i], hit.rect, true);
        } else {
            RECT text = hit.rect;
            text.left += scale(8);
            draw(dc, small_, selected ? colors.accent : colors.dim, std::to_wstring(i + 1), text, kSingleLine);
            text.left += labelWidth_;
            drawItem(dc, color, page_.items[i], text, false);
        }
    }
}

void NoticeWindow::show(const std::wstring &text) {
    MONITORINFO monitor{};
    monitor.cbSize = sizeof(monitor);
    const HWND foreground = GetForegroundWindow();
    if (text.empty() || !GetMonitorInfoW(MonitorFromWindow(foreground, MONITOR_DEFAULTTOPRIMARY), &monitor) ||
        !open(nullptr, foreground ? GetDpiForWindow(foreground) : 96, WS_EX_TOPMOST)) {
        return;
    }
    text_ = text;
    const int pad = scale(14);
    const int title = measure(small_, kName).cy + scale(4);
    RECT body{0, 0, scale(320), 0};
    if (HDC dc = GetDC(window_)) {
        const auto old = SelectObject(dc, small_);
        DrawTextW(dc, text_.c_str(), static_cast<int>(text_.size()), &body, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
        if (old) SelectObject(dc, old);
        ReleaseDC(window_, dc);
    }
    const int width = scale(320) + 2 * pad;
    const int height = title + body.bottom + 2 * pad;
    const RECT &work = monitor.rcWork;
    SetTimer(window_, kTimer, kNoticeMs, nullptr);
    place(work.right - width - scale(16), work.bottom - height - scale(16), width, height);
}

void NoticeWindow::paint(HDC dc, const Colors &colors) {
    RECT rect{};
    GetClientRect(window_, &rect);
    const int pad = scale(14);
    InflateRect(&rect, -pad, -pad);
    draw(dc, small_, colors.accent, kName, rect, DT_SINGLELINE | DT_NOPREFIX);
    rect.top += measure(small_, kName).cy + scale(4);
    draw(dc, small_, colors.text, text_, rect, DT_WORDBREAK | DT_NOPREFIX);
}
