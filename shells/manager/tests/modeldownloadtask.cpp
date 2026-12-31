#include "modeldownloadtask.h"

#include <QCoreApplication>
#include <QCryptographicHash>
#include <QEventLoop>
#include <QFile>
#include <QTcpServer>
#include <QTcpSocket>
#include <QTemporaryDir>

enum class Case { Success, Cancel, BadChecksum, Retry, ExistingTarget };

static bool exercise(Case scenario) {
    QTemporaryDir dir;
    QTcpServer server;
    if (!dir.isValid() || !server.listen(QHostAddress::LocalHost)) return false;

    const QString file = QStringLiteral("model.gguf");
    QFile target(dir.filePath(file));
    const QByteArray hash = QCryptographicHash::hash("new", QCryptographicHash::Sha256).toHex();
    auto cancelled = std::make_shared<std::atomic_bool>(false);
    ModelDownloadTask task(nullptr);
    QEventLoop loop;
    int requests = 0;
    int attempts = 0;
    bool transferReported = false;
    bool completionReported = false;
    bool done = false;
    bool saved = false;
    QString error;
    QObject::connect(&task, &ModelDownloadTask::progress, &loop, [&](double fraction, double rate, int attempt) {
        attempts = qMax(attempts, attempt);
        transferReported |= rate > 0;
        completionReported |= fraction == 1;
    });
    QObject::connect(&task, &ModelDownloadTask::finished, &loop, [&](bool ok, const QString &reason) {
        done = true;
        saved = ok;
        error = reason;
        loop.quit();
    });
    QObject::connect(&server, &QTcpServer::newConnection, &loop, [&] {
        auto *socket = server.nextPendingConnection();
        QObject::connect(socket, &QTcpSocket::readyRead, &loop, [&, socket] {
            if (!socket->peek(socket->bytesAvailable()).contains("\r\n\r\n")) return;
            socket->readAll();
            ++requests;
            if (scenario == Case::Retry && requests == 1) {
                socket->write("HTTP/1.1 503 Service Unavailable\r\nContent-Length: 11\r\n"
                              "Connection: close\r\n\r\nunavailable");
            } else {
                if (scenario == Case::ExistingTarget) {
                    if (!target.open(QIODevice::WriteOnly) || target.write("old") != 3) {
                        loop.quit();
                        return;
                    }
                    target.close();
                }
                socket->write("HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n");
                if (scenario == Case::Cancel) {
                    socket->write("n");
                    QTimer::singleShot(50, &loop, [&] {
                        cancelled->store(true);
                        task.cancel();
                    });
                    return;
                }
                socket->write(scenario == Case::BadChecksum ? "bad" : "new");
            }
            socket->disconnectFromHost();
        });
    });

    QTimer::singleShot(6000, &loop, &QEventLoop::quit);
    const QUrl url(QStringLiteral("http://127.0.0.1:%1/%2").arg(server.serverPort()).arg(file));
    task.start(url, dir.path(), file, 3, hash, false, cancelled);
    if (!done) loop.exec();
    if (!done || requests != attempts) return false;

    switch (scenario) {
    case Case::Success:
    case Case::Retry:
        return requests == (scenario == Case::Retry ? 2 : 1) && saved && error.isEmpty() &&
               transferReported && completionReported &&
               target.open(QIODevice::ReadOnly) && target.readAll() == "new";
    case Case::Cancel:
        return requests == 1 && !saved && error.isEmpty() && !target.exists();
    case Case::BadChecksum:
        return requests == 1 && !saved && !error.isEmpty() && !target.exists();
    case Case::ExistingTarget:
        return requests == 1 && !saved && !error.isEmpty() &&
               target.open(QIODevice::ReadOnly) && target.readAll() == "old";
    }
    return false;
}

int main(int argc, char **argv) {
    QCoreApplication app(argc, argv);
    if (!exercise(Case::Success)) return 1;
    if (!exercise(Case::Cancel)) return 2;
    if (!exercise(Case::BadChecksum)) return 3;
    if (!exercise(Case::Retry)) return 4;
    if (!exercise(Case::ExistingTarget)) return 5;
    return 0;
}
