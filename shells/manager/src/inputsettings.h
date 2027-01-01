#pragma once

#include <QByteArray>
#include <QString>

struct InputSettings {
    static constexpr int maxPreeditChars = 50;
    static constexpr int maxLlmIdle = 86400;
    static constexpr int maxLlmThreads = 64;
    static constexpr int maxGpuLayers = 999;
    static constexpr int defaultGhostChars = 8;
    static constexpr int maxGhostChars = 32;
    static constexpr int maxPageSize = 9;

    QByteArray rightContext = "fast";
    int preeditChars = 20;
    bool wrongTones = true;
    bool typoFixing = false;
    int llmIdle = 300;
    int llmThreads = 2;
    int gpuLayers = maxGpuLayers;
    int ghostChars = defaultGhostChars;
    int pageSize = maxPageSize;
    bool history = true;
    bool autoSpace = true;
    bool autoCasing = true;
    bool autoCorrect = true;
};

QString inputSettingsPath();
QString loadInputSettings(const QString &path, InputSettings &settings);
QString saveInputSettings(const QString &path, const InputSettings &before,
                          const InputSettings &edited, InputSettings &saved);
