#include <winsock2.h>
#include <ws2tcpip.h>
#include <mstcpip.h>
#include "ToolsInput.h"
#include <algorithm>
#include <cstdlib>
#include <string_view>

namespace tv::tools {
namespace {
constexpr size_t kMaxQueued = 2000;
struct Target {
    std::mutex mutex;
    int port = 0;
    std::string header, token;
};
Target& target() {
    static Target t;
    return t;
}

SOCKET dial(int port) {
    SOCKET s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (s == INVALID_SOCKET) return s;
    sockaddr_in at{};
    at.sin_family = AF_INET;
    at.sin_port = htons(static_cast<u_short>(port));
    at.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    BOOL on = TRUE;
    setsockopt(s, IPPROTO_TCP, TCP_NODELAY, reinterpret_cast<const char*>(&on), sizeof(on));
    TCP_INITIAL_RTO_PARAMETERS rto{TCP_INITIAL_RTO_UNSPECIFIED_RTT, TCP_INITIAL_RTO_NO_SYN_RETRANSMISSIONS};
    DWORD got = 0;
    WSAIoctl(s, SIO_TCP_INITIAL_RTO, &rto, sizeof(rto), nullptr, 0, &got, nullptr, nullptr);
    if (connect(s, reinterpret_cast<sockaddr*>(&at), sizeof(at))) {
        closesocket(s);
        return INVALID_SOCKET;
    }
    DWORD ms = 15000;
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, reinterpret_cast<const char*>(&ms), sizeof(ms));
    setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, reinterpret_cast<const char*>(&ms), sizeof(ms));
    return s;
}

bool sendAll(SOCKET s, std::string_view data) {
    while (!data.empty()) {
        const int n = ::send(s, data.data(), static_cast<int>(std::min<size_t>(data.size(), 65536)), 0);
        if (n <= 0) return false;
        data.remove_prefix(static_cast<size_t>(n));
    }
    return true;
}

struct Answer {
    int status = 0; // 0: nothing came back
    bool keep = false;
    std::string body;
};
Answer readAnswer(SOCKET s) {
    Answer out;
    std::string got;
    char buf[4096];
    size_t end;
    while ((end = got.find("\r\n\r\n")) == got.npos) {
        const int n = recv(s, buf, sizeof(buf), 0);
        if (n <= 0 || got.size() > 16384) return out;
        got.append(buf, static_cast<size_t>(n));
    }
    std::string head = got.substr(0, end + 2);
    for (auto& c : head) if (c >= 'A' && c <= 'Z') c += 'a' - 'A';
    if (head.size() < 13 || !head.starts_with("http/1.")) return out;
    out.status = std::atoi(head.c_str() + 9);
    out.keep = head.find("\r\nconnection: close") == head.npos;
    size_t size = 0;
    if (const auto at = head.find("\r\ncontent-length:"); at != head.npos)
        size = static_cast<size_t>(std::strtoul(head.c_str() + at + 17, nullptr, 10));
    else if (out.status != 204) out.keep = false;
    out.body = got.substr(end + 4);
    while (out.body.size() < std::min<size_t>(size, 8192)) {
        const int n = recv(s, buf, sizeof(buf), 0);
        if (n <= 0) { out.keep = false; break; }
        out.body.append(buf, static_cast<size_t>(n));
    }
    if (size > 8192) out.keep = false;
    while (!out.body.empty() && (out.body.back() == '\n' || out.body.back() == '\r')) out.body.pop_back();
    return out;
}
} // namespace

void InputLink::configure(int port, std::string header, std::string token) {
    auto& t = target();
    std::lock_guard lock(t.mutex);
    t.port = port;
    t.header = std::move(header);
    t.token = std::move(token);
}

bool InputLink::reachable() {
    int port;
    {
        auto& t = target();
        std::lock_guard lock(t.mutex);
        port = t.port;
    }
    const SOCKET s = port ? dial(port) : INVALID_SOCKET;
    if (s == INVALID_SOCKET) return false;
    closesocket(s);
    return true;
}

void InputLink::push(std::string body) {
    std::lock_guard lock(mutex_);
    if (stopped_ || queue_.size() >= kMaxQueued) return;
    queue_.push_back(std::move(body));
    if (!worker_.joinable()) worker_ = std::thread([this] { run(); });
    more_.notify_one();
}

void InputLink::stop() {
    std::thread worker;
    {
        std::lock_guard lock(mutex_);
        stopped_ = true;
        queue_.clear();
        if (socket_ != ~uintptr_t{0}) shutdown(static_cast<SOCKET>(socket_), SD_BOTH);
        worker = std::move(worker_);
        more_.notify_all();
    }
    if (worker.joinable()) worker.join();
}

void InputLink::run() {
    for (;;) {
        std::string body;
        {
            std::unique_lock lock(mutex_);
            more_.wait(lock, [this] { return stopped_ || !queue_.empty(); });
            if (stopped_) break;
            body = std::move(queue_.front());
            queue_.pop_front();
        }
        if (!post(body)) {
            // What was queued behind it assumed this batch went through.
            std::lock_guard lock(mutex_);
            queue_.clear();
        }
    }
    std::lock_guard lock(mutex_);
    if (socket_ != ~uintptr_t{0}) closesocket(static_cast<SOCKET>(socket_));
    socket_ = ~uintptr_t{0};
}

bool InputLink::post(const std::string& body) {
    int port;
    std::string head;
    {
        auto& t = target();
        std::lock_guard lock(t.mutex);
        port = t.port;
        head = "POST /api/input HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n" + t.header + ": " + t.token +
               "\r\nContent-Length: " + std::to_string(body.size()) + "\r\n\r\n";
    }
    const std::string request = head + body;
    Answer answer;
    for (int i = 0; i < 2 && !answer.status; ++i) {
        SOCKET s;
        bool fresh = false;
        {
            std::lock_guard lock(mutex_);
            if (stopped_) return false;
            s = static_cast<SOCKET>(socket_);
        }
        if (s == INVALID_SOCKET) {
            fresh = true;
            s = port ? dial(port) : INVALID_SOCKET;
            if (s == INVALID_SOCKET) break;
            std::lock_guard lock(mutex_);
            socket_ = static_cast<uintptr_t>(s);
            if (stopped_) return false;
        }
        if (sendAll(s, request)) answer = readAnswer(s);
        if (!answer.keep) {
            std::lock_guard lock(mutex_);
            closesocket(s);
            socket_ = ~uintptr_t{0};
        }
        if (fresh) break; // only a connection that sat idle may have been closed by the other side
    }
    if (answer.status >= 200 && answer.status < 300) return true;
    {
        std::lock_guard lock(mutex_);
        if (stopped_) return false;
    }
    refused_(answer.status && !answer.body.empty() ? answer.body : "Phần công cụ trên máy đích chưa chạy. Hãy thử lại sau vài giây.");
    return false;
}
} // namespace tv::tools
