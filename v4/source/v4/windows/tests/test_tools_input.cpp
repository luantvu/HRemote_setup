#include <winsock2.h>
#include <ws2tcpip.h>
#include "rtc/ToolsInput.h"
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#define CHECK(cond)                                                                                \
    do {                                                                                           \
        if (!(cond)) {                                                                             \
            std::fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);                   \
            std::abort();                                                                          \
        }                                                                                          \
    } while (0)

namespace {
// A stand-in for the companion: records bodies, refuses "bad", never answers "hang",
// and hangs up after "last" the way a server closes an idle connection.
struct Companion {
    SOCKET ln = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    int port = 0, calls = 0;
    std::mutex mutex;
    std::vector<std::string> seen;
    std::thread thread;
    Companion() {
        sockaddr_in at{};
        at.sin_family = AF_INET;
        at.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        CHECK(bind(ln, reinterpret_cast<sockaddr*>(&at), sizeof(at)) == 0);
        int n = sizeof(at);
        getsockname(ln, reinterpret_cast<sockaddr*>(&at), &n);
        port = ntohs(at.sin_port);
        CHECK(listen(ln, 5) == 0);
        thread = std::thread([this] { serve(); });
    }
    ~Companion() { closesocket(ln); thread.join(); }
    void serve() {
        for (SOCKET s; (s = accept(ln, nullptr, nullptr)) != INVALID_SOCKET; closesocket(s)) {
            { std::lock_guard lock(mutex); ++calls; }
            std::string got;
            for (char buf[1024];;) {
                size_t end;
                while ((end = got.find("\r\n\r\n")) == got.npos) {
                    const int n = recv(s, buf, sizeof(buf), 0);
                    if (n <= 0) break;
                    got.append(buf, size_t(n));
                }
                if (end == got.npos) break;
                CHECK(got.starts_with("POST /api/input HTTP/1.1\r\n") && got.find("X-Test: secret\r\n") != got.npos);
                const size_t size = std::strtoul(got.c_str() + got.find("Content-Length: ") + 16, nullptr, 10);
                while (got.size() < end + 4 + size) {
                    const int n = recv(s, buf, sizeof(buf), 0);
                    if (n <= 0) break;
                    got.append(buf, size_t(n));
                }
                const std::string body = got.substr(end + 4, size);
                got.erase(0, end + 4 + size);
                { std::lock_guard lock(mutex); seen.push_back(body); }
                if (body == "hang") { recv(s, buf, sizeof(buf), 0); break; }
                const std::string answer = body == "bad" ? "HTTP/1.1 409 Conflict\r\nContent-Length: 4\r\n\r\nno!\n" : "HTTP/1.1 204 No Content\r\n\r\n";
                send(s, answer.data(), int(answer.size()), 0);
                if (body == "last") break;
            }
        }
    }
    void wait(size_t n) {
        for (int i = 0; i < 500; ++i) {
            { std::lock_guard lock(mutex); if (seen.size() >= n) return; }
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        CHECK(!"the companion did not see every batch");
    }
};
} // namespace

int main() {
    WSADATA wsa;
    CHECK(WSAStartup(MAKEWORD(2, 2), &wsa) == 0);
    using tv::tools::InputLink;
    std::mutex mutex;
    std::vector<std::string> why;
    auto refused = [&](const std::string& s) { std::lock_guard lock(mutex); why.push_back(s); };
    auto reasons = [&](size_t n) {
        for (int i = 0; i < 500; ++i) {
            { std::lock_guard lock(mutex); if (why.size() >= n) return; }
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        CHECK(!"no reason came back");
    };
    {
        Companion c;
        InputLink::configure(c.port, "X-Test", "secret");
        InputLink link(refused);
        std::vector<std::string> sent;
        for (int i = 0; i < 300; ++i) sent.push_back("batch " + std::to_string(i));
        for (const auto& s : sent) link.push(s);
        c.wait(300);
        CHECK(c.seen == sent && c.calls == 1); // in order, over one connection
        link.push("last");
        c.wait(301);
        std::this_thread::sleep_for(std::chrono::milliseconds(50));
        link.push("again"); // the other side hung up in between
        c.wait(302);
        CHECK(c.seen.back() == "again" && c.calls == 2 && why.empty());
        link.push("bad");
        reasons(1);
        CHECK(why[0] == "no!");
        link.push("hang");
        c.wait(304);
        const auto from = std::chrono::steady_clock::now();
        link.stop(); // must not wait for an answer
        CHECK(std::chrono::steady_clock::now() - from < std::chrono::seconds(2));
        link.push("late");
        CHECK(c.seen.size() == 304 && why.size() == 1);
    }
    InputLink link(refused); // nobody listens there any more
    link.push("x");
    reasons(2);
    CHECK(why[1].size() > 10);
    std::puts("tools input: PASS");
}
