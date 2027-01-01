#pragma once

#include <QCryptographicHash>
#include <QLockFile>
#include <QObject>
#include <QProcess>
#include <QTemporaryDir>
#include <QUrl>
#include <functional>
#include <memory>

class QFile;
class QNetworkAccessManager;
class QNetworkReply;

// Finds the latest release on GitHub and runs its Windows installer.
class ReleaseUpdate : public QObject {
    Q_OBJECT

public:
    ReleaseUpdate(const QUrl &releases, const QString &installed, QObject *parent = nullptr);
    ~ReleaseUpdate() override;

    static QString installerName();
    bool checking() const { return state_ == State::Checking; }
    bool installing() const { return state_ == State::Preparing || state_ == State::Downloading ||
                                     state_ == State::Installing; }
    void check();
    // Checks again, so that the checksum and the installer come from the same release.
    void install();

signals:
    void stateChanged();
    // `tag` is empty when the installed version is current.
    void checked(const QString &tag, const QString &error);
    void status(const QString &message);
    void installFailed(const QString &message);

private:
    enum class State { Idle, Checking, Preparing, Downloading, Installing };

    void setState(State state);
    void findRelease();
    void readChecksums(const QString &tag);
    void download(const QString &tag, const QByteArray &digest, bool allowCache = true);
    void launch(const QString &tag);
    QNetworkReply *get(const QUrl &url, bool followRedirects);
    void finish(const QString &tag, const QString &error);

    QUrl releases_;
    QString installed_;
    State state_ = State::Idle;
    QNetworkAccessManager *network_ = nullptr;
    std::unique_ptr<QTemporaryDir> directory_;
    std::unique_ptr<QLockFile> downloadLock_;
    std::unique_ptr<QFile> file_;
    QProcess installer_;
};
