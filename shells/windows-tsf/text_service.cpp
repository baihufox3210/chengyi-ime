#include "candidate_ui.h"
#include "display_attributes.h"
#include "frontend.h"
#include "popup.h"
#include "tsf.h"

#include <initguid.h>
#include <inputscope.h>
#include <commctrl.h>

#include <algorithm>
#include <iterator>
#include <memory>
#include <new>
#include <string>
#include <string_view>
#include <utility>

namespace {

struct Key {
    uint32_t ch = 0;
    NamedKey named = NamedKey::None;
    uint32_t mods = 0;

    bool hasInput() const { return ch || named != NamedKey::None; }
};

NamedKey mapNamedKey(WPARAM vk) {
    switch (vk) {
    case VK_BACK: return NamedKey::Backspace;
    case VK_RETURN: return NamedKey::Enter;
    case VK_ESCAPE: return NamedKey::Escape;
    case VK_TAB: return NamedKey::Tab;
    case VK_LEFT: return NamedKey::Left;
    case VK_RIGHT: return NamedKey::Right;
    case VK_UP: return NamedKey::Up;
    case VK_DOWN: return NamedKey::Down;
    case VK_DELETE: return NamedKey::Delete;
    case VK_HOME: return NamedKey::Home;
    case VK_END: return NamedKey::End;
    case VK_PRIOR: return NamedKey::PageUp;
    case VK_NEXT: return NamedKey::PageDown;
    default: return NamedKey::None;
    }
}

// With Num Lock off the keypad sends the navigation keys above instead.
bool keypadCharacter(WPARAM vk) { return vk >= VK_NUMPAD0 && vk <= VK_DIVIDE; }

wchar_t ctrlPunctuation(WPARAM vk, bool shift) {
    switch (vk) {
    case VK_OEM_COMMA: return shift ? L'<' : L',';
    case VK_OEM_PERIOD: return shift ? L'>' : L'.';
    case VK_OEM_1: return shift ? L':' : L';';
    case VK_OEM_2: return shift ? L'?' : L'/';
    case VK_OEM_3: return shift ? L'~' : 0;
    case VK_OEM_4: return shift ? L'{' : L'[';
    case VK_OEM_6: return shift ? L'}' : L']';
    case VK_OEM_7: return shift ? 0 : L'\'';
    case '1': return shift ? L'!' : 0;
    case '9': return shift ? L'(' : 0;
    case '0': return shift ? L')' : 0;
    default: return 0;
    }
}

Key translateKey(WPARAM vk, LPARAM data) {
    Key key;
    key.named = mapNamedKey(vk);
    BYTE state[256]{};
    if (!GetKeyboardState(state)) return {};
    if (state[VK_SHIFT] & 0x80) key.mods |= Shift;
    if (state[VK_CONTROL] & 0x80) key.mods |= Ctrl;
    if (state[VK_MENU] & 0x80) key.mods |= Alt;
    if ((state[VK_LWIN] | state[VK_RWIN]) & 0x80) key.mods |= Super;
    if (key.mods == (Ctrl | Alt) && !(state[VK_RMENU] & 0x80) && vk >= 'A' && vk <= 'Z') {
        // Symbol palettes. AltGr also reports Ctrl+Alt, but holds the right Alt key.
        key.ch = static_cast<uint32_t>(vk - 'A' + 'a');
        return key;
    }
    if (keypadCharacter(vk)) key.mods |= Keypad;
    if (key.named != NamedKey::None || key.mods & (Alt | Super) || vk == VK_PACKET || vk >= 256) return key;

    // Windows already distinguishes keypad digits from navigation keys.
    // ToUnicodeEx may see a different Num Lock state during TSF callbacks.
    if (vk >= VK_NUMPAD0 && vk <= VK_NUMPAD9) {
        key.ch = static_cast<uint32_t>('0' + vk - VK_NUMPAD0);
        return key;
    }
    if ((key.mods & Ctrl) && vk >= 'A' && vk <= 'Z') {
        key.ch = static_cast<uint32_t>(vk);
        return key;
    }

    // Translate Ctrl punctuation as the printable key, preserving Ctrl in the event.
    state[VK_CONTROL] = state[VK_LCONTROL] = state[VK_RCONTROL] = 0;
    wchar_t text[8]{};
    const auto scan = (static_cast<UINT>(data) >> 16) & 0xff;
    // Bit 2 makes the translation leave the keyboard's dead-key state alone.
    if (ToUnicodeEx(static_cast<UINT>(vk), scan, state, text, 8, 4, GetKeyboardLayout(0)) == 1 &&
        text[0] >= L' ' && text[0] != 0x7f) {
        key.ch = text[0];
    }
    if ((key.mods & Ctrl) && (key.ch == 0 || key.ch > 0x7e)) {
        key.ch = ctrlPunctuation(vk, (key.mods & Shift) != 0);
    }
    return key;
}

bool compartmentOn(IUnknown *object, REFGUID guid) {
    ComPtr<ITfCompartmentMgr> compartments;
    ComPtr<ITfCompartment> compartment;
    if (FAILED(object->QueryInterface(IID_PPV_ARGS(compartments.GetAddressOf()))) ||
        FAILED(compartments->GetCompartment(guid, compartment.GetAddressOf()))) {
        return false;
    }
    VARIANT value{};
    const bool on = SUCCEEDED(compartment->GetValue(&value)) && value.vt == VT_I4 && value.lVal != 0;
    VariantClear(&value);
    return on;
}

// Legacy (IMM32) apps only route keys to a TIP whose keyboard is marked open.
void openKeyboard(ITfThreadMgr *manager, TfClientId client) {
    ComPtr<ITfCompartmentMgr> compartments;
    ComPtr<ITfCompartment> open;
    if (compartmentOn(manager, GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) ||
        FAILED(manager->QueryInterface(IID_PPV_ARGS(compartments.GetAddressOf()))) ||
        FAILED(compartments->GetCompartment(GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, open.GetAddressOf()))) {
        return;
    }
    VARIANT value{};
    value.vt = VT_I4;
    value.lVal = TRUE;
    open->SetValue(client, &value);
}

bool passwordScope(ITfContext *context, TfEditCookie cookie) {
    TF_SELECTION selection{};
    ULONG count = 0;
    if (FAILED(context->GetSelection(cookie, TF_DEFAULT_SELECTION, 1, &selection, &count)) ||
        count == 0) {
        return true;
    }
    ComPtr<ITfRange> range;
    range.Attach(selection.range);
    ComPtr<ITfReadOnlyProperty> property;
    if (FAILED(context->GetAppProperty(GUID_PROP_INPUTSCOPE, property.GetAddressOf())) || !property) {
        return false;
    }

    VARIANT value{};
    ComPtr<ITfInputScope> scope;
    if (SUCCEEDED(property->GetValue(cookie, range.Get(), &value)) && value.vt == VT_UNKNOWN &&
        value.punkVal) {
        value.punkVal->QueryInterface(IID_PPV_ARGS(scope.GetAddressOf()));
    }
    VariantClear(&value);
    InputScope *scopes = nullptr;
    UINT size = 0;
    if (!scope || FAILED(scope->GetInputScopes(&scopes, &size))) return false;
    bool password = false;
    for (UINT i = 0; i < size; ++i) {
        switch (scopes[i]) {
        case IS_PASSWORD:
        case IS_NUMERIC_PASSWORD:
        case IS_NUMERIC_PIN:
        case IS_ALPHANUMERIC_PIN:
        case IS_ALPHANUMERIC_PIN_SET:
        case IS_PRIVATE:
            password = true;
            break;
        default:
            break;
        }
    }
    CoTaskMemFree(scopes);
    return password;
}

template <typename Callback>
class EditSession final : public ITfEditSession, private ModuleObject {
public:
    explicit EditSession(Callback callback) : callback_(std::move(callback)) {}

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (iid != IID_IUnknown && iid != IID_ITfEditSession) return E_NOINTERFACE;
        *out = static_cast<ITfEditSession *>(this);
        AddRef();
        return S_OK;
    }

    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs_; }
    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG refs = --refs_;
        if (!refs) delete this;
        return refs;
    }

    HRESULT STDMETHODCALLTYPE DoEditSession(TfEditCookie cookie) override {
        try {
            return callback_(cookie);
        } catch (const std::bad_alloc &) {
            return E_OUTOFMEMORY;
        } catch (...) {
            return E_FAIL;
        }
    }

