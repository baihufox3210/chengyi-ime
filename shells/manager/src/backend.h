#pragma once

#include <QDateTime>
#include <QObject>
#include <QProcess>
#include <QString>
#include <QVariantList>
#include <QtQml/qqmlregistration.h>

#include "adminchannel.h"
#include "inputsettings.h"
#ifdef Q_OS_WIN
#include "releaseupdate.h"
#endif
#include <functional>

class Backend : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("Provided by the manager")
    Q_PROPERTY(QVariantList words READ words NOTIFY wordsChanged)
    Q_PROPERTY(bool busy READ busy NOTIFY busyChanged)
    Q_PROPERTY(int total READ total NOTIFY wordsChanged)
    Q_PROPERTY(bool connected READ connected NOTIFY wordsChanged)
    Q_PROPERTY(QVariantList plugins READ plugins NOTIFY pluginsChanged)
    Q_PROPERTY(bool pluginsAvailable READ pluginsAvailable NOTIFY pluginsChanged)
    Q_PROPERTY(QString pluginsError READ pluginsError NOTIFY pluginsChanged)
    Q_PROPERTY(QString rightContext READ rightContext NOTIFY inputSettingsChanged)
    Q_PROPERTY(int preeditChars READ preeditChars NOTIFY inputSettingsChanged)
    Q_PROPERTY(int maxPreeditChars READ maxPreeditChars CONSTANT)
    Q_PROPERTY(bool wrongTones READ wrongTones NOTIFY inputSettingsChanged)
    Q_PROPERTY(bool typoFixing READ typoFixing NOTIFY inputSettingsChanged)
    Q_PROPERTY(int llmIdle READ llmIdle NOTIFY inputSettingsChanged)
    Q_PROPERTY(int maxLlmIdle READ maxLlmIdle CONSTANT)
    Q_PROPERTY(int llmThreads READ llmThreads NOTIFY inputSettingsChanged)
    Q_PROPERTY(int maxLlmThreads READ maxLlmThreads CONSTANT)
    Q_PROPERTY(int gpuLayers READ gpuLayers NOTIFY inputSettingsChanged)
    Q_PROPERTY(int maxGpuLayers READ maxGpuLayers CONSTANT)
    Q_PROPERTY(int ghostChars READ ghostChars NOTIFY inputSettingsChanged)
    Q_PROPERTY(int defaultGhostChars READ defaultGhostChars CONSTANT)
    Q_PROPERTY(int maxGhostChars READ maxGhostChars CONSTANT)
    Q_PROPERTY(int pageSize READ pageSize NOTIFY inputSettingsChanged)
    Q_PROPERTY(int maxPageSize READ maxPageSize CONSTANT)
    Q_PROPERTY(QString installedVersion READ installedVersion NOTIFY updateChanged)
    Q_PROPERTY(QDateTime lastUpdateCheck READ lastUpdateCheck NOTIFY updateChanged)
    Q_PROPERTY(QString updateCheckError READ updateCheckError NOTIFY updateChanged)
    Q_PROPERTY(bool reloadPending READ reloadPending NOTIFY updateChanged)
    Q_PROPERTY(bool checkingUpdate READ checkingUpdate NOTIFY updateChanged)
    Q_PROPERTY(QString availableVersion READ availableVersion NOTIFY updateChanged)
    Q_PROPERTY(bool updating READ updating NOTIFY updateChanged)
    Q_PROPERTY(QString updateStatus READ updateStatus NOTIFY updateChanged)
    Q_PROPERTY(bool history READ history NOTIFY inputSettingsChanged)
    Q_PROPERTY(bool autoSpace READ autoSpace NOTIFY inputSettingsChanged)
    Q_PROPERTY(bool autoCasing READ autoCasing NOTIFY inputSettingsChanged)
    Q_PROPERTY(bool autoCorrect READ autoCorrect NOTIFY inputSettingsChanged)

