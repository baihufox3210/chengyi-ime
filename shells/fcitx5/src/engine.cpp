#include "engine.h"

#include <fcitx-utils/capabilityflags.h>
#include <fcitx-utils/fs.h>
#include <fcitx-utils/keysym.h>
#include <fcitx-utils/unixfd.h>
#include <fcitx/addonfactory.h>
#include <fcitx/addonmanager.h>
#include <fcitx/candidatelist.h>
#include <fcitx/inputcontextmanager.h>
#include <fcitx/inputpanel.h>
#include <fcitx/userinterface.h>
#include <notifications_public.h>

#include <algorithm>
#include <cerrno>
#include <cctype>
#include <charconv>
#include <cstdlib>
#include <filesystem>
#include <fcntl.h>
#include <functional>
#include <sstream>
#include <string_view>
#include <unistd.h>
#include <utility>

namespace {

constexpr int kGridPageSize = 24;
constexpr int kPreviousPage = -1;
constexpr int kNextPage = -2;
constexpr int kMinCandidateColumns = 6;

int displayColumns(const std::string &s) {
    int cols = 0;
    for (size_t i = 0; i < s.size();) {
        auto c = static_cast<unsigned char>(s[i]);
        size_t len = c < 0x80 ? 1 : c < 0xE0 ? 2 : c < 0xF0 ? 3 : 4;
        cols += len > 1 ? 2 : 1;
        i += len;
    }
    return cols;
}

std::string padToColumns(const std::string &s) {
    std::string out = s;
    for (int cols = displayColumns(out); cols < kMinCandidateColumns; cols += 2) {
        out += "　";
    }
    return out;
}

std::string_view trim(std::string_view s) {
    auto b = s.find_first_not_of(" \t\r\n\v\f");
    if (b == std::string_view::npos) return {};
    auto e = s.find_last_not_of(" \t\r\n\v\f");
    return s.substr(b, e - b + 1);
}

std::pair<std::string_view, std::string_view> configSetting(std::string_view line) {
    line = line.substr(0, line.find('#'));
    const auto equals = line.find('=');
    if (equals == std::string_view::npos) return {};
    return {trim(line.substr(0, equals)), trim(line.substr(equals + 1))};
}

std::optional<bool> parseSwitch(std::string v) {
    std::transform(v.begin(), v.end(), v.begin(), [](unsigned char c) { return std::tolower(c); });
    if (v == "true" || v == "on" || v == "yes" || v == "1") return true;
    if (v == "false" || v == "off" || v == "no" || v == "0") return false;
    return std::nullopt;
}

const char *onOff(bool on) { return on ? "on" : "off"; }

std::optional<int> parseCount(std::string_view value) {
    if (value.starts_with('+')) value.remove_prefix(1);
    if (value.empty() || value.starts_with('-')) return std::nullopt;
    int count;
    const auto *last = value.data() + value.size();
    const auto [end, ec] = std::from_chars(value.data(), last, count);
    if (ec != std::errc{} || end != last) return std::nullopt;
    return count;
}

std::filesystem::path daemonConfigPath() {
    const char *xdg = std::getenv("XDG_CONFIG_HOME");
    std::filesystem::path base;
    if (xdg && *xdg) {
        base = xdg;
    } else if (const char *home = std::getenv("HOME")) {
        base = std::filesystem::path(home) / ".config";
    }
    return base / "chengyi-ime" / "config";
}

enum class ConfigFileState { Missing, Present, Unreadable };

ConfigFileState statConfigFile(const std::filesystem::path &path, struct stat &info) {
    if (::stat(path.c_str(), &info) == 0) {
        return S_ISREG(info.st_mode) ? ConfigFileState::Present : ConfigFileState::Unreadable;
    }
    return errno == ENOENT ? ConfigFileState::Missing : ConfigFileState::Unreadable;
}

bool sameConfigFile(const struct stat &a, const struct stat &b) {
    return a.st_dev == b.st_dev && a.st_ino == b.st_ino && a.st_size == b.st_size &&
           a.st_mtim.tv_sec == b.st_mtim.tv_sec && a.st_mtim.tv_nsec == b.st_mtim.tv_nsec &&
           a.st_ctim.tv_sec == b.st_ctim.tv_sec && a.st_ctim.tv_nsec == b.st_ctim.tv_nsec;
}

bool configFileMatches(const std::filesystem::path &path, const struct stat *expected) {
    struct stat current;
    const auto state = statConfigFile(path, current);
    return expected ? state == ConfigFileState::Present && sameConfigFile(current, *expected)
                    : state == ConfigFileState::Missing;
}

std::optional<std::string> readConfigFile(const std::filesystem::path &path,
                                          const struct stat &expected) {
    // The path may have been replaced since stat(), including with a FIFO.
    const auto file = fcitx::UnixFD::own(::open(path.c_str(), O_RDONLY | O_CLOEXEC | O_NONBLOCK));
    struct stat opened;
    if (!file.isValid() || ::fstat(file.fd(), &opened) != 0 || !S_ISREG(opened.st_mode) ||
        !sameConfigFile(opened, expected)) return std::nullopt;

    std::string source;
    char buffer[4096];
    for (;;) {
        const auto count = fcitx::fs::safeRead(file.fd(), buffer, sizeof(buffer));
        if (count < 0) return std::nullopt;
        if (count == 0) break;
        source.append(buffer, count);
    }
    if (!configFileMatches(path, &expected)) return std::nullopt;
    return source;
}

bool saveAtomically(const std::filesystem::path &path, std::string_view text,
                    const struct stat *expected) {
    std::error_code ec;
    std::filesystem::create_directories(path.parent_path(), ec);
    if (ec) return false;
    auto tmp = path.string() + ".tmp.XXXXXX";
    auto file = fcitx::UnixFD::own(::mkostemp(tmp.data(), O_CLOEXEC));
    if (!file.isValid()) return false;
    while (!text.empty()) {
        const auto count = fcitx::fs::safeWrite(file.fd(), text.data(), text.size());
        if (count <= 0) break;
        text.remove_prefix(count);
    }
    if (::close(file.release()) == 0 && text.empty() && configFileMatches(path, expected)) {
        std::filesystem::rename(tmp, path, ec);
        if (!ec) return true;
    }
    std::filesystem::remove(tmp, ec);
    return false;
}

uint32_t namedKey(fcitx::KeySym s) {
    switch (s) {
    case FcitxKey_BackSpace: return IME_KEY_BACKSPACE;
    case FcitxKey_Return:
    case FcitxKey_KP_Enter: return IME_KEY_ENTER;
    case FcitxKey_Escape: return IME_KEY_ESCAPE;
    case FcitxKey_Tab:
    case FcitxKey_ISO_Left_Tab: return IME_KEY_TAB;
    case FcitxKey_Left:
    case FcitxKey_KP_Left: return IME_KEY_LEFT;
    case FcitxKey_Right:
    case FcitxKey_KP_Right: return IME_KEY_RIGHT;
    case FcitxKey_Up:
    case FcitxKey_KP_Up: return IME_KEY_UP;
    case FcitxKey_Down:
    case FcitxKey_KP_Down: return IME_KEY_DOWN;
    case FcitxKey_Delete:
    case FcitxKey_KP_Delete: return IME_KEY_DELETE;
    case FcitxKey_Home:
    case FcitxKey_KP_Home: return IME_KEY_HOME;
    case FcitxKey_End:
    case FcitxKey_KP_End: return IME_KEY_END;
    case FcitxKey_Page_Up:
    case FcitxKey_KP_Page_Up: return IME_KEY_PAGE_UP;
    case FcitxKey_Page_Down:
    case FcitxKey_KP_Page_Down: return IME_KEY_PAGE_DOWN;
    default: return IME_KEY_NONE;
    }
}

uint32_t modsOf(const fcitx::Key &key) {
    uint32_t m = 0;
    if (key.states().test(fcitx::KeyState::Shift)) m |= IME_MOD_SHIFT;
    if (key.states().test(fcitx::KeyState::Ctrl)) m |= IME_MOD_CTRL;
    if (key.states().test(fcitx::KeyState::Alt)) m |= IME_MOD_ALT;
    if (key.states().test(fcitx::KeyState::Super)) m |= IME_MOD_SUPER;
    // With Num Lock off the keypad sends the navigation keys above instead.
    const auto sym = key.sym();
    if ((sym >= FcitxKey_KP_Multiply && sym <= FcitxKey_KP_9) || sym == FcitxKey_KP_Equal) m |= IME_MOD_KEYPAD;
    return m;
}

uint32_t capsOf(fcitx::InputContext *ic) {
    auto f = ic->capabilityFlags();
    uint32_t c = 0;
    if (f.test(fcitx::CapabilityFlag::Password)) c |= IME_CAP_PASSWORD;
    if (f.test(fcitx::CapabilityFlag::Sensitive)) c |= IME_CAP_SENSITIVE;
    if (f.test(fcitx::CapabilityFlag::Preedit)) c |= IME_CAP_PREEDIT;
    if (f.test(fcitx::CapabilityFlag::SurroundingText)) c |= IME_CAP_SURROUNDING_TEXT;
    if (f.test(fcitx::CapabilityFlag::Terminal)) c |= IME_CAP_TERMINAL;
    return c;
}

bool isPassword(fcitx::InputContext *ic) {
    return ic->capabilityFlags().test(fcitx::CapabilityFlag::Password);
}

bool isPrivate(fcitx::InputContext *ic) {
    auto f = ic->capabilityFlags();
    return f.test(fcitx::CapabilityFlag::Password) || f.test(fcitx::CapabilityFlag::Sensitive)
           || f.test(fcitx::CapabilityFlag::Terminal);
}

size_t charsToBytes(std::string_view text, size_t chars) {
    if (chars == 0 || chars >= text.size()) return std::min(chars, text.size());

    auto isLeadByte = [](unsigned char c) { return (c & 0xC0) != 0x80; };
    // Fcitx provides a character offset into valid UTF-8. Skip full byte
    // blocks while every character start in the block is before the cursor.
    constexpr size_t kBlockBytes = 256;
    size_t offset = 0;
    while (chars >= kBlockBytes && text.size() - offset >= kBlockBytes) {
        const char *block = text.data() + offset;
        chars -= std::count_if(block, block + kBlockBytes, isLeadByte);
        offset += kBlockBytes;
    }
    for (; offset < text.size(); ++offset) {
        if (isLeadByte(text[offset])) {
            if (chars == 0) break;
            --chars;
        }
    }
    return offset;
}

fcitx::TextFormatFlags formatOf(uint32_t style) {
    if (style & IME_STYLE_GHOST) {
        return fcitx::TextFormatFlags{fcitx::TextFormatFlag::Italic, fcitx::TextFormatFlag::DontCommit};
    }
    fcitx::TextFormatFlags f;
    if (style & IME_STYLE_UNDERLINE) f |= fcitx::TextFormatFlag::Underline;
    if (style & IME_STYLE_HIGHLIGHT) f |= fcitx::TextFormatFlag::HighLight;
    if (style & IME_STYLE_AUTO_CORRECTED) f |= fcitx::TextFormatFlag::Bold;
    return f;
}

class ChengyiCandidate : public fcitx::CandidateWord {
public:
    ChengyiCandidate(ChengyiImeEngine *engine, std::string text, int index)
        : fcitx::CandidateWord(fcitx::Text(std::move(text))), engine_(engine), index_(index) {}

