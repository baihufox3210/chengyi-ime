#pragma once

#include <cstddef>
#include <cstdint>

struct Frontend;

struct Text {
    const char16_t *data;
    std::size_t len;
};

struct UpdateView {
    Text commit;
    Text preedit;
    std::size_t cursor;
    std::size_t candidateCount;
    std::size_t selected;
};

// Named keys and modifiers use the values from ime-protocol.
enum class NamedKey : uint32_t {
    None, Backspace, Enter, Escape, Tab, Left, Right, Up, Down, Delete, Home, End, PageUp, PageDown,
};

enum Modifier : uint32_t { Shift = 1, Ctrl = 2, Alt = 4, Super = 8 };

extern "C" {
Frontend *chengyi_tsf_new(const char16_t *dir, std::size_t len);
void chengyi_tsf_free(Frontend *frontend);
void chengyi_tsf_reset(Frontend *frontend);
bool chengyi_tsf_test_key(const Frontend *frontend, uint32_t ch, uint32_t named, uint32_t mods);
// Text views are valid until the next key, reset, or free.
bool chengyi_tsf_key(Frontend *frontend, uint32_t ch, uint32_t named, uint32_t mods, UpdateView *view);
Text chengyi_tsf_candidate(const Frontend *frontend, std::size_t index);
}
