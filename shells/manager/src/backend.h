#pragma once

#include <QObject>
#include <QString>
#include <QVariantList>
#include <QtQml/qqmlregistration.h>

extern "C" {
#include "ime_client.h"
}

class Backend : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("Provided by the manager")
    Q_PROPERTY(QVariantList words READ words NOTIFY wordsChanged)
    Q_PROPERTY(int total READ total NOTIFY wordsChanged)
    Q_PROPERTY(bool connected READ connected NOTIFY wordsChanged)
    Q_PROPERTY(QVariantList plugins READ plugins NOTIFY pluginsChanged)
    Q_PROPERTY(bool pluginsAvailable READ pluginsAvailable NOTIFY pluginsChanged)
    Q_PROPERTY(QString pluginsError READ pluginsError NOTIFY pluginsChanged)

public:
    explicit Backend(const char *endpoint = nullptr, QObject *parent = nullptr);
    ~Backend() override;

    QVariantList words() const { return words_; }
    int total() const { return total_; }
    bool connected() const { return connected_; }
    QVariantList plugins() const { return plugins_; }
    bool pluginsAvailable() const { return pluginsAvailable_; }
    QString pluginsError() const { return pluginsError_; }

    Q_INVOKABLE void refresh();
    Q_INVOKABLE void refreshPlugins();
    Q_INVOKABLE void openPluginFolder();
    Q_INVOKABLE void setCandidateTheme(const QString &mode);
    Q_INVOKABLE void applyColorScheme(const QString &mode);
    Q_INVOKABLE bool addWord(const QString &zhuyin, const QString &text);
    Q_INVOKABLE bool forgetWord(const QString &text);
    Q_INVOKABLE bool forgetLearned();
    Q_INVOKABLE bool clearHistory();

signals:
    void wordsChanged();
    void pluginsChanged();
    void failed(const QString &message);

private:
    bool finish(int ok, bool reload);

    ImeClient *client_ = nullptr;
    QVariantList words_;
    int total_ = 0;
    bool connected_ = false;
    QVariantList plugins_;
    bool pluginsAvailable_ = false;
    QString pluginsError_;
};
