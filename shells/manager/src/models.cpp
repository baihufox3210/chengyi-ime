#include "models.h"

#include <QDesktopServices>
#include <QCoreApplication>
#include <QDir>
#include <QFileInfo>
#include <QNetworkReply>
#include <QNetworkRequest>
#include <QSet>
#include <QStandardPaths>
#include <QUrl>
#include <QVariantMap>
#include <array>

namespace {

constexpr auto kRepoDi = "https://huggingface.co/baihufox/chengyi-di/resolve/"
                         "2be7348f6615f973af769b45f7f85d08d032c78f/";
constexpr auto kRepoLan = "https://huggingface.co/baihufox/chengyi-lan/resolve/"
                          "63ba3b4a1c76da3fdd767452b6083ceb09a027ac/";

QString canonical(const QString &path) {
    const QString c = QFileInfo(path).canonicalFilePath();
    return c.isEmpty() ? path : c;
}

}

struct CatalogItem {
    const char *repo;
    const char *file;
    const char *title;
    const char *detail;
    qint64 size;
    const char *sha256;
};

static const std::array<CatalogItem, 5> kCatalog{{
    {kRepoDi, "chengyi-di-Q4_K_M.gguf", "滴 chengyi-di · Q4_K_M", "速度最快、最省記憶體，套件內建的版本",
     15058272, "407844af936a89a8d9d946112878046c753ab2272b640fe9d60f93417df440a3"},
    {kRepoDi, "chengyi-di-Q8_0.gguf", "滴 chengyi-di · Q8_0", "比 Q4_K_M 更接近原始精度，大 7 MB",
     21982048, "b050f3cc1fb6e078c6954a990cc55844200e8535f4a9bbae507c37d20255f954"},
    {kRepoLan, "chengyi-lan-Q4_K_M.gguf", "瀾 chengyi-lan · Q4_K_M", "書面語與幽靈文字較準，記憶體多約 300 MB",
     171187872, "e38f243c6f6549a914bfbad6db95a6060ff729b035e51247b4a14c0e4d7d64f2"},
    {kRepoLan, "chengyi-lan-Q8_0.gguf", "瀾 chengyi-lan · Q8_0", "比 Q4_K_M 更接近原始精度，稍慢",
     282865312, "106fdc6afa1cada5dc9c57ce16e10a2365d187c1a9169de6b158652aaf27f83e"},
    {kRepoLan, "chengyi-lan-BF16.gguf", "瀾 chengyi-lan · BF16", "原始精度，最慢、最占記憶體",
     530529952, "f40f4fa2a19b63a428d8981c236bd16393bb53927855508b5bdfe77f353df13e"},
}};

static const CatalogItem *identify(const QFileInfo &file) {
    const bool bundled = file.fileName() == QLatin1String("model.gguf");
    for (const auto &c : kCatalog)
        if (file.fileName() == QLatin1String(c.file) || (bundled && file.size() == c.size))
            return &c;
    return nullptr;
}

static const CatalogItem *byFile(const QString &file) {
    for (const auto &c : kCatalog)
        if (QLatin1String(c.file) == file) return &c;
    return nullptr;
}

Models::Models(const char *endpoint, QObject *parent)
    : QObject(parent), client_(ime_client_new(endpoint)) {
    poller_.setInterval(500);
    connect(&poller_, &QTimer::timeout, this, &Models::poll);
}

Models::~Models() {
    if (reply_) {
        reply_->disconnect(this);
        reply_->abort();
    }
    if (part_.isOpen()) {
        part_.close();
        part_.remove();
    }
    ime_client_free(client_);
}

void Models::onStatus(void *user, const char *path, uint32_t state, const char *device,
                      const char *error, int locked) {
    auto *self = static_cast<Models *>(user);
    self->activePath_ = QString::fromUtf8(path);
    self->state_ = static_cast<int>(state);
    self->device_ = QString::fromUtf8(device);
    self->error_ = QString::fromUtf8(error);
    self->locked_ = locked != 0;
}

void Models::refresh() {
    poll();
    scan();
}

void Models::poll() {
    const int before = state_;
    const QString oldError = error_;
    connected_ = ime_admin_model_status(client_, onStatus, this) != 0;
    if (!connected_) {
        state_ = IME_MODEL_DISABLED;
        activePath_.clear();
        device_.clear();
        error_.clear();
    }
    if (state_ == IME_MODEL_LOADING) {
        if (!poller_.isActive()) poller_.start();
    } else {
        poller_.stop();
        if (before == IME_MODEL_LOADING) {
            if (!error_.isEmpty() && error_ != oldError)
                emit failed(error_);
            else if (state_ == IME_MODEL_READY)
                emit notice(QStringLiteral("已切換到「%1」").arg(activeName()));
            scan();
        }
    }
    emit statusChanged();
}

QString Models::userDir() const {
#ifdef Q_OS_WIN
    const auto local = qEnvironmentVariable("LOCALAPPDATA", QDir::homePath());
    return QDir(local).filePath(QStringLiteral("chengyi-ime/models"));
#else
    return QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation) +
           QStringLiteral("/chengyi-ime/models");
#endif
}

QString Models::activeName() const {
    if (activePath_.isEmpty()) return {};
    const QFileInfo info(activePath_);
    if (const CatalogItem *e = identify(info)) return QString::fromUtf8(e->title);
    return info.completeBaseName();
}

