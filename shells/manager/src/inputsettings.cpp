#include "inputsettings.h"

#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QSaveFile>
#include <QStandardPaths>
#include <ranges>

namespace {

QString readSettings(const QString &path, QByteArray &source) {
    QFile file(path);
    if (file.open(QIODevice::ReadOnly)) {
        source = file.readAll();
        if (file.error() == QFileDevice::NoError) return {};
    } else if (!QFileInfo::exists(path)) {
        return {};
    }
    return file.errorString();
}

qsizetype settingEnd(const QByteArray &line) {
    const auto comment = line.indexOf('#');
    return comment < 0 ? line.size() : comment;
}

bool isRightContext(const QByteArray &value) {
    return value == "off" || value == "fast" || value == "full";
}

void readSwitch(const QByteArray &value, bool &flag) {
    const auto lower = value.toLower();
    if (lower == "true" || lower == "on" || lower == "yes" || lower == "1") {
        flag = true;
    } else if (lower == "false" || lower == "off" || lower == "no" || lower == "0") {
        flag = false;
    }
}

bool inRange(int value, int min, int max) {
    return value >= min && value <= max;
}

void readNumber(const QByteArray &value, int &setting, int min, int max) {
    bool valid = false;
    const int number = value.toInt(&valid);
    if (valid && !value.startsWith('-') && inRange(number, min, max)) setting = number;
}

InputSettings parseSettings(const QByteArray &source) {
    InputSettings settings;
    const auto legacy = qgetenv("IME_RIGHT_CONTEXT");
    if (legacy == "1" || legacy == "full") settings.rightContext = "full";
    else if (legacy == "fast") settings.rightContext = "fast";
    else if (qEnvironmentVariableIsSet("IME_RIGHT_CONTEXT")) {
        settings.rightContext = "off";
    }

    for (const auto &line : source.split('\n')) {
        const auto equals = line.indexOf('=');
        const auto end = settingEnd(line);
        if (equals < 0 || equals >= end) continue;
        const auto key = line.left(equals).trimmed();
        const auto value = line.mid(equals + 1, end - equals - 1).trimmed();
        if (key == "right_context") {
            settings.rightContext = isRightContext(value) ? value : QByteArray("off");
        } else if (key == "preedit_chars") {
            readNumber(value, settings.preeditChars, 0, InputSettings::maxPreeditChars);
        } else if (key == "wrong_tones") {
            readSwitch(value, settings.wrongTones);
        } else if (key == "typo_fixing") {
            readSwitch(value, settings.typoFixing);
        } else if (key == "llm_idle") {
            readNumber(value, settings.llmIdle, 0, InputSettings::maxLlmIdle);
        } else if (key == "llm_threads") {
            if (value == "auto") settings.llmThreads = 0;
            else readNumber(value, settings.llmThreads, 1, InputSettings::maxLlmThreads);
        } else if (key == "gpu_layers") {
            readNumber(value, settings.gpuLayers, 0, InputSettings::maxGpuLayers);
        } else if (key == "ghost_chars") {
            readNumber(value, settings.ghostChars, 0, InputSettings::maxGhostChars);
        } else if (key == "page_size") {
            readNumber(value, settings.pageSize, 1, InputSettings::maxPageSize);
        } else if (key == "history") {
            readSwitch(value, settings.history);
        } else if (key == "auto_space") {
            readSwitch(value, settings.autoSpace);
        } else if (key == "auto_casing") {
            readSwitch(value, settings.autoCasing);
        } else if (key == "auto_correct") {
            readSwitch(value, settings.autoCorrect);
        }
    }
    return settings;
}

void replaceSetting(QByteArray &source, const QByteArray &key, const QByteArray &value) {
    auto lines = source.split('\n');
    for (auto &line : std::views::reverse(lines)) {
        const auto equals = line.indexOf('=');
        const auto end = settingEnd(line);
        if (equals < 0 || equals >= end || line.left(equals).trimmed() != key) continue;
        const auto rawValue = line.mid(equals + 1, end - equals - 1);
        const auto oldValue = rawValue.trimmed();
        if (oldValue.isEmpty()) {
            const auto spaceBeforeComment = rawValue.isEmpty() && end < line.size() ? " " : "";
            line.insert(equals + 1, QByteArray(" ") + value + spaceBeforeComment);
        } else {
            line.replace(equals + 1 + rawValue.indexOf(oldValue), oldValue.size(), value);
        }
        source = lines.join('\n');
        return;
    }

    const QByteArray newline = source.contains("\r\n") ? "\r\n" : "\n";
    if (!source.isEmpty() && !source.endsWith('\n')) source += newline;
    source += key + " = " + value + newline;
}

}