    void select(fcitx::InputContext *ic) const override { engine_->selectCandidate(ic, index_); }

private:
    ChengyiImeEngine *engine_;
    int index_;
};

class SymbolCandidateList : public fcitx::CommonCandidateList {
public:
    explicit SymbolCandidateList(std::function<void(int)> page) : page_(std::move(page)) {}

    bool hasPrev() const override { return true; }
    bool hasNext() const override { return true; }
    void prev() override { page_(kPreviousPage); }
    void next() override { page_(kNextPage); }

private:
    std::function<void(int)> page_;
};

constexpr auto kSymbolGridHint = static_cast<fcitx::CandidateLayoutHint>(3);

}

ChengyiImeEngine::ChengyiImeEngine(fcitx::Instance *instance)
    : instance_(instance), client_(ime_client_new(nullptr)) {
    reloadConfig();
    surroundingEvent_ = instance_->eventLoop().addDeferEvent([this](fcitx::EventSource *) {
        flushPendingSurrounding();
        watchFd();
        apply();
        return true;
    });
    surroundingEvent_->setEnabled(false);
    watchers_.emplace_back(instance_->watchEvent(
        fcitx::EventType::InputContextDestroyed, fcitx::EventWatcherPhase::Default,
        [this](fcitx::Event &e) {
            auto *ic = static_cast<fcitx::InputContextEvent &>(e).inputContext();
            if (auto id = knownId(ic)) {
                forget(ic);
                ime_destroy(client_, *id);
            }
        }));
    watchers_.emplace_back(instance_->watchEvent(
        fcitx::EventType::InputContextSurroundingTextUpdated, fcitx::EventWatcherPhase::Default,
        [this](fcitx::Event &e) {
            auto *ic = static_cast<fcitx::InputContextEvent &>(e).inputContext();
            if (auto id = knownId(ic); id && activeContexts_.contains(*id) && !isPrivate(ic)) {
                queueSurrounding(*id);
            }
        }));
    watchers_.emplace_back(instance_->watchEvent(
        fcitx::EventType::InputContextCapabilityChanged, fcitx::EventWatcherPhase::Default,
        [this](fcitx::Event &e) {
            auto *ic = static_cast<fcitx::InputContextEvent &>(e).inputContext();
            auto id = knownId(ic);
            if (!id) return;
            auto active = activeContexts_.find(*id);
            if (active == activeContexts_.end()) return;
            const auto caps = capsOf(ic);
            constexpr uint32_t privacy = IME_CAP_PASSWORD | IME_CAP_SENSITIVE | IME_CAP_TERMINAL;
            const auto changed = active->second.caps ^ caps;
            active->second.caps = caps;
            if (!(changed & privacy)) {
                if (changed & IME_CAP_SURROUNDING_TEXT) queueSurrounding(*id);
                return;
            }
            // Focus-in resets the engine state across a privacy boundary.
            focusIn(ic, *id, caps);
            watchFd();
            apply();
        }));
    watchFd();
}

