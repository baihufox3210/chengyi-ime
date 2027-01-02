#pragma once

#include "ime_client.h"

#include <fcitx-config/configuration.h>
#include <fcitx-config/option.h>
#include <fcitx-utils/event.h>
#include <fcitx-utils/handlertable.h>
#include <fcitx/addoninstance.h>
#include <fcitx/event.h>
#include <fcitx/inputcontext.h>
#include <fcitx/inputmethodengine.h>
#include <fcitx/instance.h>
#include <fcitx/text.h>

#include <map>
#include <memory>
#include <optional>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>
#include <sys/stat.h>

FCITX_CONFIGURATION(ChengyiImeConfig,
    fcitx::Option<bool> wrongTones{this, "WrongTones", "容許聲調打錯", true};
    fcitx::Option<bool> typoFixing{this, "TypoFixing", "鍵盤鄰近鍵容錯（按到隔壁鍵時自動修正）", false};
    fcitx::Option<int, fcitx::IntConstrain> preeditChars{
        this, "PreeditChars", "預選最多字數（超過時自動送出最前面的詞，0 為不自動送出）", 20,
        fcitx::IntConstrain(0, 50)};
    fcitx::Option<int, fcitx::IntConstrain> pageSize{
        this, "PageSize", "每頁候選數量", 9, fcitx::IntConstrain(1, 9)};);

class ChengyiImeEngine : public fcitx::InputMethodEngineV2 {
public:
    explicit ChengyiImeEngine(fcitx::Instance *instance);
    ~ChengyiImeEngine() override;

    void activate(const fcitx::InputMethodEntry &entry, fcitx::InputContextEvent &event) override;
    void deactivate(const fcitx::InputMethodEntry &entry, fcitx::InputContextEvent &event) override;
    void keyEvent(const fcitx::InputMethodEntry &entry, fcitx::KeyEvent &keyEvent) override;
    void reset(const fcitx::InputMethodEntry &entry, fcitx::InputContextEvent &event) override;

    const fcitx::Configuration *getConfig() const override { return &config_; }
    void setConfig(const fcitx::RawConfig &raw) override;
    void reloadConfig() override;

    void selectCandidate(fcitx::InputContext *ic, int index);

private:
    enum class RightContext { Off, Fast, Full };
    static RightContext defaultRightContext();
    static RightContext parseConfig(const std::string &source, ChengyiImeConfig &config);
    uint64_t idFor(fcitx::InputContext *ic);
    std::optional<uint64_t> knownId(fcitx::InputContext *ic) const;
    void forget(fcitx::InputContext *ic);
    fcitx::InputContext *find(uint64_t id);
    void focusIn(fcitx::InputContext *ic, uint64_t id, uint32_t caps);
    void queueSurrounding(uint64_t id);
    void flushSurrounding(fcitx::InputContext *ic, uint64_t id);
    void flushPendingSurrounding();
    void sendSurrounding(fcitx::InputContext *ic, uint64_t id);
    void syncClient();
    void apply();
    void watchFd();
    void notify(const std::string &text);
    static void onAction(void *user, const ImeAction *a);

    fcitx::Instance *instance_;
    ChengyiImeConfig config_;
    RightContext rightContext_ = RightContext::Full;
    std::optional<struct stat> configFileStamp_;
    bool configFileMissing_ = false;
    ImeClient *client_;
    uint64_t watchedConnection_ = 0;
    uint64_t nextId_ = 1;
    std::unique_ptr<fcitx::EventSourceIO> ioEvent_;
    std::unique_ptr<fcitx::EventSource> pageEvent_;
    std::unique_ptr<fcitx::EventSource> surroundingEvent_;
    std::vector<std::unique_ptr<fcitx::HandlerTableEntry<fcitx::EventHandler>>> watchers_;
    std::map<fcitx::ICUUID, uint64_t> ids_;
    std::unordered_map<uint64_t, fcitx::ICUUID> uuids_;

    struct ActiveContext {
        uint32_t caps;
        int pageSize;
        bool hasSurrounding = false;
        bool symbolPicker = false;
    };
    std::unordered_map<uint64_t, ActiveContext> activeContexts_;
    std::unordered_set<uint64_t> pendingSurrounding_;

    fcitx::Text preedit_;
    uint32_t preeditCursor_ = 0;
    std::vector<std::string> cands_;
    uint32_t candSel_ = 0;
};
