#include <QGuiApplication>
#include <QDir>
#include <QIcon>
#include <QProcess>
#include <QTimer>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QVariant>
#include <QClipboard>
#include <QSysInfo>

#include "backend.h"
#include "models.h"

// Each read channel backs off independently. Only the status channel may
// launch a daemon, and only when the default Windows endpoint is in use.
class Retry {
public:
    QTimer timer;
    int failures = 0;

    Retry() { timer.setSingleShot(true); }
    void observe(bool online) {
        if (online) {
            timer.stop();
            failures = 0;
        } else if (!timer.isActive() && failures < 6) {
            const int delay[] = {400, 800, 1600, 3200, 4000, 4000};
            timer.start(delay[failures++]);
        }
    }
};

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
    Retry words, plugins, service;
    auto retryAllowed = [&] { return endpoint.isEmpty() && !backend.updating(); };
    QObject::connect(&words.timer, &QTimer::timeout, &backend, [&] {
        if (retryAllowed()) backend.refresh();
    });
    QObject::connect(&plugins.timer, &QTimer::timeout, &backend, [&] {
        if (retryAllowed()) backend.refreshPlugins();
    });
    QObject::connect(&service.timer, &QTimer::timeout, &models, [&] {
        if (!retryAllowed()) return;
#ifdef Q_OS_WIN
        if (service.failures == 2 && !backend.connected() && !backend.pluginsAvailable()) {
            const QDir dir(QCoreApplication::applicationDirPath());
            if (!QProcess::startDetached(dir.filePath(QStringLiteral("chengyi-ime-daemon.exe")), {}, dir.path()))
                emit backend.failed(QStringLiteral("無法啟動背景服務，請重新執行安裝程式修復。"));
        }
#endif
        models.refresh();
    });
    QObject::connect(&backend, &Backend::wordsChanged, &words.timer, [&] {
        words.observe(backend.connected() || !retryAllowed());
    });
    QObject::connect(&backend, &Backend::pluginsChanged, &plugins.timer, [&] {
        plugins.observe(backend.pluginsAvailable() || !retryAllowed());
    });
    QObject::connect(&models, &Models::statusChanged, &service.timer, [&] {
        if (!models.connected() && service.failures == 6 && !service.timer.isActive()) {
            emit backend.failed(QStringLiteral("背景服務未回應，請檢查安裝後重新整理。"));
            service.failures = 0;
            return;
        }
        service.observe(models.connected() || !retryAllowed());
    });
    QObject::connect(&backend, &Backend::diagnosticsRequested, &app, [&] {
        // Whitelist only fixed status fields. Never copy input, file paths or raw errors.
        const auto report = QStringLiteral("Chengyi %1 (%2 %3)\nwords=%4 plugins=%5 service=%6 model=%7 reloadPending=%8 daemon=%9")
            .arg(backend.installedVersion(), QSysInfo::productType(), QSysInfo::currentCpuArchitecture())
            .arg(backend.connected()).arg(backend.pluginsAvailable()).arg(models.connected())
            .arg(models.state()).arg(backend.reloadPending()).arg(models.serviceVersion());
        QGuiApplication::clipboard()->setText(report);
        emit backend.notice(QStringLiteral("已複製診斷資訊，不含輸入內容。"));
    });
    QQmlApplicationEngine engine;
    engine.setInitialProperties({
        {QStringLiteral("backend"), QVariant::fromValue(&backend)},
        {QStringLiteral("models"), QVariant::fromValue(&models)},
        {QStringLiteral("openPlugins"), app.arguments().contains(QStringLiteral("--plugins"))},
    });
    QObject::connect(&engine, &QQmlApplicationEngine::objectCreationFailed, &app,
                     [] { QCoreApplication::exit(1); }, Qt::QueuedConnection);
    engine.loadFromModule("ChengyiManager", "Main");
    // HomePage.activate refreshes all channels. The plugins shortcut bypasses it.
    if (app.arguments().contains(QStringLiteral("--plugins"))) {
        backend.refresh();
        models.refresh();
    }
    return app.exec();
}