ChengyiImeEngine::~ChengyiImeEngine() {
    watchers_.clear();
    ioEvent_.reset();
    surroundingEvent_.reset();
    ime_client_free(client_);
}

ChengyiImeEngine::RightContext ChengyiImeEngine::defaultRightContext() {
    const char *setting = std::getenv("IME_RIGHT_CONTEXT");
    const std::string_view mode = setting ? setting : "fast";
    return mode == "1" || mode == "full" ? RightContext::Full
         : mode == "fast" ? RightContext::Fast : RightContext::Off;
}

ChengyiImeEngine::RightContext ChengyiImeEngine::parseConfig(const std::string &source,
                                                           ChengyiImeConfig &config) {
    // A saved preference takes priority over the original environment switch.
    auto rightContext = defaultRightContext();
    std::istringstream input(source);
    for (std::string line; std::getline(input, line);) {
        const auto [key, raw] = configSetting(line);
        if (key == "right_context") {
            rightContext = raw == "full" ? RightContext::Full
                         : raw == "fast" ? RightContext::Fast : RightContext::Off;
        } else if (key == "preedit_chars") {
            if (auto count = parseCount(raw)) config.preeditChars.setValue(*count);
        } else if (key == "page_size") {
            if (auto count = parseCount(raw)) config.pageSize.setValue(*count);
        } else if (key == "wrong_tones") {
            if (auto value = parseSwitch(std::string(raw))) config.wrongTones.setValue(*value);
        } else if (key == "typo_fixing") {
            if (auto value = parseSwitch(std::string(raw))) config.typoFixing.setValue(*value);
        }
    }
    return rightContext;
}