public:
    explicit Backend(const char *endpoint = nullptr, QObject *parent = nullptr);
    bool busy() const { return wordsChannel_.busy(); }

    QVariantList words() const { return words_; }
    int total() const { return total_; }
    bool connected() const { return connected_; }
    QVariantList plugins() const { return plugins_; }
    bool pluginsAvailable() const { return pluginsAvailable_; }
    QString pluginsError() const { return pluginsError_; }
    QString rightContext() const { return QString::fromLatin1(inputSettings_.rightContext); }
    int preeditChars() const { return inputSettings_.preeditChars; }
    int maxPreeditChars() const { return InputSettings::maxPreeditChars; }
    bool wrongTones() const { return inputSettings_.wrongTones; }
    bool typoFixing() const { return inputSettings_.typoFixing; }
    int llmIdle() const { return inputSettings_.llmIdle; }
    int maxLlmIdle() const { return InputSettings::maxLlmIdle; }
    int llmThreads() const { return inputSettings_.llmThreads; }
    int maxLlmThreads() const { return InputSettings::maxLlmThreads; }
    int gpuLayers() const { return inputSettings_.gpuLayers; }
    int maxGpuLayers() const { return InputSettings::maxGpuLayers; }
    int ghostChars() const { return inputSettings_.ghostChars; }
    int defaultGhostChars() const { return InputSettings::defaultGhostChars; }
    int maxGhostChars() const { return InputSettings::maxGhostChars; }
    int pageSize() const { return inputSettings_.pageSize; }
    int maxPageSize() const { return InputSettings::maxPageSize; }
    bool history() const { return inputSettings_.history; }
    bool autoSpace() const { return inputSettings_.autoSpace; }
    bool autoCasing() const { return inputSettings_.autoCasing; }
    bool autoCorrect() const { return inputSettings_.autoCorrect; }

    // The update script installs the Arch package. Windows runs the release's installer.
#ifdef Q_OS_WIN
    bool updating() const { return release_.installing(); }
    bool checkingUpdate() const { return release_.checking(); }
#else
    bool updating() const { return updater_.state() != QProcess::NotRunning; }
    bool checkingUpdate() const { return updateCheck_.state() != QProcess::NotRunning; }
#endif
    QString updateStatus() const { return updateStatus_; }
    QString availableVersion() const { return availableVersion_; }
    QString installedVersion() const { return installedVersion_; }
    QDateTime lastUpdateCheck() const { return lastUpdateCheck_; }
    QString updateCheckError() const { return updateCheckError_; }
    bool reloadPending() const { return reloadPending_; }
    Q_INVOKABLE void checkForUpdates();
    Q_INVOKABLE void retryReload();
    Q_INVOKABLE void updateSoftware();
    Q_INVOKABLE void refresh();
    Q_INVOKABLE void refreshPlugins();
    Q_INVOKABLE void openPluginFolder();
    Q_INVOKABLE void setCandidateTheme(const QString &mode);
    Q_INVOKABLE void applyColorScheme(const QString &mode);
    Q_INVOKABLE void addWord(const QString &zhuyin, const QString &text);
    Q_INVOKABLE void forgetWord(const QString &text);
    Q_INVOKABLE void forgetLearned();
    Q_INVOKABLE void clearActivity();
    Q_INVOKABLE void clearHistory();
    Q_INVOKABLE bool refreshInputSettings();
    Q_INVOKABLE bool saveInputSettings(const QString &rightContext, int preeditChars,
                                       bool wrongTones, bool typoFixing, int llmIdle, int llmThreads,
                                       int gpuLayers, int ghostChars, int pageSize, bool history,
                                       bool autoSpace, bool autoCasing, bool autoCorrect);

signals:
    void diagnosticsRequested();
    void updateChanged();
    void busyChanged();
    void wordAdded(const QString &zhuyin, const QString &text);
    void notice(const QString &message);
    void wordsChanged();
    void pluginsChanged();
    void inputSettingsChanged();
    void failed(const QString &message);

private:
    void updateWords(std::function<int(ImeClient *)> operation, std::function<void()> onSuccess);

#ifdef Q_OS_WIN
    ReleaseUpdate release_;
#else
    QProcess updater_;
    QProcess updateCheck_;
#endif
    QString availableVersion_;
    QString installedVersion_;
    QDateTime lastUpdateCheck_;
    QString updateCheckError_;
    bool reloadPending_ = false;
    bool retryingReload_ = false;
    QString updateStatus_;
    AdminChannel wordsChannel_;
    AdminChannel pluginsChannel_;
    QVariantList words_;
    int total_ = 0;
    bool connected_ = false;
    QVariantList plugins_;
    bool pluginsAvailable_ = false;
    QString pluginsError_;
    InputSettings inputSettings_;
};
