#include "candidate_ui.h"
#include "tsf.h"
#include "frontend.h"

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

Key translateKey(WPARAM vk, LPARAM data) {
    Key key;
    key.named = mapNamedKey(vk);
    BYTE state[256]{};
    if (!GetKeyboardState(state)) return {};
    if (state[VK_SHIFT] & 0x80) key.mods |= Shift;
    if (state[VK_CONTROL] & 0x80) key.mods |= Ctrl;
    if (state[VK_MENU] & 0x80) key.mods |= Alt;
    if ((state[VK_LWIN] | state[VK_RWIN]) & 0x80) key.mods |= Super;
    if (key.named != NamedKey::None || key.mods & (Alt | Super) || vk == VK_PACKET || vk >= 256) return key;

    // Translate Ctrl punctuation as the printable key, preserving Ctrl in the event.
    state[VK_CONTROL] = state[VK_LCONTROL] = state[VK_RCONTROL] = 0;
    wchar_t text[8]{};
    const auto scan = (static_cast<UINT>(data) >> 16) & 0xff;
    // Bit 2 makes the translation leave the keyboard's dead-key state alone.
    if (ToUnicodeEx(static_cast<UINT>(vk), scan, state, text, 8, 4, GetKeyboardLayout(0)) == 1 &&
        text[0] >= L' ' && text[0] != 0x7f) {
        key.ch = text[0];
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

std::wstring candidateRows(const std::vector<std::wstring> &items, const UpdateView &update) {
    const auto start = update.selected / kCandidatePage * kCandidatePage;
    const auto end = std::min(start + kCandidatePage, items.size());
    std::wstring rows;
    for (size_t i = start; i < end; ++i) {
        if (!rows.empty()) rows += L"\r\n";
        rows += i == update.selected ? L"▶ " : L"   ";
        rows += std::to_wstring(i - start + 1) + L". ";
        rows += items[i];
    }
    return rows.empty() ? wide(update.ghost) : rows;
}

bool caretRect(ITfContextView *view, TfEditCookie cookie, ITfRange *caret, HWND owner, RECT *rect) {
    BOOL clipped = FALSE;
    if (SUCCEEDED(view->GetTextExt(cookie, caret, rect, &clipped))) {
        return !clipped && (rect->left || rect->top || !IsRectEmpty(rect));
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

class CandidateWindow {
public:
    ~CandidateWindow() { clear(); }

    void clear() {
        if (window_) DestroyWindow(window_);
        window_ = nullptr;
        owner_ = nullptr;
        if (font_) DeleteObject(font_);
        font_ = nullptr;
        dpi_ = 0;
    }

    void show(ITfContext *context, TfEditCookie cookie, ITfRange *caret, std::wstring &rows) {
        ComPtr<ITfContextView> view;
        HWND owner = nullptr;
        RECT anchor{};
        if (rows.empty() ||
            FAILED(context->GetActiveView(view.GetAddressOf())) ||
            FAILED(view->GetWnd(&owner)) || !owner ||
            !caretRect(view.Get(), cookie, caret, owner, &anchor)) {
            clear();
            return;
        }

        if (owner_ != owner) clear();
        if (!window_) {
            window_ = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
                                      L"STATIC", L"", WS_POPUP | WS_BORDER | SS_LEFT | SS_NOPREFIX,
                                      0, 0, 0, 0, owner, nullptr, module, nullptr);
            if (!window_) return;
            owner_ = owner;
        }
        const UINT dpi = GetDpiForWindow(owner);
        if (dpi_ != dpi) {
            NONCLIENTMETRICSW metrics{};
            metrics.cbSize = sizeof(metrics);
            HFONT font = nullptr;
            if (dpi && SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, metrics.cbSize,
                                                 &metrics, 0, dpi)) {
                font = CreateFontIndirectW(&metrics.lfMessageFont);
            }
            SendMessageW(window_, WM_SETFONT,
                         reinterpret_cast<WPARAM>(font ? font : GetStockObject(DEFAULT_GUI_FONT)), FALSE);
            if (font_) DeleteObject(font_);
            font_ = font;
            dpi_ = dpi;
        }

        HDC dc = GetDC(window_);
        if (!dc) {
            clear();
            return;
        }
        const auto oldFont = SelectObject(dc, font_ ? font_ : GetStockObject(DEFAULT_GUI_FONT));
        RECT size{};
        DrawTextW(dc, rows.data(), static_cast<int>(rows.size()), &size, DT_CALCRECT | DT_NOPREFIX);
        if (oldFont) SelectObject(dc, oldFont);
        ReleaseDC(window_, dc);
        SetWindowTextW(window_, rows.c_str());

        int x = anchor.left;
        int y = anchor.bottom + 2;
        const int width = size.right + MulDiv(12, dpi_ ? dpi_ : 96, 96);
        const int height = size.bottom + MulDiv(4, dpi_ ? dpi_ : 96, 96);
        MONITORINFO monitor{};
        monitor.cbSize = sizeof(monitor);
        if (GetMonitorInfoW(MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST), &monitor)) {
            const auto &work = monitor.rcWork;
            x = std::max(static_cast<int>(work.left), std::min(x, static_cast<int>(work.right) - width));
            if (y + height > work.bottom) y = std::max(work.top, anchor.top - height);
        }
        SetWindowPos(window_, HWND_TOP, x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }

private:
    HWND window_ = nullptr;
    HWND owner_ = nullptr;
    HFONT font_ = nullptr;
    UINT dpi_ = 0;
};

class TextService final : public ITfTextInputProcessorEx, public ITfKeyEventSink,
                          public ITfThreadMgrEventSink, public ITfCompositionSink,
                          public ITfTextEditSink, private ModuleObject {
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
        *eaten = chengyi_tsf_test_key(frontend_.get(), key.ch, static_cast<uint32_t>(key.named), key.mods);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnKeyDown(ITfContext *context, WPARAM vk, LPARAM data,
                                        BOOL *eaten) override {
        if (!eaten) return E_POINTER;
        *eaten = FALSE;
        if (!canUse(context)) return S_OK;
        attachContext(context);
        const auto key = translateKey(vk, data);
        if (!chengyi_tsf_test_key(frontend_.get(), key.ch, static_cast<uint32_t>(key.named), key.mods)) return S_OK;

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
            candidates_.clear();
            candidateUi_.clear();
            if (frontend_) chengyi_tsf_reset(frontend_.get());
        }
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE OnEndEdit(ITfContext *context, TfEditCookie cookie,
                                        ITfEditRecord *record) override {
        if (editing_ || !composition_ || context != context_.Get()) return S_OK;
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
        ComPtr<ITfRange> range;
        LONG first = 0;
        LONG last = 0;
        if (SUCCEEDED(composition_->GetRange(range.GetAddressOf())) &&
            SUCCEEDED(caret->CompareStart(cookie, range.Get(), TF_ANCHOR_START, &first)) &&
            SUCCEEDED(caret->CompareEnd(cookie, range.Get(), TF_ANCHOR_END, &last)) &&
            (first < 0 || last > 0)) {
            finishContext();
        }
        return S_OK;
    }

private:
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
        }
    }

    void finishContext() {
        stopPolling();
        backendFocused_ = false;
        candidates_.clear();
        candidateUi_.clear();
        if (frontend_) chengyi_tsf_reset(frontend_.get());
        if (auto composition = std::move(composition_)) {
            requestEdit(context_.Get(), client_, TF_ES_ASYNC | TF_ES_READWRITE,
                        [composition = std::move(composition)](TfEditCookie cookie) {
                            return composition->EndComposition(cookie);
                        });
        }
    }

    void detachContext() {
        finishContext();
        ComPtr<ITfSource> source;
        if (context_ && editSink_ != TF_INVALID_COOKIE && SUCCEEDED(context_.As(&source))) {
            source->UnadviseSink(editSink_);
        }
        editSink_ = TF_INVALID_COOKIE;
        context_.Reset();
    }

    void focusBackend() {
        if (backendFocused_) return;
        wchar_t path[32768];
        const auto length = GetModuleFileNameW(nullptr, path, static_cast<DWORD>(std::size(path)));
        const std::wstring_view image(path, length < std::size(path) ? length : 0);
        const auto slash = image.find_last_of(L"\\/");
        const auto file = image.substr(slash == std::wstring_view::npos ? 0 : slash + 1);
        const std::u16string program(file.begin(), file.end());
        chengyi_tsf_focus(frontend_.get(), program.data(), program.size(), useDaemon_);
        backendFocused_ = true;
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
        pollUntil_ = GetTickCount64() + 5'000;
        if (timerWindow_) return;
        timerWindow_ = CreateWindowExW(0, L"STATIC", nullptr, 0, 0, 0, 0, 0,
                                      HWND_MESSAGE, nullptr, module, nullptr);
        if (timerWindow_ &&
            (!SetWindowSubclass(timerWindow_, pollWindow, 1, reinterpret_cast<DWORD_PTR>(this)) ||
             !SetTimer(timerWindow_, 1, 30, nullptr))) {
            stopPolling();
        }
    }

    void stopPolling() {
        ++pollGeneration_;
        pollPending_ = false;
        if (timerWindow_) {
            KillTimer(timerWindow_, 1);
            DestroyWindow(timerWindow_);
            timerWindow_ = nullptr;
        }
    }

    void pollRemote() {
        if (!frontend_ || !context_ || GetTickCount64() >= pollUntil_ ||
            !chengyi_tsf_has_remote(frontend_.get())) {
            stopPolling();
            return;
        }
        if (pollPending_) return;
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

    HRESULT editKey(ITfContext *context, TfEditCookie cookie, const Key &key, BOOL *eaten) {
        if (passwordScope(context, cookie)) {
            finishContext();
            return S_OK;
        }
        focusBackend();
        UpdateView update{};
        const bool handled = chengyi_tsf_key(frontend_.get(), key.ch, static_cast<uint32_t>(key.named), key.mods, &update);
        BOOL changed = FALSE;
        const auto hr = applyUpdate(context, cookie, update, &changed);
        *eaten = handled && (SUCCEEDED(hr) || changed);
        if (SUCCEEDED(hr)) startPolling();
        return hr;
    }

    HRESULT applyUpdate(ITfContext *context, TfEditCookie cookie, const UpdateView &update, BOOL *changed) {
        if (!update.preedit.data && !update.commit.len) return S_OK;
        if (update.disconnected && !update.commit.len) {
            // Keep the text the application already displays. Ghost text is only in the popup.
            stopPolling();
            candidates_.clear();
            candidateUi_.clear();
            auto composition = std::move(composition_);
            return composition ? composition->EndComposition(cookie) : S_OK;
        }
        // Copy the engine views before calling TSF, whose callbacks can reset the engine.
        const auto committed = wide(update.commit);
        const auto preedit = wide(update.preedit);
        std::vector<std::wstring> items;
        items.reserve(update.candidateCount);
        for (size_t i = 0; i < update.candidateCount; ++i) {
            items.push_back(wide(chengyi_tsf_candidate(frontend_.get(), i)));
        }
        auto rows = candidateRows(items, update);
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
            if (composition) hr = composition->EndComposition(cookie);
            if (FAILED(hr)) {
                composition_ = std::move(composition);
                return hr;
            }
        } else if (!committed.empty()) {
            ComPtr<ITfInsertAtSelection> insert;
            auto hr = context->QueryInterface(IID_PPV_ARGS(insert.GetAddressOf()));
            if (FAILED(hr)) return hr;
            hr = insert->InsertTextAtSelection(cookie, TF_IAS_NOQUERY, committed.c_str(),
                                               static_cast<LONG>(committed.size()), nullptr);
            if (FAILED(hr)) return hr;
            *changed = TRUE;
        }

        if (!candidateUi_.present(context, std::move(items), static_cast<UINT>(update.selected), !uiLess_)) {
            rows.clear();
        }
        if (preedit.empty()) {
            candidates_.clear();
            if (!rows.empty()) {
                TF_SELECTION selection{};
                ULONG count = 0;
                if (SUCCEEDED(context->GetSelection(cookie, TF_DEFAULT_SELECTION, 1, &selection, &count)) && count) {
                    ComPtr<ITfRange> caret;
                    caret.Attach(selection.range);
                    candidates_.show(context, cookie, caret.Get(), rows);
                }
            }
            return S_OK;
        }
        if (!composition_) {
            const auto hr = beginComposition(context, cookie, preedit);
            if (FAILED(hr)) return hr;
        }
        return replaceComposition(context, cookie, preedit, update.cursor, changed, &rows);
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
                               size_t cursor, BOOL *eaten, std::wstring *rows = nullptr) {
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
        hr = range->Collapse(cookie, TF_ANCHOR_START);
        if (FAILED(hr)) return hr;
        LONG shifted = 0;
        hr = range->ShiftEnd(cookie, static_cast<LONG>(cursor), &shifted, nullptr);
        if (FAILED(hr)) return hr;
        hr = range->Collapse(cookie, TF_ANCHOR_END);
        if (FAILED(hr)) return hr;
        TF_SELECTION selection{range.Get(), {TF_AE_NONE, FALSE}};
        hr = context->SetSelection(cookie, 1, &selection);
        if (SUCCEEDED(hr) && rows) candidates_.show(context, cookie, range.Get(), *rows);
        return hr;
    }

    std::atomic<ULONG> refs_{1};
    ComPtr<ITfThreadMgr> manager_;
    ComPtr<ITfContext> context_;
    ComPtr<ITfComposition> composition_;
    std::unique_ptr<Frontend, decltype(&chengyi_tsf_free)> frontend_{nullptr, chengyi_tsf_free};
    CandidateWindow candidates_;
    CandidateUi candidateUi_;
    TfClientId client_ = 0;
    DWORD threadSink_ = TF_INVALID_COOKIE;
    DWORD editSink_ = TF_INVALID_COOKIE;
    bool keySink_ = false;
    bool editing_ = false;
    bool backendFocused_ = false;
    bool uiLess_ = false;
    bool useDaemon_ = true;
    HWND timerWindow_ = nullptr;
    ULONGLONG pollUntil_ = 0;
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