void ChengyiImeEngine::reloadConfig() {
    const auto path = daemonConfigPath();
    struct stat info;
    const auto state = statConfigFile(path, info);
    if (state == ConfigFileState::Missing) {
        if (!configFileMissing_) {
            config_ = ChengyiImeConfig{};
            rightContext_ = defaultRightContext();
        }
        configFileMissing_ = true;
        configFileStamp_.reset();
        return;
    }
    configFileMissing_ = false;
    if (state == ConfigFileState::Present) {
        if (configFileStamp_ && sameConfigFile(info, *configFileStamp_)) return;
        if (const auto source = readConfigFile(path, info)) {
            ChengyiImeConfig loaded;
            rightContext_ = parseConfig(*source, loaded);
            config_ = loaded;
            configFileStamp_ = info;
            return;
        }
    }
    // Keep the last loaded options and retry on the next focus. An unreadable
    // preference cannot authorize sending editor text after the cursor.
    configFileStamp_.reset();
    rightContext_ = RightContext::Off;
}

void ChengyiImeEngine::setConfig(const fcitx::RawConfig &raw) {
    const auto path = daemonConfigPath();
    struct stat info;
    const auto state = statConfigFile(path, info);
    if (state == ConfigFileState::Unreadable) return;
    const auto *expected = state == ConfigFileState::Present ? &info : nullptr;
    std::optional<std::string> source = expected ? readConfigFile(path, info) : std::string{};
    if (!source) return;

    ChengyiImeConfig updated;
    parseConfig(*source, updated);
    updated.load(raw, true);
    std::string text = std::string("wrong_tones = ") + onOff(*updated.wrongTones) +
                       "\ntypo_fixing = " + onOff(*updated.typoFixing) +
                       "\npreedit_chars = " + std::to_string(*updated.preeditChars) +
                       "\npage_size = " + std::to_string(*updated.pageSize) + "\n";
    // Only replace keys exposed by the Fcitx configuration panel.
    std::istringstream input(*source);
    for (std::string line; std::getline(input, line);) {
        const auto key = configSetting(line).first;
        if (key != "wrong_tones" && key != "typo_fixing" && key != "preedit_chars" &&
            key != "page_size") {
            text += line;
            if (!input.eof()) text += '\n';
        }
    }
    if (saveAtomically(path, text, expected)) reloadConfig();
}