void Models::scan() {
    const QString mine = canonical(userDir());
    const QString active = activePath_.isEmpty() ? QString() : canonical(activePath_);
    QStringList dirs{userDir()};
#ifdef Q_OS_WIN
    dirs.append(QCoreApplication::applicationDirPath() + QStringLiteral("/models"));
#else
    for (const QString &d : QStandardPaths::standardLocations(QStandardPaths::GenericDataLocation))
        dirs.append(d + QStringLiteral("/chengyi-ime/models"));
#endif

    QVariantList local;
    QSet<QString> seen;
    QSet<QString> known;
    for (const QString &dir : dirs) {
        const QString key = canonical(dir);
        if (seen.contains(key)) continue;
        seen.insert(key);
        const auto files = QDir(dir).entryInfoList({QStringLiteral("*.gguf")}, QDir::Files, QDir::Name);
        for (const QFileInfo &f : files) {
            const CatalogItem *e = identify(f);
            const QString path = f.absoluteFilePath();
            if (e) known.insert(QLatin1String(e->file));
            local.append(QVariantMap{
                {"path", path},
                {"name", e ? QString::fromUtf8(e->title) : f.completeBaseName()},
                {"file", f.fileName()},
                {"size", f.size()},
                {"system", key != mine},
                {"active", canonical(path) == active},
            });
        }
    }

    QVariantList catalog;
    for (const auto &c : kCatalog) {
        catalog.append(QVariantMap{
            {"file", QString::fromUtf8(c.file)},
            {"title", QString::fromUtf8(c.title)},
            {"detail", QString::fromUtf8(c.detail)},
            {"size", c.size},
            {"installed", known.contains(QLatin1String(c.file))},
        });
    }
    local_ = local;
    catalog_ = catalog;
    emit listChanged();
}

bool Models::use(const QString &path) {
    const QByteArray utf8 = path.toUtf8();
    if (!ime_admin_set_model(client_, utf8.constData())) {
        emit failed(QString::fromUtf8(ime_admin_error(client_)));
        return false;
    }
    poll();
    return true;
}

bool Models::remove(const QString &path) {
    const QFileInfo info(path);
    if (canonical(info.absolutePath()) != canonical(userDir())) {
        emit failed(QStringLiteral("只能刪除個人資料夾裡的模型"));
        return false;
    }
    if (!activePath_.isEmpty() && canonical(path) == canonical(activePath_)) {
        emit failed(QStringLiteral("正在使用的模型不能刪除，請先切換到其他模型"));
        return false;
    }
    if (!QFile::remove(path)) {
        emit failed(QStringLiteral("無法刪除 %1").arg(info.fileName()));
        return false;
    }
    emit notice(QStringLiteral("已刪除 %1").arg(info.fileName()));
    scan();
    return true;
}

void Models::download(const QString &file) {
    if (!downloading_.isEmpty()) return;
    const CatalogItem *entry = byFile(file);
    if (!entry) return;

    const QString dir = userDir();
    if (!QDir().mkpath(dir)) {
        emit failed(QStringLiteral("無法建立資料夾 %1").arg(dir));
        return;
    }
    part_.setFileName(dir + QLatin1Char('/') + file + QStringLiteral(".part"));
    if (!part_.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
        emit failed(QStringLiteral("無法寫入 %1").arg(part_.fileName()));
        return;
    }
    hash_.reset();
    downloading_ = file;
    progress_ = 0;
    emit downloadChanged();

    QNetworkRequest request(QUrl(QString::fromLatin1(entry->repo) + file));
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute,
                         QNetworkRequest::NoLessSafeRedirectPolicy);
    reply_ = network_.get(request);
    const qint64 expected = entry->size;
    connect(reply_, &QNetworkReply::readyRead, this, [this] {
        const QByteArray chunk = reply_->readAll();
        hash_.addData(chunk);
        part_.write(chunk);
    });
    connect(reply_, &QNetworkReply::downloadProgress, this, [this, expected](qint64 got, qint64 total) {
        progress_ = static_cast<double>(got) / static_cast<double>(total > 0 ? total : expected);
        emit downloadChanged();
    });
    connect(reply_, &QNetworkReply::finished, this, &Models::finishDownload);
}

void Models::finishDownload() {
    if (!reply_) return;
    const QByteArray rest = reply_->readAll();
    hash_.addData(rest);
    part_.write(rest);
    part_.close();

    const auto error = reply_->error();
    const QString reason = reply_->errorString();
    reply_->deleteLater();
    reply_ = nullptr;

    const CatalogItem *entry = byFile(downloading_);

    const QString partPath = part_.fileName();
    const QString finalPath = partPath.chopped(5);
    if (error == QNetworkReply::OperationCanceledError) {
        QFile::remove(partPath);
    } else if (error != QNetworkReply::NoError) {
        QFile::remove(partPath);
        emit failed(QStringLiteral("下載失敗：%1").arg(reason));
    } else if (!entry || hash_.result().toHex() != QByteArray(entry->sha256)) {
        QFile::remove(partPath);
        emit failed(QStringLiteral("下載的檔案校驗不符，已刪除"));
    } else {
        QFile::remove(finalPath);
        if (QFile::rename(partPath, finalPath))
            emit notice(QStringLiteral("已下載「%1」").arg(QString::fromUtf8(entry->title)));
        else
            emit failed(QStringLiteral("無法儲存 %1").arg(finalPath));
    }
    stopDownload();
    scan();
}

void Models::stopDownload() {
    downloading_.clear();
    progress_ = 0;
    emit downloadChanged();
}

void Models::cancelDownload() {
    if (reply_) reply_->abort();
}

void Models::openFolder() {
    const QString dir = userDir();
    QDir().mkpath(dir);
    QDesktopServices::openUrl(QUrl::fromLocalFile(dir));
}