private:
    std::atomic<ULONG> refs_{1};
    Callback callback_;
};

template <typename Callback>
HRESULT requestEdit(ITfContext *context, TfClientId client, DWORD flags, Callback callback) {
    ComPtr<ITfEditSession> edit;
    edit.Attach(new (std::nothrow) EditSession<Callback>(std::move(callback)));
    if (!edit) return E_OUTOFMEMORY;
    HRESULT result = E_FAIL;
    const HRESULT request = context->RequestEditSession(client, edit.Get(), flags, &result);
    return FAILED(request) ? request : result;
}

std::wstring wide(Text text) {
    if (text.len == 0) return {};
    return std::wstring(text.data, text.data + text.len);
}

CandidatePage candidatePage(const std::vector<std::wstring> &items, const UpdateView &update) {
    const auto pageSize = std::max<size_t>(update.pageSize, 1);
    const auto start = std::min(update.selected / pageSize * pageSize, items.size());
    const auto end = std::min(start + pageSize, items.size());
    CandidatePage page;
    page.items.assign(items.begin() + static_cast<std::ptrdiff_t>(start),
                      items.begin() + static_cast<std::ptrdiff_t>(end));
    page.selected = update.selected - start;
    page.page = start / pageSize;
    page.pages = (items.size() + pageSize - 1) / pageSize;
    page.picker = update.picker;
    page.hint = wide(update.hint);
    return page;
}

class GhostText {
public:
    ~GhostText() { clear(); }

    void clear() {
        if (window_) DestroyWindow(window_);
        window_ = nullptr;
        owner_ = nullptr;
        if (font_) DeleteObject(font_);
        font_ = nullptr;
        lineHeight_ = 0;
        text_.clear();
    }

    void hide() {
        if (window_) ShowWindow(window_, SW_HIDE);
    }

    void show(ITfContextView *view, TfEditCookie cookie, ITfRange *caret, const std::wstring &text) {
        const HWND owner = viewWindow(view);
        RECT anchor{};
        RECT viewport{};
        if (!owner ||
            GetAncestor(owner, GA_ROOT) != GetForegroundWindow() ||
            !caretRect(view, cookie, caret, owner, &anchor) ||
            FAILED(view->GetScreenExt(&viewport))) {
            hide();
            return;
        }

        const LONG height = anchor.bottom - anchor.top;
        const LONG x = anchor.right;
        if (height <= 0 || anchor.right - anchor.left > height || x < viewport.left || x >= viewport.right ||
            anchor.top < viewport.top || anchor.bottom > viewport.bottom) {
            hide();
            return;
        }

        if (owner_ != owner) clear();
        if (!window_) {
            window_ = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_LAYERED,
                                      L"STATIC", nullptr, WS_POPUP, 0, 0, 0, 0, owner, nullptr, module, nullptr);
            if (!window_ || !SetWindowSubclass(window_, paint, 1, reinterpret_cast<DWORD_PTR>(this)) ||
                !SetLayeredWindowAttributes(window_, transparent_, 0, LWA_COLORKEY)) {
                clear();
                return;
            }
            owner_ = owner;
        }

