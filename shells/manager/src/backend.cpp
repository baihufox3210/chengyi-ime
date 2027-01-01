#include "backend.h"

#ifndef Q_OS_WIN
#include <QDBusConnection>
#include <QDBusMessage>
#include <QDBusPendingReply>
#include <QDBusVariant>
#endif
#include <QDesktopServices>
#include <QDir>
#include <QFile>
#include <QGuiApplication>
#include <QRegularExpression>
#include <QSettings>
#include <QStandardPaths>
#include <QStyleHints>
#include <QUrl>
#include <QVariantMap>

namespace {

constexpr auto kLastUpdateCheck = "updates/lastSuccessfulCheck";

#ifndef Q_OS_WIN
void prepareUpdateProcess(QProcess &process) {
    auto env = QProcessEnvironment::systemEnvironment();
    env.insert("PATH", "/usr/bin");
    env.remove("BASH_ENV");
    process.setProcessEnvironment(env);
    process.setStandardErrorFile(QProcess::nullDevice());
}

bool startUpdateScript(QProcess &process, bool checkOnly, bool probe = false) {
    QFile script(QStringLiteral(":/update.sh"));
    if (!script.open(QIODevice::ReadOnly)) return false;
    prepareUpdateProcess(process);
    QStringList args{"-c", QString::fromUtf8(script.readAll()), "chengyi-update"};
    if (checkOnly) args.append({"--check", "--report-installed"});
    if (probe) args.append("--probe");
    process.start("/usr/bin/bash", args);
    return true;
}
#endif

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
    : QObject(parent),
#ifdef Q_OS_WIN
      release_(QUrl(QStringLiteral("https://github.com/baihufox3210/chengyi-ime/releases")),
               QStringLiteral(CHENGYI_VERSION)),
#endif
      wordsChannel_(endpoint), pluginsChannel_(endpoint) {
    lastUpdateCheck_ = QSettings().value(kLastUpdateCheck).toDateTime();
#ifdef Q_OS_WIN
    installedVersion_ = QStringLiteral(CHENGYI_VERSION);
    connect(&release_, &ReleaseUpdate::stateChanged, this, &Backend::updateChanged);
    connect(&release_, &ReleaseUpdate::checked, this, [this](const QString &tag, const QString &error) {
        updateCheckError_ = error;
        if (error.isEmpty()) updateStatus_.clear();
        if (error.isEmpty()) {
            availableVersion_ = tag;
            lastUpdateCheck_ = QDateTime::currentDateTime();
            QSettings().setValue(kLastUpdateCheck, lastUpdateCheck_);
        }
        emit updateChanged();
    });
    connect(&release_, &ReleaseUpdate::status, this, [this](const QString &message) {
        updateStatus_ = message;
        emit updateChanged();
    });
    connect(&release_, &ReleaseUpdate::installFailed, this, [this](const QString &message) {
        updateStatus_ = message;
        emit updateChanged();
        emit failed(message);
    });
#else
    constexpr auto reloadPendingKey = "updates/reloadPending";
    constexpr int installedButReloadFailed = 4;
    reloadPending_ = QSettings().value(reloadPendingKey, false).toBool();
    if (reloadPending_) updateStatus_ = QStringLiteral("新版已安裝，請重新載入輸入法。");
    connect(&updater_, &QProcess::stateChanged, this, &Backend::updateChanged);
    connect(&updater_, &QProcess::readyReadStandardOutput, this, [this] {
        while (updater_.canReadLine()) {
            updateStatus_ = QString::fromUtf8(updater_.readLine()).trimmed();
        }
        emit updateChanged();
    });
    connect(&updater_, &QProcess::errorOccurred, this, [this](QProcess::ProcessError error) {
        updateStatus_ = QStringLiteral("更新程式無法啟動或意外中止。");
        emit updateChanged();
        if (error == QProcess::FailedToStart) emit failed(updateStatus_);
    });
    connect(&updater_, &QProcess::finished, this, [this, reloadPendingKey](int code, QProcess::ExitStatus status) {
        const auto remaining = QString::fromUtf8(updater_.readAllStandardOutput()).trimmed();
        if (!remaining.isEmpty()) updateStatus_ = remaining;
        const bool ok = status == QProcess::NormalExit && code == 0;
        const bool wasPending = reloadPending_;
        if (retryingReload_) {
            if (ok) updateStatus_ = QStringLiteral("輸入法已重新載入。請重新開啟管理工具。");
            reloadPending_ = !ok;
        } else if (status == QProcess::NormalExit && code == installedButReloadFailed) {
            reloadPending_ = true;
        }
        retryingReload_ = false;
        if (wasPending != reloadPending_) QSettings().setValue(reloadPendingKey, reloadPending_);
        if (!ok) emit failed(updateStatus_);
        emit updateChanged();
        checkForUpdates();
    });
    connect(&updateCheck_, &QProcess::stateChanged, this, &Backend::updateChanged);
    connect(&updateCheck_, &QProcess::errorOccurred, this, [this](QProcess::ProcessError error) {
        if (error != QProcess::FailedToStart) return;
        updateCheckError_ = QStringLiteral("無法啟動更新檢查。");
        emit updateChanged();
    });
    connect(&updateCheck_, &QProcess::finished, this, [this](int code, QProcess::ExitStatus status) {
        auto output = QString::fromUtf8(updateCheck_.readAllStandardOutput()).trimmed();
        if (output.startsWith("session-ready\n")) {
            output = output.section(u'\n', 1);
            reloadPending_ = false;
            updateStatus_.clear();
            QSettings().setValue("updates/reloadPending", false);
        }
        if (output.startsWith("installed=")) {
            const auto newline = output.indexOf(u'\n');
            const auto line = newline < 0 ? output : output.left(newline);
            installedVersion_ = line.mid(10).trimmed();
            output = newline < 0 ? QString() : output.mid(newline + 1).trimmed();
        }
        if (status == QProcess::NormalExit && code == 0) {
            static const QRegularExpression tag(QStringLiteral(R"(^v[0-9]+\.[0-9]+\.[0-9]+$)"));
            availableVersion_ = tag.match(output).hasMatch() ? output : QString();
            lastUpdateCheck_ = QDateTime::currentDateTime();
            QSettings().setValue(kLastUpdateCheck, lastUpdateCheck_);
            updateCheckError_.clear();
        } else {
            updateCheckError_ = output.isEmpty() ? QStringLiteral("無法檢查更新。") : output;
        }
        emit updateChanged();
    });
#endif
}

bool Backend::refreshInputSettings() {
    const auto error = loadInputSettings(inputSettingsPath(), inputSettings_);
    if (!error.isEmpty()) {
        emit failed(QStringLiteral("無法讀取輸入設定：%1").arg(error));
        return false;
    }
    emit inputSettingsChanged();
    return true;
}

bool Backend::saveInputSettings(const QString &rightContext, int preeditChars,
                                bool wrongTones, bool typoFixing, int llmIdle, int llmThreads,
                                int gpuLayers, int ghostChars, int pageSize, bool history,
                                bool autoSpace, bool autoCasing, bool autoCorrect) {
    const InputSettings edited{
        .rightContext = rightContext.toLatin1(),
        .preeditChars = preeditChars,
        .wrongTones = wrongTones,
        .typoFixing = typoFixing,
        .llmIdle = llmIdle,
        .llmThreads = llmThreads,
        .gpuLayers = gpuLayers,
        .ghostChars = ghostChars,
        .pageSize = pageSize,
        .history = history,
        .autoSpace = autoSpace,
        .autoCasing = autoCasing,
        .autoCorrect = autoCorrect,
    };
    InputSettings saved;
    const auto error = ::saveInputSettings(inputSettingsPath(), inputSettings_, edited, saved);
    if (!error.isEmpty()) {
        emit failed(QStringLiteral("無法儲存輸入設定：%1").arg(error));
        return false;
    }
    inputSettings_ = saved;
    emit inputSettingsChanged();
    return true;
}

void Backend::setCandidateTheme([[maybe_unused]] const QString &mode) {
#ifndef Q_OS_WIN
    const bool followSystem = mode == QLatin1String("system");
    const QVariantMap config{
        {QStringLiteral("Theme"), mode == QLatin1String("dark")
                                      ? QStringLiteral("chengyi-dark")
                                      : QStringLiteral("chengyi-light")},
        {QStringLiteral("DarkTheme"), QStringLiteral("chengyi-dark")},
        {QStringLiteral("UseDarkTheme"), followSystem ? QStringLiteral("True")
                                                       : QStringLiteral("False")},
    };
    auto message = QDBusMessage::createMethodCall(
        QStringLiteral("org.fcitx.Fcitx5"), QStringLiteral("/controller"),
        QStringLiteral("org.fcitx.Fcitx.Controller1"), QStringLiteral("SetConfig"));
    message << QStringLiteral("fcitx://config/addon/classicui")
            << QVariant::fromValue(QDBusVariant(config));
    auto *watcher = new QDBusPendingCallWatcher(QDBusConnection::sessionBus().asyncCall(message), this);
    connect(watcher, &QDBusPendingCallWatcher::finished, this, [this](QDBusPendingCallWatcher *call) {
        const QDBusPendingReply<> reply = *call;
        call->deleteLater();
        if (reply.isError()) {
            emit failed(QStringLiteral("無法更新候選字主題，請確認 Fcitx5 已啟動後再選一次。"));
        }
    });
#endif
}

void Backend::applyColorScheme(const QString &mode) {
    const auto scheme = mode == QLatin1String("dark")    ? Qt::ColorScheme::Dark
                        : mode == QLatin1String("light") ? Qt::ColorScheme::Light
                                                         : Qt::ColorScheme::Unknown;
    QGuiApplication::styleHints()->setColorScheme(scheme);
}

void Backend::refresh() {
    if (wordsChannel_.deferRefresh([this] { refresh(); })) return;
    struct Result {
        QVariantList list;
        uint32_t total = 0;
        bool ok = false;
        QString error;
    };
    wordsChannel_.run(this, [](ImeClient *client) {
        Result r;
        r.ok = ime_admin_list(client, collect, &r.list, &r.total) != 0;
        if (!r.ok) r.error = QString::fromUtf8(ime_admin_error(client));
        return r;
    }, [this](Result r) {
        connected_ = r.ok;
        words_ = r.ok ? std::move(r.list) : QVariantList{};
        total_ = r.ok ? static_cast<int>(r.total) : 0;
        emit wordsChanged();
        emit busyChanged();
        if (!r.ok) emit failed(r.error);
    });
    emit busyChanged();
}

void Backend::refreshPlugins() {
    if (pluginsChannel_.deferRefresh([this] { refreshPlugins(); })) return;
    struct Result {
        QVariantList list;
        bool ok = false;
        QString error;
    };
    pluginsChannel_.run(this, [](ImeClient *client) {
        Result r;
        r.ok = ime_admin_list_plugins(client, collectPlugin, &r.list) != 0;
        if (!r.ok) r.error = QString::fromUtf8(ime_admin_error(client));
        return r;
    }, [this](Result r) {
        plugins_ = std::move(r.list);
        pluginsAvailable_ = r.ok;
        pluginsError_ = r.error;
        emit pluginsChanged();
    });
}

void Backend::openPluginFolder() {
    const QString data = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
    const QString path = data + QStringLiteral("/chengyi-ime/plugins");
    if (data.isEmpty() || !QDir().mkpath(path) || !QDesktopServices::openUrl(QUrl::fromLocalFile(path))) {
        emit failed(QStringLiteral("無法開啟外掛資料夾"));
    }
}

void Backend::updateWords(std::function<int(ImeClient *)> operation, std::function<void()> onSuccess) {
    if (busy()) return;
    wordsChannel_.run(this, [operation](ImeClient *client) {
        return operation(client) ? QString() : QString::fromUtf8(ime_admin_error(client));
    }, [this, onSuccess](const QString &error) {
        if (!error.isNull()) {
            emit busyChanged();
            emit failed(error);
            return;
        }
        onSuccess();
        refresh();
    });
    emit busyChanged();
}

void Backend::addWord(const QString &zhuyin, const QString &text) {
    updateWords([zhuyin, text](ImeClient *client) {
        return ime_admin_add(client, zhuyin.toUtf8().constData(), text.toUtf8().constData());
    }, [this, zhuyin, text] { emit wordAdded(zhuyin, text); });
}

void Backend::forgetWord(const QString &text) {
    updateWords([text](ImeClient *client) {
        return ime_admin_forget(client, text.toUtf8().constData());
    }, [this, text] { emit notice(QStringLiteral("已忘記「%1」").arg(text)); });
}

void Backend::forgetLearned() {
    updateWords(ime_admin_forget_learned, [this] { emit notice(QStringLiteral("已清除所有已學到的詞")); });
}

void Backend::checkForUpdates() {
    if (updating() || checkingUpdate()) return;
#ifdef Q_OS_WIN
    release_.check();
#else
    if (!startUpdateScript(updateCheck_, true, reloadPending_)) {
        updateCheckError_ = QStringLiteral("無法讀取更新程式。");
        emit updateChanged();
    }
#endif
}

void Backend::updateSoftware() {
    if (updating() || checkingUpdate() || reloadPending_) return;
#ifdef Q_OS_WIN
    release_.install();
#else
    updateStatus_ = QStringLiteral("正在檢查 GitHub 正式版…");
    if (!startUpdateScript(updater_, false)) {
        updateStatus_ = QStringLiteral("無法讀取更新程式。");
        emit updateChanged();
        emit failed(updateStatus_);
    }
#endif
}

void Backend::retryReload() {
#ifndef Q_OS_WIN
    if (updating() || !reloadPending_) return;
    retryingReload_ = true;
    updateStatus_ = QStringLiteral("正在重新載入輸入法。");
    prepareUpdateProcess(updater_);
    updater_.start("/usr/bin/bash", {"/usr/lib/chengyi-ime/reload-session"});
#endif
}

void Backend::clearActivity() {
    updateWords(ime_admin_clear_activity, [this] { emit notice(QStringLiteral("已清除輸入紀錄，保留手動新增的詞")); });
}

void Backend::clearHistory() {
    updateWords(ime_admin_clear_history, [this] { emit notice(QStringLiteral("已清除全部輸入紀錄")); });
}
