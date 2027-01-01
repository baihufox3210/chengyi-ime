#include "releaseupdate.h"

#include <QDateTime>
#include <QDir>
#include <QFile>
#include <QNetworkAccessManager>
#include <QNetworkReply>
#include <QNetworkRequest>
#include <QRegularExpression>
#include <QStandardPaths>
#include <QSysInfo>
#include <QVersionNumber>

namespace {

constexpr int kStallTimeoutMs = 30'000;
constexpr auto kDirectoryPrefix = "chengyi-setup-";
constexpr qint64 kMaxChecksums = 64 * 1024;
constexpr qint64 kMaxInstaller = 1024LL * 1024 * 1024;

QByteArray digestOf(const QByteArray &sums, const QByteArray &name) {
    for (const auto &line : sums.split('\n')) {
        const auto fields = line.simplified().split(' ');
        static const QRegularExpression sha256(QStringLiteral("^[0-9a-fA-F]{64}$"));
        if (fields.size() == 2 && fields[1] == name &&
            sha256.match(QString::fromLatin1(fields[0])).hasMatch()) return fields[0].toLower();
    }
    return {};
}

QString downloadRoot() {
    const auto cache = QStandardPaths::writableLocation(QStandardPaths::CacheLocation);
    return cache.isEmpty() ? QString() : QDir(cache).filePath(QStringLiteral("updates"));
}

// The installer closes the manager while running. Windows keeps its executable
// in use, so leave the marker for the next cleanup if the file cannot be removed.
void removeOldDownloads() {
    const auto root = downloadRoot();
    if (root.isEmpty()) return;
    const auto old = QDateTime::currentDateTime().addSecs(-3600);
    const QDir downloads(root);
    for (const auto &entry : downloads.entryInfoList({QLatin1String(kDirectoryPrefix) + u'*'},
                                                     QDir::Dirs | QDir::NoSymLinks)) {
        const QDir dir(entry.filePath());
        const QFileInfo marker(dir.filePath(QStringLiteral(".chengyi-update")));
        if (!marker.isFile() || marker.isSymLink() || marker.lastModified() >= old) continue;
        QLockFile lock(dir.filePath(QStringLiteral("download.lock")));
        lock.setStaleLockTime(0);
        if (!lock.tryLock()) continue;
        const auto exe = dir.filePath(ReleaseUpdate::installerName());
        if (QFile::exists(exe) && !QFile::remove(exe)) continue;
        QFile::remove(marker.filePath());
        lock.unlock();
        downloads.rmdir(entry.fileName());
    }
}

}

ReleaseUpdate::ReleaseUpdate(const QUrl &releases, const QString &installed, QObject *parent)
    : QObject(parent), releases_(releases), installed_(installed) {
    network_ = new QNetworkAccessManager(this);
    connect(&installer_, &QProcess::errorOccurred, this, [this](QProcess::ProcessError error) {
        if (error == QProcess::FailedToStart) finish({}, QStringLiteral("無法啟動安裝程式。"));
    });
    // The installer closes this window once it was allowed to run, so getting here means it stopped early.
    connect(&installer_, &QProcess::finished, this, [this](int code) {
        if (code == 0) emit status(QStringLiteral("新版已安裝，請重新開啟管理工具。"));
        finish({}, code == 0 ? QString() : QStringLiteral("安裝已取消或未完成，可以再試一次。"));
    });
}

ReleaseUpdate::~ReleaseUpdate() {
    installer_.disconnect(this);
    if (installer_.state() == QProcess::NotRunning) return;
    // Leave a running installer and its file alone.
    if (directory_) directory_->setAutoRemove(false);
}

QString ReleaseUpdate::installerName() {
    const auto arch = QSysInfo::buildCpuArchitecture() == QLatin1String("arm64") ? "arm64" : "x64";
    return QStringLiteral("chengyi-ime-windows-%1-setup.exe").arg(QLatin1String(arch));
}

void ReleaseUpdate::setState(State state) {
    if (state_ == state) return;
    state_ = state;
    emit stateChanged();
}

void ReleaseUpdate::check() {
    if (state_ != State::Idle) return;
    setState(State::Checking);
    removeOldDownloads();
    findRelease();
}

void ReleaseUpdate::install() {
    if (state_ != State::Idle) return;
    setState(State::Preparing);
    emit status(QStringLiteral("正在檢查 GitHub 正式版…"));
    findRelease();
}

void ReleaseUpdate::finish(const QString &tag, const QString &error) {
    const bool checking = state_ == State::Checking;
    file_.reset();
    downloadLock_.reset();
    directory_.reset();
    setState(State::Idle);
    if (checking) emit checked(tag, error);
    else if (!error.isEmpty()) emit installFailed(error);
}

QNetworkReply *ReleaseUpdate::get(const QUrl &url, bool followRedirects) {
    QNetworkRequest request(url);
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute,
                         followRedirects ? QNetworkRequest::NoLessSafeRedirectPolicy
                                         : QNetworkRequest::ManualRedirectPolicy);
    request.setTransferTimeout(kStallTimeoutMs);
    return network_->get(request);
}