        if (lineHeight_ != height) {
            LOGFONTW font{};
            GetObjectW(GetStockObject(DEFAULT_GUI_FONT), sizeof(font), &font);
            font.lfHeight = -std::max(1, MulDiv(height, 4, 5));
            font.lfQuality = NONANTIALIASED_QUALITY;
            if (font_) DeleteObject(font_);
            font_ = CreateFontIndirectW(&font);
            lineHeight_ = height;
        }

        HDC dc = GetDC(window_);
        if (!dc) {
            hide();
            return;
        }
        const auto oldFont = font_ ? SelectObject(dc, font_) : nullptr;
        SIZE size{};
        GetTextExtentPoint32W(dc, text.data(), static_cast<int>(text.size()), &size);
        if (oldFont) SelectObject(dc, oldFont);
        ReleaseDC(window_, dc);

        MONITORINFO monitor{};
        monitor.cbSize = sizeof(monitor);
        LONG right = viewport.right;
        if (GetMonitorInfoW(MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST), &monitor)) {
            right = std::min(right, monitor.rcMonitor.right);
        }
        const LONG width = std::min(size.cx, right - x);
        if (width <= 0) {
            hide();
            return;
        }
        text_ = text;
        SetWindowPos(window_, HWND_TOP, x, anchor.top, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        InvalidateRect(window_, nullptr, FALSE);
    }

private:
    static LRESULT CALLBACK paint(HWND window, UINT message, WPARAM wparam, LPARAM lparam,
                                  UINT_PTR, DWORD_PTR data) {
        auto &ghost = *reinterpret_cast<GhostText *>(data);
        if (message == WM_NCDESTROY) {
            ghost.window_ = nullptr;
            ghost.owner_ = nullptr;
        }
        if (message == WM_ERASEBKGND) return 1;
        if (message != WM_PAINT) return DefSubclassProc(window, message, wparam, lparam);
        PAINTSTRUCT paint{};
        HDC dc = BeginPaint(window, &paint);
        RECT rect{};
        GetClientRect(window, &rect);
        SetDCBrushColor(dc, transparent_);
        FillRect(dc, &rect, static_cast<HBRUSH>(GetStockObject(DC_BRUSH)));
        const auto oldFont = ghost.font_ ? SelectObject(dc, ghost.font_) : nullptr;
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, GetSysColor(COLOR_GRAYTEXT));
        DrawTextW(dc, ghost.text_.data(), static_cast<int>(ghost.text_.size()), &rect,
                  DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
        if (oldFont) SelectObject(dc, oldFont);
        EndPaint(window, &paint);
        return 0;
    }

    static constexpr COLORREF transparent_ = RGB(255, 0, 255);
    HWND window_ = nullptr;
    HWND owner_ = nullptr;
    HFONT font_ = nullptr;
    LONG lineHeight_ = 0;
    std::wstring text_;
};

#ifndef CHENGYI_IDLE_MS
#define CHENGYI_IDLE_MS 30'000
#endif

bool threadHasFocus() {
    GUITHREADINFO info{};
    info.cbSize = sizeof(info);
    HWND window = GetGUIThreadInfo(0, &info) ? info.hwndFocus : nullptr;
    if (!window) window = GetForegroundWindow();
    return window && GetWindowThreadProcessId(window, nullptr) == GetCurrentThreadId();
}

