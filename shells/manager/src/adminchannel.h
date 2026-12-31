#pragma once

#include "ime_client.h"
#include <QtConcurrent/QtConcurrentRun>
#include <memory>

// One in-flight operation per connection. Only the completion touches UI state.
// A pending task keeps its own reference to the client if the window closes.
class AdminChannel {
public:
    explicit AdminChannel(const char *endpoint) : client_(ime_client_new(endpoint), ime_client_free) {}
    bool busy() const { return busy_; }

    template<class Work, class Done>
    void run(QObject *owner, Work work, Done done) {
        if (busy_) return;
        busy_ = true;
        QtConcurrent::run([client = client_, work = std::move(work)] {
            return work(client.get());
        }).then(owner, [this, done = std::move(done)](std::invoke_result_t<Work, ImeClient *> result) {
            busy_ = false;
            done(std::move(result));
        });
    }

private:
    std::shared_ptr<ImeClient> client_;
    bool busy_ = false;
};
