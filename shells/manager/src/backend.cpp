#include "backend.h"

#include <QDesktopServices>
#include <QDir>
#include <QGuiApplication>
#include <QStandardPaths>
#include <QStyleHints>
#include <QUrl>
#include <QVariantMap>

namespace {

void collect(void *user, const char *zhuyin, const char *text, uint32_t count, int manual) {
    auto *out = static_cast<QVariantList *>(user);
    out->append(QVariantMap{
        {"zhuyin", QString::fromUtf8(zhuyin)},
        {"text", QString::fromUtf8(text)},
        {"count", static_cast<int>(count)},
        {"manual", manual != 0},
    });
}

void collectPlugin(void *user, const char *name, const char *description, uint32_t words,
                   uint32_t phrases, uint32_t abbrevs) {
    auto *out = static_cast<QVariantList *>(user);
    out->append(QVariantMap{
        {"name", QString::fromUtf8(name)},
        {"description", QString::fromUtf8(description)},
        {"words", words},
        {"phrases", phrases},
        {"abbrevs", abbrevs},
    });
}

}

Backend::Backend(const char *endpoint, QObject *parent)
    : QObject(parent), client_(ime_client_new(endpoint)) {}

Backend::~Backend() {
    ime_client_free(client_);
}

void Backend::applyColorScheme(const QString &mode) {
    const auto scheme = mode == QLatin1String("dark")    ? Qt::ColorScheme::Dark
                        : mode == QLatin1String("light") ? Qt::ColorScheme::Light
                                                         : Qt::ColorScheme::Unknown;
    QGuiApplication::styleHints()->setColorScheme(scheme);
}

void Backend::refresh() {
    QVariantList list;
    uint32_t total = 0;
    const bool ok = ime_admin_list(client_, collect, &list, &total) != 0;
    connected_ = ok;
    words_ = ok ? list : QVariantList{};
    total_ = ok ? static_cast<int>(total) : 0;
    emit wordsChanged();
    if (!ok) emit failed(QString::fromUtf8(ime_admin_error(client_)));
}

void Backend::refreshPlugins() {
    plugins_.clear();
    pluginsAvailable_ = ime_admin_list_plugins(client_, collectPlugin, &plugins_) != 0;
    pluginsError_ = pluginsAvailable_ ? QString() : QString::fromUtf8(ime_admin_error(client_));
    emit pluginsChanged();
}

void Backend::openPluginFolder() {
    const QString data = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
    const QString path = data + QStringLiteral("/chengyi-ime/plugins");
    if (data.isEmpty() || !QDir().mkpath(path) || !QDesktopServices::openUrl(QUrl::fromLocalFile(path))) {
        emit failed(QStringLiteral("無法開啟外掛資料夾"));
    }
}

bool Backend::finish(int ok, bool reload) {
    if (!ok) {
        emit failed(QString::fromUtf8(ime_admin_error(client_)));
        return false;
    }
    if (reload) refresh();
    return true;
}

bool Backend::addWord(const QString &zhuyin, const QString &text) {
    return finish(ime_admin_add(client_, zhuyin.toUtf8().constData(), text.toUtf8().constData()), true);
}

bool Backend::forgetWord(const QString &text) {
    return finish(ime_admin_forget(client_, text.toUtf8().constData()), true);
}

bool Backend::forgetLearned() {
    return finish(ime_admin_forget_learned(client_), true);
}

bool Backend::clearHistory() {
    return finish(ime_admin_clear_history(client_), true);
}
