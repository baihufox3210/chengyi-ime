#pragma once

#include <QTextBoundaryFinder>
#include <algorithm>

inline int graphemeBoundary(const QString &text, int cursor, bool forward) {
    QTextBoundaryFinder finder(QTextBoundaryFinder::Grapheme, text);
    finder.setPosition(std::clamp<qsizetype>(cursor, 0, text.size()));
    const auto next = forward ? finder.toNextBoundary() : finder.toPreviousBoundary();
    return next >= 0 ? next : (forward ? text.size() : 0);
}