void ChengyiImeEngine::notify(const std::string &text) {
    auto *addon = instance_->addonManager().addon("notifications", true);
    if (!addon) return;
    addon->call<fcitx::INotifications::showTip>("chengyi-ime-notice", "澄意注音", "chengyi-ime", "澄意注音", text,
                                                12000);
}

uint64_t ChengyiImeEngine::idFor(fcitx::InputContext *ic) {
    auto [it, inserted] = ids_.try_emplace(ic->uuid(), nextId_);
    if (inserted) {
        uuids_.emplace(nextId_, ic->uuid());
        ++nextId_;
    }
    return it->second;
}

std::optional<uint64_t> ChengyiImeEngine::knownId(fcitx::InputContext *ic) const {
    auto it = ids_.find(ic->uuid());
    if (it == ids_.end()) return std::nullopt;
    return it->second;
}

void ChengyiImeEngine::forget(fcitx::InputContext *ic) {
    auto it = ids_.find(ic->uuid());
    if (it == ids_.end()) return;
    pendingSurrounding_.erase(it->second);
    activeContexts_.erase(it->second);
    uuids_.erase(it->second);
    ids_.erase(it);
}

fcitx::InputContext *ChengyiImeEngine::find(uint64_t id) {
    auto it = uuids_.find(id);
    if (it == uuids_.end()) return nullptr;
    return instance_->inputContextManager().findByUUID(it->second);
}

