#include "key.h"

#include <cstdio>

int main() {
    struct Case {
        fcitx::KeySym sym;
        uint32_t named;
        uint32_t unicode;
        uint32_t mods;
    };
    const Case cases[] = {
        {FcitxKey_1, 0, '1', 0},
        {FcitxKey_KP_0, 0, '0', IME_MOD_KEYPAD},
        {FcitxKey_KP_9, 0, '9', IME_MOD_KEYPAD},
        {FcitxKey_KP_Decimal, 0, '.', IME_MOD_KEYPAD},
        {FcitxKey_KP_Add, 0, '+', IME_MOD_KEYPAD},
        {FcitxKey_KP_Subtract, 0, '-', IME_MOD_KEYPAD},
        {FcitxKey_KP_Multiply, 0, '*', IME_MOD_KEYPAD},
        {FcitxKey_KP_Divide, 0, '/', IME_MOD_KEYPAD},
        {FcitxKey_KP_Enter, IME_KEY_ENTER, 0, 0},
        {FcitxKey_KP_Left, IME_KEY_LEFT, 0, 0},
        {FcitxKey_KP_Right, IME_KEY_RIGHT, 0, 0},
        {FcitxKey_KP_Up, IME_KEY_UP, 0, 0},
        {FcitxKey_KP_Down, IME_KEY_DOWN, 0, 0},
        {FcitxKey_KP_Home, IME_KEY_HOME, 0, 0},
        {FcitxKey_KP_End, IME_KEY_END, 0, 0},
        {FcitxKey_KP_Page_Up, IME_KEY_PAGE_UP, 0, 0},
        {FcitxKey_KP_Page_Down, IME_KEY_PAGE_DOWN, 0, 0},
        {FcitxKey_KP_Delete, IME_KEY_DELETE, 0, 0},
    };
    for (const auto &expected : cases) {
        const auto key = chengyi::translateKey(fcitx::Key(expected.sym));
        if (key.named != expected.named || key.unicode != expected.unicode || key.mods != expected.mods) {
            std::fprintf(stderr, "Unexpected keypad translation for %#x\n", unsigned(expected.sym));
            return 1;
        }
    }
}
