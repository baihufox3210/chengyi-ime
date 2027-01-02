#include "inputsettings.h"

#include <QFile>
#include <QTemporaryDir>

namespace {

void check(bool condition, const char *message) {
    if (!condition) qFatal("%s", message);
}

void write(const QString &path, const QByteArray &text) {
    QFile file(path);
    check(file.open(QIODevice::WriteOnly), "open fixture for writing");
    check(file.write(text) == text.size(), "write fixture");
}

void testAdvancedSettings(const QString &path) {
    InputSettings settings;
    check(loadInputSettings(path, settings).isEmpty(), "load advanced defaults");
    check(settings.llmIdle == 300 && settings.llmThreads == 2 && settings.gpuLayers == 999,
          "default language model settings");
    check(settings.ghostChars == 8 && settings.pageSize == 9 && settings.history,
          "default suggestion, pagination, and history settings");

    const QByteArray existing =
        "# 進階\r\nllm_idle = 86400 # 閒置\r\nllm_idle = 86401\r\n"
        "llm_threads = +64\r\nllm_threads = 0\r\ngpu_layers = -0\r\n"
        "ghost_chars = 32\r\npage_size = 2\r\npage_size = 10\r\nhistory = NO";
    write(path, existing);
    check(loadInputSettings(path, settings).isEmpty(), "load advanced config");
    check(settings.llmIdle == 86400 && settings.llmThreads == 64 && settings.gpuLayers == 999,
          "load valid model settings and ignore invalid duplicates");
    check(settings.ghostChars == 32 && settings.pageSize == 2 && !settings.history,
          "load suggestion, pagination, and history settings");

    auto edited = settings;
    edited.llmIdle = 0;
    edited.llmThreads = 1;
    edited.gpuLayers = 0;
    edited.ghostChars = 0;
    edited.pageSize = 1;
    edited.history = true;
    InputSettings saved;
    check(saveInputSettings(path, settings, edited, saved).isEmpty(), "save advanced config");
    check(saved.llmIdle == 0 && saved.llmThreads == 1 && saved.gpuLayers == 0 &&
          saved.ghostChars == 0 && saved.pageSize == 1 && saved.history,
          "save advanced boundary values");
    const QByteArray expected =
        "# 進階\r\nllm_idle = 86400 # 閒置\r\nllm_idle = 0\r\n"
        "llm_threads = +64\r\nllm_threads = 1\r\ngpu_layers = 0\r\n"
        "ghost_chars = 0\r\npage_size = 2\r\npage_size = 1\r\nhistory = on";

    for (const auto &invalid : {InputSettings{.llmIdle = -1}, InputSettings{.llmThreads = 65},
                                InputSettings{.gpuLayers = 1000}, InputSettings{.ghostChars = 33},
                                InputSettings{.pageSize = 0}}) {
        check(!saveInputSettings(path, saved, invalid, settings).isEmpty(), "refuse out-of-range setting");
    }
    QFile file(path);
    check(file.open(QIODevice::ReadOnly), "open the saved advanced config");
    check(file.readAll() == expected, "preserve advanced comments, duplicates, and line endings");
    file.close();
    edited.llmThreads = 0;
    check(saveInputSettings(path, saved, edited, settings).isEmpty(), "save automatic threads");
    check(loadInputSettings(path, settings).isEmpty() && settings.llmThreads == 0,
          "reload automatic threads");

    check(settings.autoSpace && settings.autoCasing && settings.autoCorrect,
          "English assistance is on by default");
    auto off = settings;
    off.autoSpace = off.autoCasing = off.autoCorrect = false;
    InputSettings reloaded;
    check(saveInputSettings(path, settings, off, reloaded).isEmpty(), "save English assistance");
    check(loadInputSettings(path, reloaded).isEmpty() && !reloaded.autoSpace &&
          !reloaded.autoCasing && !reloaded.autoCorrect,
          "reload English assistance turned off");
}

}

int main() {
    QTemporaryDir dir;
    check(dir.isValid(), "create temporary directory");
    const auto path = dir.filePath(QStringLiteral("chengyi-ime/config"));
    qunsetenv("IME_RIGHT_CONTEXT");
    InputSettings settings;
    check(loadInputSettings(path, settings).isEmpty(), "load defaults when config is missing");
    check(settings.rightContext == "full", "right context defaults to full");
    qputenv("IME_RIGHT_CONTEXT", "fast");
    check(loadInputSettings(path, settings).isEmpty() && settings.rightContext == "fast",
          "explicit legacy fast setting still limits right context");
    check(settings.preeditChars == 20, "preedit limit defaults to twenty");
    check(settings.wrongTones && !settings.typoFixing, "load default correction switches");
    qputenv("IME_RIGHT_CONTEXT", "1");
    check(loadInputSettings(path, settings).isEmpty(), "load legacy environment fallback");
    check(settings.rightContext == "full", "legacy setting enables full right context");

    auto edited = settings;
    edited.rightContext = "off";
    edited.preeditChars = 0;
    InputSettings saved;
    check(saveInputSettings(path, settings, edited, saved).isEmpty(), "save to a new config");
    check(saved.rightContext == "off" && saved.preeditChars == 0, "explicit values override defaults");

    write(path, "# 註解\r\nunknown = unchanged\r\nright_context = full\r\n"
                "  right_context = broken  # 模式\r\n"
                "preedit_chars = 50\r\nwrong_tones = YES\r\ntypo_fixing = no");
    check(loadInputSettings(path, settings).isEmpty(), "load the existing config");
    check(settings.rightContext == "off", "invalid explicit right context disables it");
    check(settings.preeditChars == 50 && settings.wrongTones && !settings.typoFixing,
          "load number and switch values");

    edited = settings;
    edited.rightContext = "fast";
    edited.preeditChars = 18;
    edited.typoFixing = true;
    check(saveInputSettings(path, settings, edited, saved).isEmpty(), "save modified settings");
    QFile file(path);
    check(file.open(QIODevice::ReadOnly), "open the updated config");
    check(file.readAll() == "# 註解\r\nunknown = unchanged\r\nright_context = full\r\n"
                            "  right_context = fast  # 模式\r\n"
                            "preedit_chars = 18\r\nwrong_tones = YES\r\ntypo_fixing = on",
          "preserve comments, unknown entries, CRLF and unchanged settings");
    check(loadInputSettings(path, settings).isEmpty(), "reload the updated config");
    check(settings.rightContext == "fast" && settings.preeditChars == 18 &&
          settings.wrongTones && settings.typoFixing, "reload all current values");
    testAdvancedSettings(dir.filePath(QStringLiteral("advanced")));
    return 0;
}
