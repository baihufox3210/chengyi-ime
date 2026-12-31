#pragma once

#include "ime_client.h"

#include <fcitx-utils/key.h>

namespace chengyi {

inline uint32_t namedKey(fcitx::KeySym s) {
    switch (s) {
    case FcitxKey_BackSpace: return IME_KEY_BACKSPACE;
    case FcitxKey_Return:
    case FcitxKey_KP_Enter: return IME_KEY_ENTER;
    case FcitxKey_Escape: return IME_KEY_ESCAPE;
    case FcitxKey_Tab:
    case FcitxKey_ISO_Left_Tab: return IME_KEY_TAB;
    case FcitxKey_Left:
    case FcitxKey_KP_Left: return IME_KEY_LEFT;
    case FcitxKey_Right:
    case FcitxKey_KP_Right: return IME_KEY_RIGHT;
    case FcitxKey_Up:
    case FcitxKey_KP_Up: return IME_KEY_UP;
    case FcitxKey_Down:
    case FcitxKey_KP_Down: return IME_KEY_DOWN;
    case FcitxKey_Delete:
    case FcitxKey_KP_Delete: return IME_KEY_DELETE;
    case FcitxKey_Home:
    case FcitxKey_KP_Home: return IME_KEY_HOME;
    case FcitxKey_End:
    case FcitxKey_KP_End: return IME_KEY_END;
    case FcitxKey_Page_Up:
    case FcitxKey_KP_Page_Up: return IME_KEY_PAGE_UP;
    case FcitxKey_Page_Down:
    case FcitxKey_KP_Page_Down: return IME_KEY_PAGE_DOWN;
    default: return IME_KEY_NONE;
    }
}

inline uint32_t modsOf(const fcitx::Key &key) {
    uint32_t m = 0;
    if (key.states().test(fcitx::KeyState::Shift)) m |= IME_MOD_SHIFT;
    if (key.states().test(fcitx::KeyState::Ctrl)) m |= IME_MOD_CTRL;
    if (key.states().test(fcitx::KeyState::Alt)) m |= IME_MOD_ALT;
    if (key.states().test(fcitx::KeyState::Super)) m |= IME_MOD_SUPER;
    // With Num Lock off the keypad sends the navigation keys above instead.
    const auto sym = key.sym();
    if ((sym >= FcitxKey_KP_Multiply && sym <= FcitxKey_KP_9) || sym == FcitxKey_KP_Equal) m |= IME_MOD_KEYPAD;
    return m;
}

struct KeyEvent {
    uint32_t named;
    uint32_t unicode;
    uint32_t mods;
};

inline KeyEvent translateKey(const fcitx::Key &key) {
    const auto named = namedKey(key.sym());
    return {named, named ? 0u : fcitx::Key::keySymToUnicode(key.sym()), modsOf(key)};
}

} // namespace chengyi
