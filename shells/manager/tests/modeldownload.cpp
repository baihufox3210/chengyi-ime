#include "modeldownload.h"
#include <QFile>
#include <QTemporaryDir>

int main() {
    QTemporaryDir dir;
    QFile current(dir.filePath("model.gguf"));
    if (!dir.isValid() || !current.open(QIODevice::WriteOnly) || current.write("old") != 3) return 1;
    current.close();
    auto read = [&] {
        if (!current.open(QIODevice::ReadOnly)) return QByteArray();
        auto bytes = current.readAll();
        current.close();
        return bytes;
    };
    const auto hash = QCryptographicHash::hash("new", QCryptographicHash::Sha256).toHex();
    for (const auto &bad : {QByteArray("n"), QByteArray("bad"), QByteArray("extra")}) {
        ModelDownload attempt(current.fileName(), 3, hash);
        if (!attempt.open() || attempt.append(bad) != (bad.size() <= 3) || attempt.commit()) return 2;
        if (read() != "old") return 3;
    }
    {
        ModelDownload cancelled(current.fileName(), 3, hash);
        if (!cancelled.open() || !cancelled.append("new")) return 4;
    }
    if (read() != "old") return 5;
    ModelDownload a(current.fileName(), 3, hash), b(current.fileName(), 3, hash);
    if (!a.open() || !b.open() || !a.append("n") || !b.append("bad") || !a.append("ew")) return 6;
    if (!a.commit() || b.commit() || read() != "new") return 7;
    return 0;
}
