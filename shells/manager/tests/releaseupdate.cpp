#include "releaseupdate.h"

#include <QCoreApplication>
#include <QCryptographicHash>
#include <QDateTime>
#include <QDir>
#include <QEventLoop>
#include <QFile>
#include <QStandardPaths>
#include <QUuid>
#include <QTcpServer>
#include <QTcpSocket>
#include <QTimer>

struct Outcome {
    bool done = false;
    QString tag;
    QString error;
    QString failure;
    QStringList paths;
    QStringList messages;
};

// Serves a release page the way GitHub does. `installer` stands in for the setup program.
static Outcome run(bool install, const QString &installed, const QString &latest, const QByteArray &sums,
                   const QByteArray &installer) {
    Outcome out;
    QTcpServer server;
    if (!server.listen(QHostAddress::LocalHost)) return out;
    const auto base = QStringLiteral("http://127.0.0.1:%1/releases").arg(server.serverPort());
    ReleaseUpdate update(QUrl(base), installed);
    QEventLoop loop;
    QObject::connect(&server, &QTcpServer::newConnection, &loop, [&] {
        auto *socket = server.nextPendingConnection();
        QObject::connect(socket, &QTcpSocket::readyRead, &loop, [&, socket] {
            if (!socket->peek(socket->bytesAvailable()).contains("\r\n\r\n")) return;
            const auto path = QString::fromLatin1(socket->readAll().split(' ').value(1));
            out.paths.append(path);
            if (path == u"/releases/latest") {
                socket->write("HTTP/1.1 302 Found\r\nLocation: " + (base + "/tag/" + latest).toLatin1() +
                              "\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            } else {
                const auto body = path.endsWith(u"SHA256SUMS") ? sums : installer;
                socket->write("HTTP/1.1 200 OK\r\nContent-Length: " + QByteArray::number(body.size()) +
                              "\r\nConnection: close\r\n\r\n" + body);
            }
            socket->disconnectFromHost();
        });
    });
    QObject::connect(&update, &ReleaseUpdate::checked, &loop, [&](const QString &tag, const QString &error) {
        out.tag = tag;
        out.error = error;
    });
    QObject::connect(&update, &ReleaseUpdate::installFailed, &loop, [&](const QString &message) { out.failure = message; });
    QObject::connect(&update, &ReleaseUpdate::status, &loop, [&](const QString &message) { out.messages.append(message); });
    QObject::connect(&update, &ReleaseUpdate::stateChanged, &loop, [&] {
        if (update.checking() || update.installing()) return;
        out.done = true;
        QTimer::singleShot(0, &loop, &QEventLoop::quit);
    });
    QTimer::singleShot(6000, &loop, &QEventLoop::quit);
    if (install) update.install();
    else update.check();
    if (!out.done) loop.exec();
    return out;
}

static bool testCleanup() {
    const QDir root(QStandardPaths::writableLocation(QStandardPaths::CacheLocation) + "/updates");
    if (!root.mkpath(".")) return false;
    QTemporaryDir unrelated(root.filePath("chengyi-setup-XXXXXX"));
    QTemporaryDir active(root.filePath("chengyi-setup-XXXXXX"));
    QTemporaryDir stale(root.filePath("chengyi-setup-XXXXXX"));
    for (const auto *dir : {&unrelated, &active, &stale}) {
        if (!dir->isValid()) return false;
        QFile exe(dir->filePath(ReleaseUpdate::installerName()));
        if (!exe.open(QIODevice::WriteOnly)) return false;
        if (dir == &unrelated) continue;
        QFile marker(dir->filePath(".chengyi-update"));
        if (!marker.open(QIODevice::WriteOnly) ||
            !marker.setFileTime(QDateTime::currentDateTime().addDays(-1), QFileDevice::FileModificationTime))
            return false;
    }
    QLockFile lock(active.filePath("download.lock"));
    if (!lock.tryLock()) return false;
    const auto outcome = run(false, "1.0.0", "v1.0.0", {}, {});
    return outcome.done && !QDir(stale.path()).exists() &&
           QFile::exists(active.filePath(ReleaseUpdate::installerName())) &&
           QFile::exists(unrelated.filePath(ReleaseUpdate::installerName()));
}

int main(int argc, char **argv) {
    QCoreApplication app(argc, argv);
    QStandardPaths::setTestModeEnabled(true);
    app.setApplicationName("chengyi-test-" + QUuid::createUuid().toString(QUuid::Id128));
    const QDir cache(QStandardPaths::writableLocation(QStandardPaths::CacheLocation));
    if (!testCleanup()) return 11;
    const auto name = ReleaseUpdate::installerName().toLatin1();
    const QByteArray program = "not a program";
    const auto digest = QCryptographicHash::hash(program, QCryptographicHash::Sha256).toHex();
    const QByteArray other = QByteArray(64, 'a') + "  chengyi-ime-x86_64.pkg.tar.zst\n";
    const QByteArray sums = other + digest + "  " + name + "\n";

    auto out = run(false, "1.15.2", "v1.16.0", sums, program);
    if (!out.done || out.tag != "v1.16.0" || !out.error.isEmpty()) return 1;
    // Versions compare by number, and a preview newer than the release stays.
    out = run(false, "1.9.0", "v1.10.0", sums, program);
    if (out.tag != "v1.10.0") return 2;
    out = run(false, "1.16.0", "v1.16.0", sums, program);
    if (!out.done || !out.tag.isEmpty() || !out.error.isEmpty() || out.paths.size() != 1) return 3;
    out = run(false, "1.17.0", "v1.16.0", sums, program);
    if (!out.tag.isEmpty() || !out.error.isEmpty()) return 4;
    out = run(false, "2.0.0-alpha.3", "v2.0.0", sums, program);
    if (!out.done || out.tag != "v2.0.0" || !out.error.isEmpty()) return 16;
    out = run(false, "2.1.0-rc.1", "v2.0.0", sums, program);
    if (!out.done || !out.tag.isEmpty() || out.paths.size() != 1) return 17;
    out = run(false, "2.0.0+local", "v2.0.0", sums, program);
    if (!out.done || !out.tag.isEmpty() || out.paths.size() != 1) return 18;
    // A release without a Windows installer must not be offered.
    out = run(false, "1.15.2", "v1.16.0", other, program);
    if (!out.done || !out.tag.isEmpty() || !out.error.isEmpty()) return 5;
    out = run(false, "1.15.2", "v1.16.0", other + "invalid  " + name + "\n", program);
    if (!out.tag.isEmpty() || out.error.isEmpty()) return 9;
    out = run(false, "1.15.2", "windows-v1.16.0", sums, program);
    if (!out.tag.isEmpty() || out.error.isEmpty()) return 6;

    out = run(true, "1.15.2", "v1.16.0", other + QByteArray(64, 'b') + "  " + name + "\n", program);
    if (!out.done || !out.failure.contains(QStringLiteral("校驗失敗"))) return 7;
    // The verified file is started, and this one cannot run.
    out = run(true, "1.15.2", "v1.16.0", sums, program);
    if (!out.done || out.failure.isEmpty() || out.failure.contains(QStringLiteral("校驗")) ||
        !out.messages.last().contains(QStringLiteral("即將安裝")) ||
        out.paths.last() != QStringLiteral("/releases/download/v1.16.0/") + QString::fromLatin1(name)) return 8;
    out = run(true, "1.15.2", "v1.16.0", sums, program);
    if (!out.done || out.failure.isEmpty() || out.paths.size() != 2) return 12;
    QFile saved(cache.filePath("updates/" + QString::fromLatin1(name) + ".cache"));
    if (!saved.open(QIODevice::WriteOnly) || saved.write("changed") != 7) return 13;
    saved.close();
    out = run(true, "1.15.2", "v1.16.0", sums, program);
    if (!out.done || out.paths.size() != 3 || out.failure.contains(QStringLiteral("校驗"))) return 14;
    saved.remove();
    out = run(false, "1.15.2", "v1.16.0", sums + sums, program);
    if (!out.tag.isEmpty() || out.error.isEmpty()) return 15;
    cache.rmdir("updates");
    QDir().rmdir(cache.path());
    return 0;
}