void ChengyiImeEngine::queueSurrounding(uint64_t id) {
    if (pendingSurrounding_.empty()) surroundingEvent_->setEnabled(true);
    pendingSurrounding_.insert(id);
}

void ChengyiImeEngine::flushSurrounding(fcitx::InputContext *ic, uint64_t id) {
    if (!pendingSurrounding_.erase(id)) return;
    if (pendingSurrounding_.empty()) surroundingEvent_->setEnabled(false);
    sendSurrounding(ic, id);
}

void ChengyiImeEngine::flushPendingSurrounding() {
    surroundingEvent_->setEnabled(false);
    // One observation of the latest frontend state covers all pending updates.
    const auto pending = std::exchange(pendingSurrounding_, {});
    for (auto id : pending) {
        if (auto *ic = find(id)) sendSurrounding(ic, id);
    }
}

void ChengyiImeEngine::sendSurrounding(fcitx::InputContext *ic, uint64_t id) {
    auto active = activeContexts_.find(id);
    if (active == activeContexts_.end() || isPrivate(ic)) return;
    const auto &st = ic->surroundingText();
    if (!ic->capabilityFlags().test(fcitx::CapabilityFlag::SurroundingText) || !st.isValid()) {
        // Invalidate a previously observed snapshot once. Editors that never
        // supply surrounding text can still rely on local commit history.
        if (std::exchange(active->second.hasSurrounding, false)) {
            ime_sync_surrounding_n(client_, id, "", 0, 0, 0);
        }
        return;
    }
    const auto &text = st.text();
    const auto cursor = charsToBytes(text, st.cursor());
    const size_t rightChars = st.cursor() != st.anchor() || rightContext_ == RightContext::Off ? 0
                            : rightContext_ == RightContext::Fast ? 2 : SIZE_MAX;
    active->second.hasSurrounding = true;
    ime_sync_surrounding_n(client_, id, text.data(), text.size(), cursor, rightChars);
}

void ChengyiImeEngine::focusIn(fcitx::InputContext *ic, uint64_t id, uint32_t caps) {
    reloadConfig();
    pendingSurrounding_.erase(id);
    activeContexts_.insert_or_assign(id, ActiveContext{caps, *config_.pageSize});
    ime_focus_in(client_, id, ic->program().c_str(), caps);
}

void ChengyiImeEngine::activate(const fcitx::InputMethodEntry &, fcitx::InputContextEvent &event) {
    auto *ic = event.inputContext();
    uint64_t id = idFor(ic);
    focusIn(ic, id, capsOf(ic));
    queueSurrounding(id);
    watchFd();
    apply();
}

void ChengyiImeEngine::deactivate(const fcitx::InputMethodEntry &, fcitx::InputContextEvent &event) {
    auto *ic = event.inputContext();
    if (auto id = knownId(ic)) {
        flushSurrounding(ic, *id);
        activeContexts_.erase(*id);
        ime_focus_out(client_, *id);
        watchFd();
        apply();
    }
    ic->inputPanel().reset();
    ic->updatePreedit();
    ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
}

void ChengyiImeEngine::reset(const fcitx::InputMethodEntry &, fcitx::InputContextEvent &event) {
    if (auto id = knownId(event.inputContext())) {
        flushSurrounding(event.inputContext(), *id);
        ime_reset(client_, *id);
        watchFd();
        apply();
    }
}

