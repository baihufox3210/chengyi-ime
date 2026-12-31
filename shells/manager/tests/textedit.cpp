#include "textedit.h"
#include <QStringList>

int main() {
    for (const auto &cluster : QStringList{"😀", "𠮷", "e\u0301", "👩‍💻", "🇹🇼"}) {
        const QString text = "甲" + cluster + "乙";
        const int after = 1 + cluster.size();
        if (graphemeBoundary(text, 1, true) != after) return 1;
        if (graphemeBoundary(text, after, false) != 1) return 2;
        if (graphemeBoundary(text, 0, false) != 0) return 3;
        if (graphemeBoundary(text, text.size(), true) != text.size()) return 4;
    }
    return 0;
}
