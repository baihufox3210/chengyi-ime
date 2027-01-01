#include "adminchannel.h"
#include "modelstatus.h"
#include <QCoreApplication>
#include <QSemaphore>
#include <QTemporaryDir>
#include <QThread>
#include <QTimer>

int main(int argc, char **argv) {
    QCoreApplication app(argc, argv);
    QTemporaryDir dir;
    QFile model(dir.filePath("test.gguf"));
    if (!dir.isValid() || !model.open(QIODevice::WriteOnly)) return 1;
    model.close();
    const auto path = model.fileName();
    {
        ModelChangeLock first(dir.path()), other(dir.path());
        if (!first.locked() || other.locked()) return 9;
    }
    if (!ModelChangeLock(dir.path()).locked()) return 10;
    ModelStatus status;
    if (status.removeLocal(path, dir.path()).isEmpty()) return 2;
    status.connected = true;
    status.state = IME_MODEL_LOADING;
    status.path = dir.filePath("other.gguf");
    if (status.removeLocal(path, dir.path()).isEmpty()) return 3;
    status.state = IME_MODEL_READY;
    status.path = path;
    if (status.removeLocal(path, dir.path()).isEmpty() || !model.exists()) return 4;
    status.path = dir.filePath("other.gguf");
    if (!status.removeLocal(path, dir.path()).isEmpty() || model.exists()) return 5;
    if (!model.open(QIODevice::WriteOnly)) return 11;
    model.close();
    status.state = IME_MODEL_FAILED;
    status.path = path;
    if (status.isActive(path) || !status.removeLocal(path, dir.path()).isEmpty() || model.exists()) return 12;

    AdminChannel channel(nullptr);
    QSemaphore gate;
    const auto ui = QThread::currentThread();
    channel.run(&app, [&gate, ui](ImeClient *) {
        return QThread::currentThread() != ui && gate.tryAcquire(1, 3000);
    }, [&](bool ok) {
        if (!ok || channel.busy() || QThread::currentThread() != ui) qFatal("bad completion");
    });
    if (!channel.busy()) return 7;
    channel.deferRefresh([] { qFatal("stale refresh"); });
    if (!channel.deferRefresh([&] { app.exit(channel.busy() ? 12 : 0); })) return 11;
    channel.run(&app, [](ImeClient *) { return false; }, [](bool) { qFatal("overlapping request"); });
    QTimer::singleShot(0, &app, [&gate] { gate.release(); });
    QTimer::singleShot(5000, &app, [&app] { app.exit(8); });
    return app.exec();
}
