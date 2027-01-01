#include <QGuiApplication>
#include <QDir>
#include <QIcon>
#include <QProcess>
#include <QTimer>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QVariant>

#include "backend.h"
#include "models.h"

int main(int argc, char *argv[]) {
    if (!qEnvironmentVariableIsSet("QT_WAYLAND_DECORATION")) {
        qputenv("QT_WAYLAND_DECORATION", "adwaita");
    }
    QGuiApplication app(argc, argv);
    app.setOrganizationName("chengyi-ime");
    app.setApplicationName("chengyi-ime-manager");
    app.setApplicationDisplayName(QStringLiteral("澄意注音"));
    app.setWindowIcon(QIcon(QStringLiteral(":/brand/chengyi-ime.svg")));
    QQuickStyle::setStyle("Basic");

    const QByteArray endpoint = qgetenv("CHENGYI_IME_ENDPOINT");
    Backend backend(endpoint.isEmpty() ? nullptr : endpoint.constData());
    Models models(endpoint.isEmpty() ? nullptr : endpoint.constData());
#ifdef Q_OS_WIN
    // Give a daemon started by setup or login time to open its pipe.
    QTimer retry;
    retry.setSingleShot(true);
    retry.setInterval(1000);
    int attempts = 0;
    QObject::connect(&retry, &QTimer::timeout, &models, &Models::refresh);
    QObject::connect(&models, &Models::statusChanged, &app, [&] {
        if (models.connected()) {
            retry.stop();
            if (attempts) {
                backend.refresh();
                backend.refreshPlugins();
            }
            attempts = 0;
            return;
        }
        if (!endpoint.isEmpty() || retry.isActive() || backend.updating()) return;
        if (++attempts == 2) {
            const QDir dir(QCoreApplication::applicationDirPath());
            if (!QProcess::startDetached(dir.filePath(QStringLiteral("chengyi-ime-daemon.exe")), {}, dir.path())) {
                emit backend.failed(QStringLiteral("無法啟動背景服務，請確認安裝目錄內有 chengyi-ime-daemon.exe。"));
            }
        }
        if (attempts < 15) {
            retry.start();
        } else {
            attempts = 0;
            emit backend.failed(QStringLiteral("背景服務未回應，請確認安裝完整後重新整理。"));
        }
    });
#endif
    QQmlApplicationEngine engine;
    engine.setInitialProperties({
        {QStringLiteral("backend"), QVariant::fromValue(&backend)},
        {QStringLiteral("models"), QVariant::fromValue(&models)},
        {QStringLiteral("openPlugins"), app.arguments().contains(QStringLiteral("--plugins"))},
    });
    QObject::connect(&engine, &QQmlApplicationEngine::objectCreationFailed, &app,
                     [] { QCoreApplication::exit(1); }, Qt::QueuedConnection);
    engine.loadFromModule("ChengyiManager", "Main");
    backend.refresh();
#ifdef Q_OS_WIN
    models.refresh();
#endif
    return app.exec();
}