void ChengyiImeEngine::keyEvent(const fcitx::InputMethodEntry &, fcitx::KeyEvent &keyEvent) {
    if (keyEvent.isRelease()) return;
    auto *ic = keyEvent.inputContext();
    if (isPassword(ic)) return;

    const auto &key = keyEvent.key();
    uint32_t named = namedKey(key.sym());
    uint32_t uni = named ? 0 : fcitx::Key::keySymToUnicode(key.sym());
    if (!named && uni == 0) return;

    auto mods = modsOf(key);
    if (mods == (IME_MOD_CTRL | IME_MOD_ALT) && std::getenv("CHENGYI_SYMBOL_GRID")) {
        mods |= IME_MOD_SYMBOL_GRID;
    }
    const auto id = idFor(ic);
    flushSurrounding(ic, id);
    int handled = ime_key(client_, id, uni, named, mods);
    watchFd();
    apply();
    if (handled) keyEvent.filterAndAccept();
}

void ChengyiImeEngine::selectCandidate(fcitx::InputContext *ic, int index) {
    auto id = knownId(ic);
    if (!id || isPassword(ic)) return;
    auto active = activeContexts_.find(*id);
    if (active == activeContexts_.end()) return;
    uint32_t named = IME_KEY_NONE;
    uint32_t uni = 0;
    if (index == kPreviousPage || index == kNextPage) {
        named = index == kPreviousPage ? IME_KEY_PAGE_UP : IME_KEY_PAGE_DOWN;
    } else if (index >= 0 && index < kGridPageSize && symbolPicker_ && std::getenv("CHENGYI_SYMBOL_GRID")) {
        uni = static_cast<uint32_t>(0xe000 + index);
    } else if (index >= 0 && index < active->second.pageSize) {
        uni = static_cast<uint32_t>('1' + index);
    } else {
        return;
    }
    flushSurrounding(ic, *id);
    ime_key(client_, *id, uni, named, 0);
    watchFd();
    apply();
}

void ChengyiImeEngine::apply() { ime_client_drain(client_, &ChengyiImeEngine::onAction, this); }

void ChengyiImeEngine::watchFd() {
    int fd = ime_client_fd(client_);
    const auto connection = ime_client_connection_epoch(client_);
    if (connection == watchedConnection_ && ioEvent_ && ioEvent_->isEnabled()) return;
    ioEvent_.reset();
    watchedConnection_ = connection;
    if (fd < 0) return;
    ioEvent_ = instance_->eventLoop().addIOEvent(
        fd, fcitx::IOEventFlags{fcitx::IOEventFlag::In, fcitx::IOEventFlag::Err, fcitx::IOEventFlag::Hup},
        [this](fcitx::EventSourceIO *src, int, fcitx::IOEventFlags) {
            ime_client_read_ready(client_);
            if (!pendingSurrounding_.empty()) flushPendingSurrounding();
            const auto connection = ime_client_connection_epoch(client_);
            if (connection != watchedConnection_) {
                src->setEnabled(false);
                if (connection != 0) surroundingEvent_->setEnabled(true);
            }
            apply();
            return true;
        });
}