class TextService final : public ITfTextInputProcessorEx, public ITfKeyEventSink,
                          public ITfThreadMgrEventSink, public ITfCompositionSink,
                          public ITfTextEditSink, public ITfTextLayoutSink,
                          public ITfDisplayAttributeProvider, private ModuleObject {
public:
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (iid == IID_IUnknown || iid == IID_ITfTextInputProcessor ||
            iid == IID_ITfTextInputProcessorEx) {
            *out = static_cast<ITfTextInputProcessorEx *>(this);
        } else if (iid == IID_ITfKeyEventSink) {
            *out = static_cast<ITfKeyEventSink *>(this);
        } else if (iid == IID_ITfThreadMgrEventSink) {
            *out = static_cast<ITfThreadMgrEventSink *>(this);
        } else if (iid == IID_ITfCompositionSink) {
            *out = static_cast<ITfCompositionSink *>(this);
        } else if (iid == IID_ITfTextEditSink) {
            *out = static_cast<ITfTextEditSink *>(this);
        } else if (iid == kTextLayoutSink) {
            *out = static_cast<ITfTextLayoutSink *>(this);
        } else if (iid == kDisplayAttributeProvider) {
            *out = static_cast<ITfDisplayAttributeProvider *>(this);
        } else {
            return E_NOINTERFACE;
        }
        AddRef();
        return S_OK;
    }

    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs_; }
    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG refs = --refs_;
        if (!refs) delete this;
        return refs;
    }

    HRESULT STDMETHODCALLTYPE Activate(ITfThreadMgr *manager, TfClientId client) override {
        return ActivateEx(manager, client, 0);
    }

    HRESULT STDMETHODCALLTYPE ActivateEx(ITfThreadMgr *manager, TfClientId client, DWORD flags) override {
        if (flags & TF_TMF_SECUREMODE) {
            return S_OK;
        }
        if (!manager || manager_) return E_UNEXPECTED;
        try {
            wchar_t path[32768];
            const DWORD len = GetModuleFileNameW(module, path, static_cast<DWORD>(std::size(path)));
            if (!len || len == std::size(path)) return E_FAIL;
            const std::wstring_view fullPath(path, len);
            const auto slash = fullPath.find_last_of(L"\\/");
            if (slash == std::wstring_view::npos) return E_FAIL;
            const std::u16string dir(path, path + slash + 1);
            frontend_.reset(chengyi_tsf_new(dir.data(), dir.size()));
            if (!frontend_) return E_FAIL;
        } catch (const std::bad_alloc &) {
            return E_OUTOFMEMORY;
        }

        manager_ = manager;
        uiLess_ = (flags & TF_TMF_UIELEMENTENABLEDONLY) != 0;
        useDaemon_ = !uiLess_ && (flags & TF_TMF_IMMERSIVEMODE) == 0;
        candidateUi_.setManager(manager);
        attributes_.activate();
        client_ = client;
        ComPtr<ITfSource> source;
        auto hr = manager_.As(&source);
        if (SUCCEEDED(hr)) {
            hr = source->AdviseSink(IID_ITfThreadMgrEventSink,
                                    static_cast<ITfThreadMgrEventSink *>(this), &threadSink_);
        }
        ComPtr<ITfKeystrokeMgr> keys;
        if (SUCCEEDED(hr)) hr = manager_.As(&keys);
        if (SUCCEEDED(hr)) {
            hr = keys->AdviseKeyEventSink(client_, static_cast<ITfKeyEventSink *>(this), TRUE);
            keySink_ = SUCCEEDED(hr);
        }
        if (SUCCEEDED(hr)) openKeyboard(manager, client_);
        if (FAILED(hr)) Deactivate();
        return hr;
    }

    HRESULT STDMETHODCALLTYPE Deactivate() override {
        detachContext();
        if (manager_) {
            ComPtr<ITfKeystrokeMgr> keys;
            if (keySink_ && SUCCEEDED(manager_.As(&keys))) keys->UnadviseKeyEventSink(client_);
            ComPtr<ITfSource> source;
            if (threadSink_ != TF_INVALID_COOKIE && SUCCEEDED(manager_.As(&source))) {
                source->UnadviseSink(threadSink_);
            }
        }
        keySink_ = false;
        threadSink_ = TF_INVALID_COOKIE;
        candidateUi_.setManager(nullptr);
        notice_.clear();
        manager_.Reset();
        client_ = 0;
        frontend_.reset();
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnSetFocus(BOOL focused) override {
        if (!focused) detachContext();
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnSetFocus(ITfDocumentMgr *, ITfDocumentMgr *) override {
        detachContext();
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnInitDocumentMgr(ITfDocumentMgr *) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE OnUninitDocumentMgr(ITfDocumentMgr *) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE OnPushContext(ITfContext *) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE OnPopContext(ITfContext *context) override {
        if (context == context_.Get()) detachContext();
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnTestKeyDown(ITfContext *context, WPARAM vk, LPARAM data,
                                            BOOL *eaten) override {
        if (!eaten) return E_POINTER;
        *eaten = FALSE;
        if (!canUse(context)) return S_OK;
        attachContext(context);
        const auto key = translateKey(vk, data);
        *eaten = wantsKey(key);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnKeyDown(ITfContext *context, WPARAM vk, LPARAM data,
                                        BOOL *eaten) override {
        if (!eaten) return E_POINTER;
        *eaten = FALSE;
        if (!canUse(context)) return S_OK;
        attachContext(context);
        const auto key = translateKey(vk, data);
        if (!wantsKey(key)) return S_OK;

        const auto hr = requestEdit(context, client_, TF_ES_SYNC | TF_ES_READWRITE,
                                    [this, context, key, eaten](TfEditCookie cookie) {
                                        return editKey(context, cookie, key, eaten);
                                    });
        if (FAILED(hr)) detachContext();
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnTestKeyUp(ITfContext *, WPARAM, LPARAM, BOOL *eaten) override {
        if (!eaten) return E_POINTER;
        *eaten = FALSE;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnKeyUp(ITfContext *context, WPARAM vk, LPARAM data,
                                      BOOL *eaten) override {
        return OnTestKeyUp(context, vk, data, eaten);
    }

    HRESULT STDMETHODCALLTYPE OnPreservedKey(ITfContext *, REFGUID, BOOL *eaten) override {
        if (!eaten) return E_POINTER;
        *eaten = FALSE;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnCompositionTerminated(TfEditCookie, ITfComposition *composition) override {
        if (composition == composition_.Get()) {
            composition_.Reset();
            stopPolling();
            backendFocused_ = false;
            closeCandidates();
            clearGhost();
            if (frontend_) chengyi_tsf_reset(frontend_.get());
        }
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnEndEdit(ITfContext *context, TfEditCookie cookie,
                                        ITfEditRecord *record) override {
        if (editing_ || (!composition_ && !ghostCaret_) || context != context_.Get()) return S_OK;
        BOOL changed = FALSE;
        if (FAILED(record->GetSelectionStatus(&changed)) || !changed) return S_OK;

        TF_SELECTION selection{};
        ULONG count = 0;
        if (FAILED(context->GetSelection(cookie, TF_DEFAULT_SELECTION, 1, &selection, &count)) ||
            count == 0) {
            return S_OK;
        }
        ComPtr<ITfRange> caret;
        caret.Attach(selection.range);
        LONG first = 0;
        LONG last = 0;
        if (ghostCaret_ && SUCCEEDED(caret->CompareStart(cookie, ghostCaret_.Get(), TF_ANCHOR_START, &first)) &&
            SUCCEEDED(caret->CompareEnd(cookie, ghostCaret_.Get(), TF_ANCHOR_END, &last)) && (first || last)) {
            if (!composition_) {
                finishContext();
                return S_OK;
            }
            ghost_.hide();
        }
        ComPtr<ITfRange> range;
        if (composition_ && SUCCEEDED(composition_->GetRange(range.GetAddressOf())) &&
            SUCCEEDED(caret->CompareStart(cookie, range.Get(), TF_ANCHOR_START, &first)) &&
            SUCCEEDED(caret->CompareEnd(cookie, range.Get(), TF_ANCHOR_END, &last)) &&
            (first < 0 || last > 0)) {
            finishContext();
        }
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnLayoutChange(ITfContext *context, TfLayoutCode code, ITfContextView *) override {
        if ((!ghostCaret_ && page_.empty()) || context != context_.Get()) return S_OK;
        if (code == TF_LC_DESTROY) {
            ghost_.hide();
            candidates_.clear();
            return S_OK;
        }
        ComPtr<ITfTextInputProcessorEx> keepAlive(this);
        const auto current = context_;
        requestEdit(context, client_, TF_ES_ASYNCDONTCARE | TF_ES_READ,
                    [this, keepAlive, current](TfEditCookie cookie) {
                        if (current.Get() == context_.Get()) {
                            positionCandidates(current.Get(), cookie);
                            positionGhost(current.Get(), cookie);
                        }
                        return S_OK;
                    });
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE EnumDisplayAttributeInfo(IEnumTfDisplayAttributeInfo **out) override {
        return DisplayAttributes::enumerate(out);
    }

    HRESULT STDMETHODCALLTYPE GetDisplayAttributeInfo(REFGUID guid, ITfDisplayAttributeInfo **out) override {
        return DisplayAttributes::find(guid, out);
    }

private:
    bool wantsKey(const Key &key) const {
        if (chengyi_tsf_test_key(frontend_.get(), key.ch, static_cast<uint32_t>(key.named), key.mods)) return true;
        // TSF calls OnKeyDown after a positive test. The engine may commit or dismiss a
        // suggestion there and still let the original keystroke reach the application.
        return key.hasInput() && (ghostCaret_ || (composition_ && (key.mods & (Ctrl | Alt | Super))));
    }

    bool canUse(ITfContext *context) const {
        return frontend_ && context &&
               !compartmentOn(context, GUID_COMPARTMENT_KEYBOARD_DISABLED) &&
               !compartmentOn(context, GUID_COMPARTMENT_EMPTYCONTEXT);
    }

    void attachContext(ITfContext *context) {
        if (context == context_.Get()) return;
        detachContext();
        context_ = context;
        ComPtr<ITfSource> source;
        if (SUCCEEDED(context_.As(&source))) {
            source->AdviseSink(IID_ITfTextEditSink, static_cast<ITfTextEditSink *>(this), &editSink_);
            if (!uiLess_) {
                source->AdviseSink(kTextLayoutSink, static_cast<ITfTextLayoutSink *>(this), &layoutSink_);
            }
        }
    }

    void finishContext() {
        stopPolling();
        backendFocused_ = false;
        closeCandidates();
        clearGhost();
        if (frontend_) chengyi_tsf_reset(frontend_.get());
        if (auto composition = std::move(composition_)) {
            requestEdit(context_.Get(), client_, TF_ES_ASYNC | TF_ES_READWRITE,
                        [context = context_, composition = std::move(composition)](TfEditCookie cookie) {
                            return endComposition(context.Get(), cookie, composition.Get());
                        });
        }
    }

    void detachContext() {
        finishContext();
        ComPtr<ITfSource> source;
        if (context_ && SUCCEEDED(context_.As(&source))) {
            if (editSink_ != TF_INVALID_COOKIE) source->UnadviseSink(editSink_);
            if (layoutSink_ != TF_INVALID_COOKIE) source->UnadviseSink(layoutSink_);
        }
        editSink_ = TF_INVALID_COOKIE;
        layoutSink_ = TF_INVALID_COOKIE;
        context_.Reset();
    }

    static HRESULT endComposition(ITfContext *context, TfEditCookie cookie, ITfComposition *composition) {
        ComPtr<ITfRange> range;
        if (SUCCEEDED(composition->GetRange(range.GetAddressOf()))) {
            DisplayAttributes::clear(context, cookie, range.Get());
        }
        return composition->EndComposition(cookie);
    }

    void closeCandidates() {
        ++pageGeneration_;
        page_ = {};
        candidates_.clear();
        candidateUi_.clear();
    }

    // Some programs lay out new text after the edit, and it can move without one.
    void positionCandidates(ITfContext *context, TfEditCookie cookie) {
        if (page_.empty()) return;
        TF_SELECTION selection{};
        ULONG count = 0;
        if (FAILED(context->GetSelection(cookie, TF_DEFAULT_SELECTION, 1, &selection, &count)) || !count || !selection.range) {
            candidates_.clear();
            return;
        }
        ComPtr<ITfRange> caret;
        caret.Attach(selection.range);
        candidates_.show(context, cookie, caret.Get(), page_);
    }

    void clearGhost() {
        ghostCaret_.Reset();
        ghostText_.clear();
        ghost_.clear();
    }

    void positionGhost(ITfContext *context, TfEditCookie cookie) {
        if (!ghostCaret_ || ghostText_.empty()) {
            ghost_.hide();
            return;
        }
        TF_SELECTION selection{};
        ULONG count = 0;
        if (FAILED(context->GetSelection(cookie, TF_DEFAULT_SELECTION, 1, &selection, &count)) || !count) {
            ghost_.hide();
            return;
        }
        ComPtr<ITfRange> caret;
        caret.Attach(selection.range);
        LONG first = 0;
        LONG last = 0;
        ComPtr<ITfContextView> view;
        if (FAILED(caret->CompareStart(cookie, ghostCaret_.Get(), TF_ANCHOR_START, &first)) || first ||
            FAILED(caret->CompareEnd(cookie, ghostCaret_.Get(), TF_ANCHOR_END, &last)) || last ||
            FAILED(context->GetActiveView(view.GetAddressOf()))) {
            ghost_.hide();
            return;
        }
        ghost_.show(view.Get(), cookie, caret.Get(), ghostText_);
    }

    // A symbol palette has no ghost text, but closes like one when the caret moves away.
    void setGhost(ITfContext *context, TfEditCookie cookie, std::wstring text, bool picker) {
        if ((text.empty() && !picker) || uiLess_) {
            clearGhost();
            return;
        }
        TF_SELECTION selection{};
        ULONG count = 0;
        if (FAILED(context->GetSelection(cookie, TF_DEFAULT_SELECTION, 1, &selection, &count)) || !count) {
            clearGhost();
            return;
        }
        ghostCaret_.Attach(selection.range);
        if (FAILED(ghostCaret_->Collapse(cookie, TF_ANCHOR_END))) {
            clearGhost();
            return;
        }
        ghostText_ = std::move(text);
        positionGhost(context, cookie);
    }

    void focusBackend() {
        // The daemon can start or restart while the same field keeps the focus.
        const auto now = GetTickCount64();
        // Looking for it closes an open symbol palette, whose caret is kept like that of ghost text.
        const bool retry = useDaemon_ && !composition_ && !ghostCaret_ &&
                           !chengyi_tsf_has_remote(frontend_.get()) && now - focusedAt_ >= 2'000;
        if (backendFocused_ && !retry) {
            chengyi_tsf_refresh(frontend_.get());
            return;
        }
        focusedAt_ = now;
        wchar_t path[32768];
        const auto length = GetModuleFileNameW(nullptr, path, static_cast<DWORD>(std::size(path)));
        const std::wstring_view image(path, length < std::size(path) ? length : 0);
        const auto slash = image.find_last_of(L"\\/");
        const auto file = image.substr(slash == std::wstring_view::npos ? 0 : slash + 1);
        const std::u16string program(file.begin(), file.end());
        chengyi_tsf_focus(frontend_.get(), program.data(), program.size(), useDaemon_);
        backendFocused_ = true;
    }

    void syncSurrounding(ITfContext *context, TfEditCookie cookie) {
        if (!chengyi_tsf_has_remote(frontend_.get())) return;
        // Contexts emulated for IMM32 apps never hold the document's text.
        TF_STATUS status{};
        if (FAILED(context->GetStatus(&status)) || (status.dwStaticFlags & TS_SS_TRANSITORY)) return;
        TF_SELECTION selection{};
        ULONG count = 0;
        if (FAILED(context->GetSelection(cookie, TF_DEFAULT_SELECTION, 1, &selection, &count)) || !count) return;
        ComPtr<ITfRange> caret;
        caret.Attach(selection.range);
        BOOL empty = FALSE;
        if (FAILED(caret->IsEmpty(cookie, &empty))) return;
        // The protocol keeps 400 characters before the cursor and 8 after it, each up to two units.
        const auto left = textBeside(cookie, caret.Get(), TF_ANCHOR_START, 800);
        const auto right = empty ? textBeside(cookie, caret.Get(), TF_ANCHOR_END, 16) : std::u16string();
        chengyi_tsf_surrounding(frontend_.get(), left.data(), left.size(), right.data(), right.size());
    }

    static std::u16string textBeside(TfEditCookie cookie, ITfRange *caret, TfAnchor side, LONG units) {
        ComPtr<ITfRange> range;
        LONG shifted = 0;
        if (FAILED(caret->Clone(range.GetAddressOf())) || FAILED(range->Collapse(cookie, side))) return {};
        const auto hr = side == TF_ANCHOR_START ? range->ShiftStart(cookie, -units, &shifted, nullptr)
                                                : range->ShiftEnd(cookie, units, &shifted, nullptr);
        if (FAILED(hr)) return {};
        wchar_t buffer[800];
        ULONG length = 0;
        if (FAILED(range->GetText(cookie, 0, buffer, static_cast<ULONG>(std::size(buffer)), &length))) return {};
        std::u16string text(buffer, buffer + length);
        // Drop surrogate halves cut at the outer edge.
        if (side == TF_ANCHOR_START && !text.empty() && IS_LOW_SURROGATE(text.front())) text.erase(0, 1);
        if (side == TF_ANCHOR_END && !text.empty() && IS_HIGH_SURROGATE(text.back())) text.pop_back();
        return text;
    }

    static LRESULT CALLBACK pollWindow(HWND window, UINT message, WPARAM wparam, LPARAM lparam,
                                       UINT_PTR, DWORD_PTR owner) {
        if (message == WM_TIMER && wparam == 1) {
            reinterpret_cast<TextService *>(owner)->pollRemote();
            return 0;
        }
        return DefSubclassProc(window, message, wparam, lparam);
    }

    void startPolling() {
        if (!chengyi_tsf_has_remote(frontend_.get())) return;
        lastKeyAt_ = GetTickCount64();
        if (timerWindow_) {
            setPollInterval(kFastPoll);
            return;
        }
        timerWindow_ = CreateWindowExW(0, L"STATIC", nullptr, 0, 0, 0, 0, 0,
                                      HWND_MESSAGE, nullptr, module, nullptr);
        if (timerWindow_ &&
            (!SetWindowSubclass(timerWindow_, pollWindow, 1, reinterpret_cast<DWORD_PTR>(this)) ||
             !setPollInterval(kFastPoll))) {
            stopPolling();
        }
    }

    bool setPollInterval(UINT interval) {
        if (pollInterval_ == interval) return true;
        pollInterval_ = SetTimer(timerWindow_, 1, interval, nullptr) ? interval : 0;
        return pollInterval_ != 0;
    }

    void stopPolling() {
        ++pollGeneration_;
        pollPending_ = false;
        pollInterval_ = 0;
        if (timerWindow_) {
            KillTimer(timerWindow_, 1);
            DestroyWindow(timerWindow_);
            timerWindow_ = nullptr;
        }
    }

    void pollRemote() {
        // A model that is still loading can answer long after the last key.
        const auto idle = GetTickCount64() - lastKeyAt_;
        if (!frontend_ || !context_ || !chengyi_tsf_has_remote(frontend_.get())) {
            stopPolling();
            return;
        }
        const bool idleField = idle >= kIdlePoll && !composition_;
        if (idleField) {
            // The daemon serves few connections, and TSF does not promise to say when another
            // program takes the focus. The next key connects again.
            if (!threadHasFocus()) {
                finishContext();
                return;
            }
        }
        // Even an idle field can receive its first prediction after the model loads.
        const auto interval = idleField && !ghostCaret_ ? kIdlePoll
                            : idle >= 5'000 ? kSlowPoll : kFastPoll;
        if (!setPollInterval(interval)) return;
        // Take a document lock only when the daemon has sent something.
        if (pollPending_ || !chengyi_tsf_ready(frontend_.get())) return;
        pollPending_ = true;
        const auto generation = pollGeneration_;
        const auto context = context_;
        ComPtr<ITfTextInputProcessorEx> keepAlive(this);
        const auto hr = requestEdit(context.Get(), client_, TF_ES_ASYNCDONTCARE | TF_ES_READWRITE,
                                    [this, keepAlive, context, generation](TfEditCookie cookie) {
            if (generation != pollGeneration_) return S_OK;
            pollPending_ = false;
            if (passwordScope(context.Get(), cookie)) {
                finishContext();
                return S_OK;
            }
            UpdateView update{};
            if (!chengyi_tsf_poll(frontend_.get(), &update)) return S_OK;
            BOOL changed = FALSE;
            return applyUpdate(context.Get(), cookie, update, &changed);
        });
        if (FAILED(hr)) stopPolling();
    }

    void clickCandidate(uint32_t ch, NamedKey named) {
        if (!frontend_ || !context_) return;
        const Key key{ch, named, 0};
        const auto context = context_;
        ComPtr<ITfTextInputProcessorEx> keepAlive(this);
        requestEdit(context.Get(), client_, TF_ES_ASYNCDONTCARE | TF_ES_READWRITE,
                    [this, keepAlive, context, key, generation = pageGeneration_](TfEditCookie cookie) {
                        // The list may have closed in the meantime. A digit would then be typed.
                        if (generation != pageGeneration_ || context.Get() != context_.Get() || !candidates_.visible()) return S_OK;
                        BOOL eaten = FALSE;
                        return editKey(context.Get(), cookie, key, &eaten);
                    });
    }

    HRESULT editKey(ITfContext *context, TfEditCookie cookie, const Key &key, BOOL *eaten) {
        if (passwordScope(context, cookie)) {
            finishContext();
            return S_OK;
        }
        focusBackend();
        if (!composition_ && !ghostCaret_) syncSurrounding(context, cookie);
        UpdateView update{};
        const bool handled = chengyi_tsf_key(frontend_.get(), key.ch, static_cast<uint32_t>(key.named), key.mods, &update);
        BOOL changed = FALSE;
        const auto hr = applyUpdate(context, cookie, update, &changed);
        *eaten = handled && (SUCCEEDED(hr) || changed);
        if (SUCCEEDED(hr)) startPolling();
        return hr;
    }

    HRESULT applyUpdate(ITfContext *context, TfEditCookie cookie, const UpdateView &update, BOOL *changed) {
        if (update.notice.len && !uiLess_) notice_.show(wide(update.notice));
        if (!update.preedit.data && !update.commit.len) return S_OK;
        // Copy the engine views before calling TSF, whose callbacks can reset the engine.
        const auto committed = wide(update.commit);
        const auto preedit = wide(update.preedit);
        auto ghost = wide(update.ghost);
        std::vector<std::wstring> items;
        items.reserve(update.candidateCount);
        for (size_t i = 0; i < update.candidateCount; ++i) {
            items.push_back(wide(chengyi_tsf_candidate(frontend_.get(), i)));
        }
        auto page = candidatePage(items, update);
        std::vector<Segment> segments;
        segments.reserve(update.segmentCount);
        for (size_t i = 0; i < update.segmentCount; ++i) {
            segments.push_back(chengyi_tsf_segment(frontend_.get(), i));
        }
        editing_ = true;
        struct ResetEditing {
            bool &flag;
            ~ResetEditing() { flag = false; }
        } reset{editing_};

        const bool ending = !committed.empty() || (update.preedit.data && preedit.empty());
        if (ending && composition_) {
            auto hr = replaceComposition(context, cookie, committed, committed.size(), changed);
            if (FAILED(hr)) return hr;
            auto composition = std::move(composition_);
            if (composition) hr = endComposition(context, cookie, composition.Get());
            if (FAILED(hr)) {
                composition_ = std::move(composition);
                return hr;
            }
        } else if (!committed.empty()) {
            ComPtr<ITfInsertAtSelection> insert;
            auto hr = context->QueryInterface(IID_PPV_ARGS(insert.GetAddressOf()));
            if (FAILED(hr)) return hr;
            ComPtr<ITfRange> range;
            hr = insert->InsertTextAtSelection(cookie, 0, committed.c_str(),
                                               static_cast<LONG>(committed.size()), range.GetAddressOf());
            if (FAILED(hr)) return hr;
            *changed = TRUE;
            // Some text stores leave the inserted text selected or the caret in front of it.
            if (range && SUCCEEDED(range->Collapse(cookie, TF_ANCHOR_END))) {
                TF_SELECTION selection{range.Get(), {TF_AE_NONE, FALSE}};
                context->SetSelection(cookie, 1, &selection);
            }
        }

        if (!candidateUi_.present(context, std::move(items), static_cast<UINT>(update.selected),
                                  static_cast<UINT>(update.pageSize), !uiLess_)) {
            page = {};
        }
        ++pageGeneration_;
        page_ = std::move(page);
        if (preedit.empty()) {
            if (page_.empty()) candidates_.clear();
            else positionCandidates(context, cookie);
            setGhost(context, cookie, std::move(ghost), update.picker);
            return S_OK;
        }
        if (!composition_) {
            const auto hr = beginComposition(context, cookie, preedit);
            if (FAILED(hr)) return hr;
        }
        const auto hr = replaceComposition(context, cookie, preedit, update.cursor, changed, &page_, &segments);
        if (SUCCEEDED(hr)) setGhost(context, cookie, std::move(ghost), update.picker);
        return hr;
    }

    HRESULT beginComposition(ITfContext *context, TfEditCookie cookie, const std::wstring &preedit) {
        ComPtr<ITfInsertAtSelection> insert;
        auto hr = context->QueryInterface(IID_PPV_ARGS(insert.GetAddressOf()));
        if (FAILED(hr)) return hr;
        ComPtr<ITfRange> range;
        hr = insert->InsertTextAtSelection(cookie, TF_IAS_QUERYONLY, preedit.c_str(),
                                           static_cast<LONG>(preedit.size()), range.GetAddressOf());
        if (FAILED(hr)) return hr;
        ComPtr<ITfContextComposition> compositions;
        hr = context->QueryInterface(IID_PPV_ARGS(compositions.GetAddressOf()));
        if (FAILED(hr)) return hr;
        hr = compositions->StartComposition(cookie, range.Get(), this, composition_.GetAddressOf());
        return SUCCEEDED(hr) && !composition_ ? E_FAIL : hr;
    }

    HRESULT replaceComposition(ITfContext *context, TfEditCookie cookie, const std::wstring &content,
                               size_t cursor, BOOL *eaten, const CandidatePage *page = nullptr,
                               const std::vector<Segment> *segments = nullptr) {
        auto composition = composition_;
        ComPtr<ITfRange> range;
        auto hr = composition->GetRange(range.GetAddressOf());
        if (FAILED(hr)) return hr;
        hr = range->SetText(cookie, 0, content.c_str(), static_cast<LONG>(content.size()));
        if (FAILED(hr)) return hr;
        *eaten = TRUE;
        if (composition.Get() != composition_.Get()) return E_ABORT;

        // The composition range tracks the replacement. Move within that range in UTF-16 units.
        hr = composition->GetRange(range.ReleaseAndGetAddressOf());
        if (FAILED(hr)) return hr;
        if (segments) attributes_.apply(context, cookie, range.Get(), *segments);
        hr = range->Collapse(cookie, TF_ANCHOR_START);
        if (FAILED(hr)) return hr;
        LONG shifted = 0;
        hr = range->ShiftEnd(cookie, static_cast<LONG>(cursor), &shifted, nullptr);
        if (FAILED(hr)) return hr;
        hr = range->Collapse(cookie, TF_ANCHOR_END);
        if (FAILED(hr)) return hr;
        TF_SELECTION selection{range.Get(), {TF_AE_NONE, FALSE}};
        hr = context->SetSelection(cookie, 1, &selection);
        if (SUCCEEDED(hr) && page) candidates_.show(context, cookie, range.Get(), *page);
        return hr;
    }

    std::atomic<ULONG> refs_{1};
    ComPtr<ITfThreadMgr> manager_;
    ComPtr<ITfContext> context_;
    ComPtr<ITfComposition> composition_;
    ComPtr<ITfRange> ghostCaret_;
    std::unique_ptr<Frontend, decltype(&chengyi_tsf_free)> frontend_{nullptr, chengyi_tsf_free};
    CandidateWindow candidates_{[this](uint32_t ch, NamedKey named) { clickCandidate(ch, named); }};
    NoticeWindow notice_;
    DisplayAttributes attributes_;
    CandidateUi candidateUi_;
    unsigned pageGeneration_ = 0;
    CandidatePage page_; // What the candidate window shows, or will show once there is a layout.
    GhostText ghost_;
    std::wstring ghostText_;
    TfClientId client_ = 0;
    DWORD threadSink_ = TF_INVALID_COOKIE;
    DWORD editSink_ = TF_INVALID_COOKIE;
    DWORD layoutSink_ = TF_INVALID_COOKIE;
    bool keySink_ = false;
    bool editing_ = false;
    bool backendFocused_ = false;
    bool uiLess_ = false;
    bool useDaemon_ = true;
    HWND timerWindow_ = nullptr;
    static constexpr UINT kFastPoll = 30;
    static constexpr UINT kSlowPoll = 250;
    static constexpr UINT kIdlePoll = CHENGYI_IDLE_MS;
    UINT pollInterval_ = 0;
    ULONGLONG lastKeyAt_ = 0;
    ULONGLONG focusedAt_ = 0;
    unsigned pollGeneration_ = 0;
    bool pollPending_ = false;
};

} // namespace

HRESULT createTextService(REFIID iid, void **out) {
    auto *service = new (std::nothrow) TextService;
    if (!service) return E_OUTOFMEMORY;
    const auto hr = service->QueryInterface(iid, out);
    service->Release();
    return hr;
}
