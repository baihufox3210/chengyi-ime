#pragma once

#include <QObject>
#include <QString>
#include <QVariantList>
#include <QtQml/qqmlregistration.h>

#include "adminchannel.h"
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

public:
    explicit Backend(const char *endpoint = nullptr, QObject *parent = nullptr);
    bool busy() const { return wordsChannel_.busy(); }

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
    Q_INVOKABLE void addWord(const QString &zhuyin, const QString &text);
    Q_INVOKABLE void forgetWord(const QString &text);
    Q_INVOKABLE void forgetLearned();
    Q_INVOKABLE void clearHistory();

signals:
    void busyChanged();
    void wordAdded(const QString &zhuyin, const QString &text);
    void notice(const QString &message);
    void wordsChanged();
    void pluginsChanged();
    void failed(const QString &message);

private:
    void updateWords(std::function<int(ImeClient *)> operation, std::function<void()> onSuccess);

    AdminChannel wordsChannel_;
    AdminChannel pluginsChannel_;
    QVariantList words_;
    int total_ = 0;
    bool connected_ = false;
    QVariantList plugins_;
    bool pluginsAvailable_ = false;
    QString pluginsError_;
};
