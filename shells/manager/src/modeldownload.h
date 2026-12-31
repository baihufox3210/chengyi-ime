#pragma once

#include <QCryptographicHash>
#include <QSaveFile>
#include <utility>

// Never expose an incomplete model, even if another manager downloads the same file.
class ModelDownload {
public:
    ModelDownload(const QString &path, qint64 size, QByteArray hash)
        : file_(path), remaining_(size), expected_(std::move(hash)) {}

    bool open() { return file_.open(QIODevice::WriteOnly); }

    bool append(const QByteArray &chunk) {
        if (chunk.size() > remaining_ || file_.write(chunk) != chunk.size()) {
            file_.cancelWriting();
            return false;
        }
        remaining_ -= chunk.size();
        hash_.addData(chunk);
        return true;
    }

    bool complete() const {
        return remaining_ == 0 && hash_.result().toHex() == expected_;
    }

    bool commit() { return complete() && file_.commit(); }

private:
    QSaveFile file_;
    qint64 remaining_;
    QByteArray expected_;
    QCryptographicHash hash_{QCryptographicHash::Sha256};
};
