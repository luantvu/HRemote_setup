#pragma once
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <functional>
#include <mutex>
#include <string>
#include <thread>

namespace tv::tools {
// Input from the HRemote page arrives on the data channel as one JSON message per batch and
// is carried out by the companion process, in the order it was sent. One per session.
class InputLink {
public:
    // Where the companion listens. Set once, before the first session starts.
    static void configure(int port, std::string header, std::string token);
    static bool reachable();

    // refused gets the companion's reason when it turns a batch down.
    explicit InputLink(std::function<void(const std::string&)> refused) : refused_(std::move(refused)) {}
    ~InputLink() { stop(); }
    void push(std::string body);
    void stop(); // returns once the worker has ended

private:
    void run();
    bool post(const std::string& body);

    std::function<void(const std::string&)> refused_;
    std::mutex mutex_;
    std::condition_variable more_;
    std::deque<std::string> queue_;
    std::thread worker_;
    bool stopped_ = false;
    uintptr_t socket_ = ~uintptr_t{0}; // closed by the worker, shut down by stop()
};
} // namespace tv::tools