void ReleaseUpdate::findRelease() {
    auto *reply = get(QUrl(releases_.toString() + QStringLiteral("/latest")), false);
    connect(reply, &QNetworkReply::finished, this, [this, reply] {
        reply->deleteLater();
        if (reply->error() != QNetworkReply::NoError) {
            finish({}, QStringLiteral("無法連線到 GitHub，請稍後再試。"));
            return;
        }
        const auto target = reply->attribute(QNetworkRequest::RedirectionTargetAttribute).toUrl();
        const auto tag = reply->url().resolved(target).path().section(u'/', -1);
        static const QRegularExpression version(QStringLiteral(R"(^v[0-9]+\.[0-9]+\.[0-9]+$)"));
        if (!version.match(tag).hasMatch()) {
            finish({}, QStringLiteral("無法辨識正式版版本號。"));
        } else if (QVersionNumber::fromString(tag.sliced(1)) <= QVersionNumber::fromString(installed_)) {
            if (state_ == State::Preparing) emit status(QStringLiteral("目前安裝的已是最新版本。"));
            finish({}, {});
        } else {
            readChecksums(tag);
        }
    });
}

void ReleaseUpdate::readChecksums(const QString &tag) {
    auto *reply = get(QUrl(releases_.toString() + QStringLiteral("/download/%1/SHA256SUMS").arg(tag)), true);
    connect(reply, &QNetworkReply::finished, this, [this, reply, tag] {
        reply->deleteLater();
        if (reply->error() != QNetworkReply::NoError) {
            finish({}, QStringLiteral("無法取得安裝檔校驗碼。"));
            return;
        }
        const auto sums = reply->read(kMaxChecksums);
        const auto name = installerName().toLatin1();
        const auto digest = digestOf(sums, name);
        if (state_ == State::Checking && !sums.contains(name) &&
            !digestOf(sums, "chengyi-ime-x86_64.pkg.tar.zst").isEmpty()) {
            // Stable releases currently ship only the Arch package.
            finish({}, {});
        } else if (digest.isEmpty()) {
            finish({}, QStringLiteral("%1 還沒有 Windows 安裝檔。").arg(tag));
        } else if (state_ == State::Checking) {
            finish(tag, {});
        } else {
            download(tag, digest);
        }
    });
}

void ReleaseUpdate::download(const QString &tag, const QByteArray &digest) {
    const auto root = downloadRoot();
    if (root.isEmpty() || !QDir().mkpath(root)) {
        finish({}, QStringLiteral("無法建立更新目錄。"));
        return;
    }
    directory_ = std::make_unique<QTemporaryDir>(QDir(root).filePath(QLatin1String(kDirectoryPrefix)));
    if (!directory_->isValid()) {
        finish({}, QStringLiteral("無法建立更新暫存目錄。"));
        return;
    }
    downloadLock_ = std::make_unique<QLockFile>(directory_->filePath(QStringLiteral("download.lock")));
    QFile marker(directory_->filePath(QStringLiteral(".chengyi-update")));
    file_ = std::make_unique<QFile>(directory_->filePath(installerName()));
    if (!downloadLock_->tryLock() || !marker.open(QIODevice::NewOnly | QIODevice::WriteOnly) ||
        !file_->open(QIODevice::WriteOnly)) {
        marker.close();
        finish({}, QStringLiteral("無法建立更新暫存檔，請檢查可用空間。"));
        return;
    }
    setState(State::Downloading);
    emit status(QStringLiteral("正在下載 %1…").arg(tag));
    auto *reply = get(QUrl(releases_.toString() + QStringLiteral("/download/%1/%2").arg(tag, installerName())), true);
    reply->setReadBufferSize(1024 * 1024);
    auto hash = std::make_shared<QCryptographicHash>(QCryptographicHash::Sha256);
    auto written = std::make_shared<bool>(true);
    const auto store = [this, reply, hash, written] {
        const auto chunk = reply->readAll();
        hash->addData(chunk);
        *written = *written && file_->size() + chunk.size() <= kMaxInstaller && file_->write(chunk) == chunk.size();
        return *written;
    };
    connect(reply, &QNetworkReply::readyRead, this, [reply, store] {
        if (!store()) reply->abort();
    });
    connect(reply, &QNetworkReply::downloadProgress, this, [this, tag, shown = -1](qint64 received, qint64 total) mutable {
        const int percent = total > 0 ? static_cast<int>(received * 100 / total) : 0;
        if (percent == shown) return;
        shown = percent;
        emit status(QStringLiteral("正在下載 %1（%2%），請保持視窗開啟。").arg(tag).arg(percent));
    });
    connect(reply, &QNetworkReply::finished, this, [this, reply, store, hash, written, digest, tag] {
        reply->deleteLater();
        if (*written && reply->error() != QNetworkReply::NoError) {
            finish({}, QStringLiteral("安裝檔下載失敗，請檢查網路。"));
        } else if (!*written || !store() || !file_->flush()) {
            finish({}, QStringLiteral("無法儲存安裝檔，請檢查可用空間。"));
        } else if (hash->result().toHex() != digest) {
            finish({}, QStringLiteral("安裝檔校驗失敗，已停止更新。"));
        } else {
            file_->close();
            launch(tag);
        }
    });
}

void ReleaseUpdate::launch(const QString &tag) {
    setState(State::Installing);
    emit status(QStringLiteral("即將安裝 %1，請在系統授權視窗確認。完成後會重新開啟這個視窗。").arg(tag));
    installer_.setWorkingDirectory(directory_->path());
    installer_.start(file_->fileName(), {QStringLiteral("/SILENT"), QStringLiteral("/NORESTART"),
                                         QStringLiteral("/RELAUNCH=1")});
}
