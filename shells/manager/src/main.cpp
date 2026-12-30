#include <QGuiApplication>
#include <QIcon>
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
    return app.exec();
}
