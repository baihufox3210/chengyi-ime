#pragma once

#include "ime_client.h"
#include <QDir>
#include <QLockFile>
#include <QFile>
#include <QFileInfo>

inline QString canonical(const QString &path) {
    const QString c = QFileInfo(path).canonicalFilePath();
    return c.isEmpty() ? path : c;
}

class ModelChangeLock {
public:
    explicit ModelChangeLock(const QString &dir)
        : lock_(QDir(dir).filePath(".manager.lock")) {
        lock_.setStaleLockTime(0);
        if (!dir.isEmpty() && QDir().mkpath(dir)) lock_.tryLock(0);
    }
    bool locked() const { return lock_.isLocked(); }

private:
    QLockFile lock_;
};

struct ModelStatus {
    bool connected = false;
    int state = IME_MODEL_DISABLED;
    QString path;
    QString device;
    QString error;
    bool locked = false;

    bool isActive(const QString &file) const {
        return (state == IME_MODEL_READY || state == IME_MODEL_IDLE || state == IME_MODEL_LOADING) &&
               !path.isEmpty() && canonical(file) == canonical(path);
    }

    bool knowsActiveModel() const {
        // Loading reports the target, while the previous model may still be live.
        return connected && state != IME_MODEL_LOADING &&
               ((state != IME_MODEL_READY && state != IME_MODEL_IDLE) || !path.isEmpty());
    }

    static ModelStatus read(ImeClient *client) {
        ModelStatus status;
        status.connected = ime_admin_model_status(client, [](void *user, const char *path, uint32_t state,
                                                             const char *device, const char *error, int locked) {
            auto &s = *static_cast<ModelStatus *>(user);
            s.path = QString::fromUtf8(path);
            s.state = static_cast<int>(state);
            s.device = QString::fromUtf8(device);
            s.error = QString::fromUtf8(error);
            s.locked = locked != 0;
        }, &status) != 0;
        return status;
    }

    QString removeLocal(const QString &file, const QString &dir) const {
        const QFileInfo info(file);
        if (canonical(info.absolutePath()) != canonical(dir) || info.suffix() != "gguf")
            return QStringLiteral("只能刪除個人資料夾裡的模型");
        if (!knowsActiveModel())
            return QStringLiteral("無法確認使用中的模型，請稍後再試");
        if (isActive(file))
            return QStringLiteral("正在使用的模型不能刪除，請先切換到其他模型");
        if (!QFile::remove(file))
            return QStringLiteral("無法刪除 %1").arg(info.fileName());
        return {};
    }
};
