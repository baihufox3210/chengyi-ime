#include "modeldownloadtask.h"
#include "modeldownload.h"
#include "modelstatus.h"

#include <QNetworkAccessManager>
#include <QNetworkReply>
#include <QNetworkRequest>

namespace {

constexpr qint64 kReadSize = 256 * 1024;
constexpr int kStallTimeoutMs = 30'000;

bool retryable(QNetworkReply::NetworkError error, int status) {
    return error == QNetworkReply::TimeoutError ||
           error == QNetworkReply::TemporaryNetworkFailureError ||
           error == QNetworkReply::ConnectionRefusedError ||
           error == QNetworkReply::RemoteHostClosedError ||
           error == QNetworkReply::HostNotFoundError ||
           status == 408 || status == 429 || (status >= 500 && status <= 599);
}

}

ModelDownloadTask::ModelDownloadTask(const char *endpoint) : endpoint_(endpoint) {
    retry_.setSingleShot(true);
    retry_.setInterval(1500);
    connect(&retry_, &QTimer::timeout, this, &ModelDownloadTask::beginAttempt);
    progressTimer_.setInterval(500);
    connect(&progressTimer_, &QTimer::timeout, this, &ModelDownloadTask::publishProgress);
}

ModelDownloadTask::~ModelDownloadTask() = default;

void ModelDownloadTask::start(const QUrl &url, const QString &dir, const QString &file, qint64 size,
                              QByteArray hash, bool replace, std::shared_ptr<std::atomic_bool> cancelled) {
    url_ = url;
    dir_ = dir;
    path_ = QDir(dir).filePath(file);
    size_ = size;
    hash_ = std::move(hash);
    replace_ = replace;
    cancelled_ = std::move(cancelled);
    attempt_ = 0;
    if (*cancelled_) {
        finish(false);
        return;
    }
    if (!QDir().mkpath(dir)) {
        finish(false, QStringLiteral("無法建立資料夾 %1").arg(dir));
        return;
    }
    beginAttempt();
}

QString ModelDownloadTask::replacementError() const {
    const QFileInfo target(path_);
    if (target.isSymLink() || (target.exists() && !target.isFile()))
        return QStringLiteral("無法取代 %1").arg(target.fileName());
    if (!target.exists()) return {};
    if (!replace_)
        return QStringLiteral("%1 已在個人資料夾，請重新整理模型清單").arg(target.fileName());

    const auto endpoint = endpoint_.isNull() ? nullptr : endpoint_.constData();
    const std::unique_ptr<ImeClient, decltype(&ime_client_free)> client(ime_client_new(endpoint),
                                                                       ime_client_free);
    const ModelStatus status = ModelStatus::read(client.get());
    if (!status.knowsActiveModel())
        return QStringLiteral("無法確認使用中的模型，請稍後再試");
    if (status.isActive(path_))
        return QStringLiteral("正在使用的模型不能取代，請先切換到其他模型");
    return {};
}

void ModelDownloadTask::beginAttempt() {
    if (*cancelled_) {
        finish(false);
        return;
    }
    const QString failure = replacementError();
    if (!failure.isEmpty()) {
        finish(false, failure);
        return;
    }
    if (*cancelled_) {
        finish(false);
        return;
    }
    file_ = std::make_unique<ModelDownload>(path_, size_, hash_);
    if (!file_->open()) {
        finish(false, QStringLiteral("無法寫入 %1").arg(path_));
        return;
    }

    ++attempt_;
    received_ = 0;
    sampledBytes_ = 0;
    writeError_.clear();
    if (!network_) network_ = new QNetworkAccessManager(this);
    QNetworkRequest request(url_);
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute,
                         QNetworkRequest::NoLessSafeRedirectPolicy);
    request.setTransferTimeout(kStallTimeoutMs);
    reply_ = network_->get(request);
    reply_->setReadBufferSize(kReadSize);
    connect(reply_, &QNetworkReply::readyRead, this, [this] {
        if (!readReply()) reply_->abort();
    });
    connect(reply_, &QNetworkReply::finished, this, &ModelDownloadTask::replyFinished);
    sample_.start();
    progressTimer_.start();
    emit progress(0, 0, attempt_);
}

bool ModelDownloadTask::readReply() {
    const int status = reply_->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
    while (reply_->bytesAvailable() > 0) {
        if (*cancelled_) return false;
        const QByteArray chunk = reply_->read(kReadSize);
        if (chunk.isEmpty()) break;
        if (status >= 300) continue;
        if (!file_->append(chunk)) {
            writeError_ = QStringLiteral("模型寫入失敗或超過預期大小，請檢查可用空間");
            return false;
        }
        received_ += chunk.size();
    }
    return true;
}

void ModelDownloadTask::replyFinished() {
    progressTimer_.stop();
    const auto error = reply_->error();
    const QString reason = reply_->errorString();
    const int status = reply_->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
    if (error == QNetworkReply::NoError && writeError_.isEmpty()) readReply();
    reply_->deleteLater();
    reply_ = nullptr;

    if (*cancelled_) {
        finish(false);
    } else if (!writeError_.isEmpty()) {
        finish(false, writeError_);
    } else if (error != QNetworkReply::NoError || status >= 300) {
        if (attempt_ == 1 && retryable(error, status)) {
            file_.reset();
            emit progress(0, 0, 2);
            retry_.start();
        } else {
            finish(false, QStringLiteral("下載失敗：%1").arg(reason));
        }
    } else if (!file_->complete()) {
        finish(false, QStringLiteral("下載的檔案大小或校驗碼不符"));
    } else {
        publishProgress();
        ModelChangeLock lock(dir_);
        if (!lock.locked()) {
            finish(false, QStringLiteral("無法鎖定模型資料夾，請稍後再試或檢查寫入權限"));
            return;
        }
        const QString failure = replacementError();
        if (*cancelled_) finish(false);
        else if (!failure.isEmpty()) finish(false, failure);
        else if (!file_->commit()) finish(false, QStringLiteral("無法儲存 %1").arg(path_));
        else finish(true);
    }
}

void ModelDownloadTask::publishProgress() {
    const qint64 elapsed = sample_.restart();
    const double speed = 1000.0 * (received_ - sampledBytes_) / qMax(elapsed, qint64(1));
    sampledBytes_ = received_;
    emit progress(static_cast<double>(received_) / size_, speed, attempt_);
}

void ModelDownloadTask::cancel() {
    if (!cancelled_ || !*cancelled_) return;
    if (reply_) reply_->abort();
    else finish(false);
}

void ModelDownloadTask::finish(bool saved, const QString &error) {
    retry_.stop();
    file_.reset();
    cancelled_.reset();
    emit finished(saved, error);
}
