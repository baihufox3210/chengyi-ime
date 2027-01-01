#include "models.h"
#include "modeldownloadtask.h"
#include <optional>

#include <QDesktopServices>
#include <QCoreApplication>
#include <QDir>
#include <QFileInfo>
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
    : QObject(parent), channel_(endpoint), downloadTask_(new ModelDownloadTask(endpoint)) {
    poller_.setInterval(500);
    connect(&poller_, &QTimer::timeout, this, &Models::poll);
    downloadTask_->moveToThread(&downloadThread_);
    connect(&downloadThread_, &QThread::finished, downloadTask_, &QObject::deleteLater);
    connect(downloadTask_, &ModelDownloadTask::finished, this, &Models::finishDownload);
    connect(downloadTask_, &ModelDownloadTask::progress, this,
            [this](double fraction, double speed, int attempt) {
        progress_ = fraction;
        downloadSpeed_ = speed;
        downloadAttempt_ = attempt;
        emit downloadChanged();
    });
    downloadThread_.start();
}

Models::~Models() {
    cancelDownload();
    downloadThread_.quit();
    downloadThread_.wait();
}

void Models::refresh() {
    if (!channel_.deferRefresh([this] { poll(); })) poll();
}

void Models::poll() {
    request(Action::Poll);
}

void Models::use(const QString &path) {
    request(Action::Use, path);
}

void Models::remove(const QString &path) {
    request(Action::Remove, path);
}

void Models::request(Action action, const QString &path) {
    if (pending()) return;
    struct Result {
        std::optional<ModelStatus> status;
        QString version;
        QString failure;
    };
    channel_.run(this, [action, path, dir = userDir(), queryVersion = !connected_](ImeClient *client) {
        Result r;
        // Serialize the fresh status check and deletion against other managers'
        // switches. When the daemon is still loading, neither model is removable.
        std::optional<ModelChangeLock> lock;
        if (action != Action::Poll) {
            lock.emplace(dir);
            if (!lock->locked()) {
                r.failure = QStringLiteral("無法鎖定模型資料夾，請稍後再試或檢查寫入權限");
                return r;
            }
        }
        if (action == Action::Use && !ime_admin_set_model(client, path.toUtf8().constData()))
            r.failure = QString::fromUtf8(ime_admin_error(client));
        r.status = ModelStatus::read(client);
        // Older daemons do not recognize the optional version query.
        if (queryVersion && r.status->connected) {
            ime_admin_version(client, [](void *out, const char *version) {
                *static_cast<QString *>(out) = QString::fromLatin1(version);
            }, &r.version);
        }
        if (action == Action::Remove)
            r.failure = r.status->removeLocal(path, dir);
        return r;
    }, [this, action, path](Result r) {
        if (action == Action::Use && r.failure.isEmpty()) switchTarget_ = path;
        if (r.status) {
            if (!connected_ || !r.status->connected) serviceVersion_ = r.version;
            applyStatus(*r.status);
        }
        emit pendingChanged();
        if (!r.failure.isEmpty()) emit failed(r.failure);
        else if (action == Action::Remove)
            emit notice(QStringLiteral("已刪除 %1").arg(QFileInfo(path).fileName()));
    });
    emit pendingChanged();
}

void Models::applyStatus(const ModelStatus &status) {
    const int before = state_;
    const QString oldError = error_;
    connected_ = status.connected;
    state_ = status.state;
    activePath_ = status.isActive(status.path) ? status.path : QString();
    device_ = status.device;
    error_ = status.error;
    locked_ = status.locked;
    if (state_ == IME_MODEL_LOADING) {
        if (!poller_.isActive()) poller_.start();
    } else {
        poller_.stop();
        if (connected_ && (!switchTarget_.isEmpty() || before == IME_MODEL_LOADING)) {
            if (!error_.isEmpty() && (error_ != oldError || !switchTarget_.isEmpty()))
                emit failed(error_);
            else if (state_ == IME_MODEL_READY && error_.isEmpty() &&
                     (switchTarget_.isEmpty() || status.isActive(switchTarget_)))
                emit notice(QStringLiteral("已切換到「%1」").arg(activeName()));
            switchTarget_.clear();
        }
    }
    if (before != IME_MODEL_LOADING || state_ != IME_MODEL_LOADING) scan();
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
            const bool wrongSize = e && f.size() != e->size;
            if (e && !wrongSize) known.insert(QLatin1String(e->file));
            local.append(QVariantMap{
                {"path", path},
                {"name", e ? QString::fromUtf8(e->title) : f.completeBaseName()},
                {"file", f.fileName()},
                {"size", f.size()},
                {"system", key != mine},
                {"active", canonical(path) == active},
                {"wrongSize", wrongSize},
            });
        }
    }

    QVariantList catalog;
    for (const auto &c : kCatalog) {
        const QString file = QString::fromUtf8(c.file);
        const QFileInfo personal(QDir(userDir()).filePath(file));
        const bool existing = personal.exists() || personal.isSymLink();
        catalog.append(QVariantMap{
            {"file", file},
            {"title", QString::fromUtf8(c.title)},
            {"detail", QString::fromUtf8(c.detail)},
            {"size", c.size},
            {"installed", known.contains(file)},
            {"personal", existing},
            {"wrongSize", personal.isFile() && personal.size() != c.size},
            {"replaceable", personal.isFile() && !personal.isSymLink() &&
                            canonical(personal.absoluteFilePath()) != active},
        });
    }
    if (local_ == local && catalog_ == catalog) return;
    local_ = std::move(local);
    catalog_ = std::move(catalog);
    emit listChanged();
}

void Models::download(const QString &file, bool replace) {
    if (!downloading_.isEmpty()) return;
    const CatalogItem *entry = byFile(file);
    if (!entry) return;

    downloadCancelled_ = std::make_shared<std::atomic_bool>(false);
    downloading_ = file;
    retryFile_.clear();
    downloadError_.clear();
    progress_ = 0;
    downloadSpeed_ = 0;
    downloadAttempt_ = 1;
    emit downloadChanged();

    QMetaObject::invokeMethod(downloadTask_, [task = downloadTask_, dir = userDir(), entry, file,
                                             replace, cancelled = downloadCancelled_] {
        task->start(QUrl(QString::fromLatin1(entry->repo) + file), dir, file, entry->size,
                    entry->sha256, replace, cancelled);
    }, Qt::QueuedConnection);
}

void Models::finishDownload(bool saved, const QString &failure) {
    const auto *entry = byFile(downloading_);
    if (!failure.isEmpty()) retryFile_ = downloading_;
    downloadError_ = failure;
    downloading_.clear();
    downloadCancelled_.reset();
    progress_ = 0;
    downloadSpeed_ = 0;
    downloadAttempt_ = 1;
    emit downloadChanged();
    scan();
    if (saved && entry)
        emit notice(QStringLiteral("已下載「%1」").arg(QString::fromUtf8(entry->title)));
    else if (!failure.isEmpty())
        emit failed(failure);
}

void Models::cancelDownload() {
    if (!downloadCancelled_) return;
    downloadCancelled_->store(true);
    QMetaObject::invokeMethod(downloadTask_, &ModelDownloadTask::cancel, Qt::QueuedConnection);
}

void Models::openFolder() {
    const QString dir = userDir();
    QDir().mkpath(dir);
    QDesktopServices::openUrl(QUrl::fromLocalFile(dir));
}