void ChengyiImeEngine::onAction(void *user, const ImeAction *a) {
    auto *self = static_cast<ChengyiImeEngine *>(user);
    auto *ic = self->find(a->ctx);
    if (!ic) return;

    switch (a->kind) {
    case IME_ACT_COMMIT:
        ic->inputPanel().setClientPreedit(fcitx::Text());
        ic->updatePreedit();
        ic->commitString(a->text);
        break;

    case IME_ACT_PREEDIT_BEGIN:
        self->preedit_ = fcitx::Text();
        self->symbolPicker_ = false;
        self->preeditCursor_ = a->value;
        break;

    case IME_ACT_PREEDIT_SEG:
        if (a->value & IME_STYLE_SYMBOL_PICKER) {
            self->symbolPicker_ = true;
            ic->inputPanel().setAuxDown(fcitx::Text(a->text));
            self->preeditCursor_ -= std::min(self->preeditCursor_, static_cast<uint32_t>(std::string_view(a->text).size()));
        } else {
            self->preedit_.append(std::string(a->text), formatOf(a->value));
        }
        break;

    case IME_ACT_PREEDIT_END:
        self->preedit_.setCursor(static_cast<int>(self->preeditCursor_));
        if (ic->capabilityFlags().test(fcitx::CapabilityFlag::Preedit)) {
            ic->inputPanel().setClientPreedit(self->preedit_);
        } else {
            ic->inputPanel().setPreedit(self->preedit_);
        }
        ic->updatePreedit();
        ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
        break;

    case IME_ACT_CANDS_BEGIN:
        self->cands_.clear();
        self->candSel_ = a->value;
        break;

    case IME_ACT_CAND: self->cands_.emplace_back(a->text); break;

    case IME_ACT_CANDS_END: {
        auto active = self->activeContexts_.find(a->ctx);
        if (active == self->activeContexts_.end()) break;
        if (!self->symbolPicker_) ic->inputPanel().setAuxDown(fcitx::Text());
        if (self->cands_.empty()) {
            ic->inputPanel().setAuxUp(fcitx::Text());
            ic->inputPanel().setCandidateList(nullptr);
        } else {
            const int total = static_cast<int>(self->cands_.size());
            const int sel = std::clamp(static_cast<int>(self->candSel_), 0, total - 1);
            const bool grid = self->symbolPicker_ && std::getenv("CHENGYI_SYMBOL_GRID");
            const int pageSize = grid ? kGridPageSize : active->second.pageSize;
            const int pages = (total + pageSize - 1) / pageSize;
            const int base = sel / pageSize * pageSize;
            const int n = std::min(total - base, pageSize);

            std::unique_ptr<fcitx::CommonCandidateList> list;
            if (self->symbolPicker_) {
                list = std::make_unique<SymbolCandidateList>([self, ctx = a->ctx](int page) {
                    self->pageEvent_ = self->instance_->eventLoop().addDeferEvent(
                        [self, ctx, page](fcitx::EventSource *event) {
                            event->setEnabled(false);
                            if (auto *target = self->find(ctx); target && target->hasFocus()) {
                                self->selectCandidate(target, page);
                            }
                            return true;
                        });
                });
            } else {
                list = std::make_unique<fcitx::CommonCandidateList>();
            }
            list->setPageSize(self->symbolPicker_ && !grid ? pageSize + 2 : pageSize);
            list->setLayoutHint(grid ? kSymbolGridHint
                : (self->symbolPicker_ ? fcitx::CandidateLayoutHint::Horizontal
                                       : fcitx::CandidateLayoutHint::Vertical));
            if (self->symbolPicker_) {
                list->setLabels(std::vector<std::string>(pageSize + 2, ""));
            } else {
                std::vector<std::string> labels;
                for (int i = 1; i <= pageSize; ++i) labels.push_back(std::to_string(i) + ". ");
                list->setLabels(labels);
            }
            for (int i = 0; i < n; ++i) {
                list->append<ChengyiCandidate>(self, self->symbolPicker_ ? self->cands_[base + i]
                                                                      : padToColumns(self->cands_[base + i]), i);
            }
            if (self->symbolPicker_ && !grid) {
                list->append<ChengyiCandidate>(self, "‹", kPreviousPage);
                list->append<ChengyiCandidate>(self, "›", kNextPage);
            }
            list->setGlobalCursorIndex(sel - base);
            ic->inputPanel().setAuxUp(self->symbolPicker_
                ? fcitx::Text()
                : fcitx::Text("第 " + std::to_string(sel / pageSize + 1) + "/" + std::to_string(pages) + " 頁"));
            ic->inputPanel().setCandidateList(std::move(list));
        }
        ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
        break;
    }

    case IME_ACT_NOTICE: self->notify(a->text); break;
    }
}

class ChengyiImeFactory : public fcitx::AddonFactory {
    fcitx::AddonInstance *create(fcitx::AddonManager *manager) override {
        return new ChengyiImeEngine(manager->instance());
    }
};

FCITX_ADDON_FACTORY(ChengyiImeFactory);
