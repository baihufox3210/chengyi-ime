#pragma once

#include "frontend.h"
#include "tsf.h"

#include <array>
#include <vector>

// Tells applications how to underline the composition.
class DisplayAttributes {
public:
    static HRESULT enumerate(IEnumTfDisplayAttributeInfo **out);
    static HRESULT find(REFGUID guid, ITfDisplayAttributeInfo **out);

    void activate();
    void apply(ITfContext *context, TfEditCookie cookie, ITfRange *composition,
               const std::vector<Segment> &segments) const;
    static void clear(ITfContext *context, TfEditCookie cookie, ITfRange *composition);

private:
    std::array<TfGuidAtom, 3> atoms_{};
};
