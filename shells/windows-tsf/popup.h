#pragma once

#include "color_text.h"
#include "frontend.h"
#include "tsf.h"

#include <functional>
#include <string>
#include <utility>
#include <vector>

// The window of a view, or the focused one for controls that have no window of their own.
HWND viewWindow(ITfContextView *view);

// Finds the caret on screen, falling back to the system caret of older controls.
// `partial` accepts a caret that the edge of the view cuts off.
bool caretRect(ITfContextView *view, TfEditCookie cookie, ITfRange *caret, HWND owner, RECT *rect,
               bool partial = false);

// A window that never takes the focus from the application.
class Popup {
public:
    Popup() = default;
    Popup(const Popup &) = delete;
    Popup &operator=(const Popup &) = delete;
    virtual ~Popup() { clear(); }

    void clear();
    bool visible() const { return window_ != nullptr; }

protected:
    struct Colors {
        COLORREF surface, border, text, dim, accent, selection, hover;
    };

    bool open(HWND owner, UINT dpi, DWORD extraStyle);
    void place(int x, int y, int width, int height);
    int scale(int pixels) const { return MulDiv(pixels, static_cast<int>(dpi_), 96); }
    SIZE measure(HFONT font, const std::wstring &text) const;
    void draw(HDC dc, HFONT font, COLORREF color, const std::wstring &text, RECT rect, UINT format) const;

    virtual void paint(HDC dc, const Colors &colors) = 0;
    virtual void hover(POINT) {}
    // The handlers may close or even destroy the popup.
    virtual void click(POINT) {}
    virtual void timer() {}

    HWND window_ = nullptr;
    HWND owner_ = nullptr;
    HFONT font_ = nullptr;
    HFONT small_ = nullptr;
    UINT dpi_ = 0;

private:
    static LRESULT CALLBACK dispatch(HWND window, UINT message, WPARAM wparam, LPARAM lparam,
                                     UINT_PTR, DWORD_PTR data);
    void paintWindow();
    static Colors colors();
    bool rounded_ = false;
};

struct CandidatePage {
    std::vector<std::wstring> items;
    std::size_t selected = 0;
    std::size_t page = 0;
    std::size_t pages = 0;
    bool picker = false;
    std::wstring hint;

    bool empty() const { return items.empty() && !picker; }
};

class CandidateWindow final : public Popup {
public:
    using Select = std::function<void(uint32_t ch, NamedKey named)>;

    // Clicks arrive as the key that has the same effect.
    explicit CandidateWindow(Select select) : select_(std::move(select)) {}
    void show(ITfContext *context, TfEditCookie cookie, ITfRange *caret, CandidatePage page);

private:
    struct Hit {
        RECT rect;
        uint32_t ch;
        NamedKey named;
    };

    SIZE layout(int maxWidth);
    int itemWidth(const std::wstring &text);
    void drawItem(HDC dc, COLORREF color, const std::wstring &text, const RECT &rect, bool centered);
    void addPager(int right, int top, int size);
    int hitAt(POINT point) const;
    void paint(HDC dc, const Colors &colors) override;
    void hover(POINT point) override;
    void click(POINT point) override;

    Select select_;
    CandidatePage page_;
    ColorText colorText_;
    std::vector<Hit> hits_; // The items, then the previous and next page buttons.
    RECT caption_{};
    int labelWidth_ = 0;
    int hovered_ = -1;
};

// Shows messages from the input method in the corner of the screen.
class NoticeWindow final : public Popup {
public:
    void show(const std::wstring &text);

private:
    void paint(HDC dc, const Colors &colors) override;
    void click(POINT) override { clear(); }
    void timer() override { clear(); }

    std::wstring text_;
};
