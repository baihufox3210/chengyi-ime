#pragma once

#include <QElapsedTimer>
#include <QObject>
#include <QTimer>
#include <QUrl>
#include <atomic>
#include <memory>

class ModelDownload;
class QNetworkAccessManager;
class QNetworkReply;

// The network reply and staged file both belong to the worker thread.
class ModelDownloadTask : public QObject {
    Q_OBJECT

public:
    explicit ModelDownloadTask(const char *endpoint);
    ~ModelDownloadTask() override;

    void start(const QUrl &url, const QString &dir, const QString &file, qint64 size,
               QByteArray hash, bool replace, std::shared_ptr<std::atomic_bool> cancelled);
    void cancel();

signals:
    void progress(double fraction, double bytesPerSecond, int attempt);
    void finished(bool saved, const QString &error);

private:
    void beginAttempt();
    bool readReply();
    void replyFinished();
    void publishProgress();
    void finish(bool saved, const QString &error = {});
    QString replacementError() const;

    QByteArray endpoint_;
    QNetworkAccessManager *network_ = nullptr;
    QNetworkReply *reply_ = nullptr;
    QTimer retry_{this};
    QTimer progressTimer_{this};
    QElapsedTimer sample_;
    QUrl url_;
    QString dir_;
    QString path_;
    QByteArray hash_;
    std::shared_ptr<std::atomic_bool> cancelled_;
    std::unique_ptr<ModelDownload> file_;
    QString writeError_;
    bool replace_ = false;
    int attempt_ = 0;
    qint64 size_ = 0;
    qint64 received_ = 0;
    qint64 sampledBytes_ = 0;
};
