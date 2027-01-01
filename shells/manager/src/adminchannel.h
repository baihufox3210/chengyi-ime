#pragma once

#include "ime_client.h"
#include <QtConcurrent/QtConcurrentRun>
#include <memory>
#include <functional>
#include <utility>

// One in-flight operation per connection. Only the completion touches UI state.
// A pending task keeps its own reference to the client if the window closes.
class AdminChannel {
public:
    explicit AdminChannel(const char *endpoint) : client_(ime_client_new(endpoint), ime_client_free) {}
    bool busy() const { return busy_; }

    // Only reads may be coalesced. Never queue a second write.
    bool deferRefresh(std::function<void()> refresh) {
        if (!busy_) return false;
        deferred_ = std::move(refresh);
        return true;
    }

    template<class Work, class Done>
    void run(QObject *owner, Work work, Done done) {
        if (busy_) return;
        busy_ = true;
        QtConcurrent::run([client = client_, work = std::move(work)] {
            return work(client.get());
        }).then(owner, [this, done = std::move(done)](std::invoke_result_t<Work, ImeClient *> result) {
            busy_ = false;
            auto refresh = std::exchange(deferred_, {});
            done(std::move(result));
            if (refresh && !busy_) refresh();
        });
    }

private:
    std::shared_ptr<ImeClient> client_;
    bool busy_ = false;
    std::function<void()> deferred_;
};