QString inputSettingsPath() {
    const auto configHome = QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation);
    return QDir(configHome).filePath(QStringLiteral("chengyi-ime/config"));
}

QString loadInputSettings(const QString &path, InputSettings &settings) {
    QByteArray source;
    const auto error = readSettings(path, source);
    if (error.isEmpty()) settings = parseSettings(source);
    return error;
}

QString saveInputSettings(const QString &path, const InputSettings &before,
                          const InputSettings &edited, InputSettings &saved) {
    if (!isRightContext(edited.rightContext) ||
        !inRange(edited.preeditChars, 0, InputSettings::maxPreeditChars) ||
        !inRange(edited.llmIdle, 0, InputSettings::maxLlmIdle) ||
        !inRange(edited.llmThreads, 0, InputSettings::maxLlmThreads) ||
        !inRange(edited.gpuLayers, 0, InputSettings::maxGpuLayers) ||
        !inRange(edited.ghostChars, 0, InputSettings::maxGhostChars) ||
        !inRange(edited.pageSize, 1, InputSettings::maxPageSize)) {
        return QStringLiteral("輸入設定超出允許範圍");
    }
    QByteArray source;
    const auto error = readSettings(path, source);
    if (!error.isEmpty()) return error;
    const auto original = source;

    if (edited.rightContext != before.rightContext) {
        replaceSetting(source, "right_context", edited.rightContext);
    }
    if (edited.preeditChars != before.preeditChars) {
        replaceSetting(source, "preedit_chars", QByteArray::number(edited.preeditChars));
    }
    if (edited.wrongTones != before.wrongTones) {
        replaceSetting(source, "wrong_tones", edited.wrongTones ? "on" : "off");
    }
    if (edited.typoFixing != before.typoFixing) {
        replaceSetting(source, "typo_fixing", edited.typoFixing ? "on" : "off");
    }
    if (edited.llmIdle != before.llmIdle) {
        replaceSetting(source, "llm_idle", QByteArray::number(edited.llmIdle));
    }
    if (edited.llmThreads != before.llmThreads) {
        replaceSetting(source, "llm_threads", edited.llmThreads == 0 ? QByteArray("auto") : QByteArray::number(edited.llmThreads));
    }
    if (edited.gpuLayers != before.gpuLayers) {
        replaceSetting(source, "gpu_layers", QByteArray::number(edited.gpuLayers));
    }
    if (edited.ghostChars != before.ghostChars) {
        replaceSetting(source, "ghost_chars", QByteArray::number(edited.ghostChars));
    }
    if (edited.pageSize != before.pageSize) {
        replaceSetting(source, "page_size", QByteArray::number(edited.pageSize));
    }
    if (edited.history != before.history) {
        replaceSetting(source, "history", edited.history ? "on" : "off");
    }
    if (edited.autoSpace != before.autoSpace) {
        replaceSetting(source, "auto_space", edited.autoSpace ? "on" : "off");
    }
    if (edited.autoCasing != before.autoCasing) {
        replaceSetting(source, "auto_casing", edited.autoCasing ? "on" : "off");
    }
    if (edited.autoCorrect != before.autoCorrect) {
        replaceSetting(source, "auto_correct", edited.autoCorrect ? "on" : "off");
    }

    if (source != original) {
        if (!QDir().mkpath(QFileInfo(path).absolutePath())) {
            return QStringLiteral("無法建立設定資料夾");
        }
        QSaveFile file(path);
        if (!file.open(QIODevice::WriteOnly) || file.write(source) != source.size() || !file.commit()) {
            return file.errorString();
        }
    }
    saved = parseSettings(source);
    return {};
}
