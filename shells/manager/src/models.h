#pragma once

#include <atomic>
#include <memory>
#include <QObject>
#include <QString>
#include <QThread>
#include <QTimer>
#include <QVariantList>
#include <QtQml/qqmlregistration.h>

#include "adminchannel.h"
#include "modelstatus.h"

class ModelDownloadTask;

class Models : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("Provided by the manager")
    Q_PROPERTY(bool pending READ pending NOTIFY pendingChanged)
    Q_PROPERTY(bool connected READ connected NOTIFY statusChanged)
    Q_PROPERTY(QString serviceVersion READ serviceVersion NOTIFY statusChanged)
    Q_PROPERTY(int state READ state NOTIFY statusChanged)
    Q_PROPERTY(QString activePath READ activePath NOTIFY statusChanged)
    Q_PROPERTY(QString activeName READ activeName NOTIFY statusChanged)
    Q_PROPERTY(QString device READ device NOTIFY statusChanged)
    Q_PROPERTY(QString error READ error NOTIFY statusChanged)
    Q_PROPERTY(bool locked READ locked NOTIFY statusChanged)
    Q_PROPERTY(QVariantList local READ local NOTIFY listChanged)
    Q_PROPERTY(QVariantList catalog READ catalog NOTIFY listChanged)
    Q_PROPERTY(QString downloading READ downloading NOTIFY downloadChanged)
    Q_PROPERTY(double progress READ progress NOTIFY downloadChanged)
    Q_PROPERTY(double downloadSpeed READ downloadSpeed NOTIFY downloadChanged)
    Q_PROPERTY(int downloadAttempt READ downloadAttempt NOTIFY downloadChanged)
    Q_PROPERTY(QString retryFile READ retryFile NOTIFY downloadChanged)
    Q_PROPERTY(QString downloadError READ downloadError NOTIFY downloadChanged)

public:
    explicit Models(const char *endpoint = nullptr, QObject *parent = nullptr);
    ~Models() override;

    bool pending() const { return channel_.busy(); }
    bool connected() const { return connected_; }
    QString serviceVersion() const { return serviceVersion_; }
    int state() const { return state_; }
    QString activePath() const { return activePath_; }
    QString activeName() const;
    QString device() const { return device_; }
    QString error() const { return error_; }
    bool locked() const { return locked_; }
    QVariantList local() const { return local_; }
    QVariantList catalog() const { return catalog_; }
    QString downloading() const { return downloading_; }
    double progress() const { return progress_; }
    double downloadSpeed() const { return downloadSpeed_; }
    int downloadAttempt() const { return downloadAttempt_; }
    QString retryFile() const { return retryFile_; }
    QString downloadError() const { return downloadError_; }

    Q_INVOKABLE void refresh();
    Q_INVOKABLE void use(const QString &path);
    Q_INVOKABLE void remove(const QString &path);
    Q_INVOKABLE void download(const QString &file, bool replace = false);
    Q_INVOKABLE void cancelDownload();
    Q_INVOKABLE void openFolder();

signals:
    void pendingChanged();
    void statusChanged();
    void listChanged();
    void downloadChanged();
    void failed(const QString &message);
    void notice(const QString &message);

private:
    void applyStatus(const ModelStatus &status);
    enum class Action { Poll, Use, Remove };
    void request(Action action, const QString &path = {});
    void poll();
    void scan();
    QString userDir() const;
    void finishDownload(bool saved, const QString &failure);

    AdminChannel channel_;
    QTimer poller_;
    bool connected_ = false;
    int state_ = IME_MODEL_DISABLED;
    QString serviceVersion_;
    QString activePath_;
    QString switchTarget_;
    QString device_;
    QString error_;
    bool locked_ = false;
    QVariantList local_;
    QVariantList catalog_;

    QThread downloadThread_;
    ModelDownloadTask *downloadTask_;
    std::shared_ptr<std::atomic_bool> downloadCancelled_;
    QString downloading_;
    QString retryFile_;
    QString downloadError_;
    double progress_ = 0;
    double downloadSpeed_ = 0;
    int downloadAttempt_ = 1;
};
