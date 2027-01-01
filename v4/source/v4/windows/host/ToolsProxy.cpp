// Features HRemote had before version 4 live in a companion process, HRemote4.Tools.exe
// (source in rust/src/tools.rs). It listens on loopback only. This file forwards the
// routes it owns after the usual caller checks have passed.
#include <winsock2.h>
#include <ws2tcpip.h>
#include <mstcpip.h>
#include "HostInternal.h"
#include "Tools.h"
#include "rtc/ToolsInput.h"
#include <mbedtls/sha256.h>
#include <algorithm>
#include <cstdlib>
#include <memory>

namespace tv::host_detail {
namespace {
std::string digest(std::string_view s) {
    unsigned char bytes[32];
    if (mbedtls_sha256((const unsigned char*)s.data(), s.size(), bytes, 0)) return {};
    constexpr char hex[] = "0123456789abcdef";
    std::string out;
    for (auto b : bytes) {
        out += hex[b >> 4];
        out += hex[b & 15];
    }
    return out;
}
constexpr size_t kMaxHead = 65536;
constexpr size_t kMaxUnsized = 256u << 20;

// Tests point the host at a stand-in; a real host never reads the variable.
int toolsPort(bool test) {
    if (!test) return tools::kPort;
    char v[16]{};
    const DWORD n = GetEnvironmentVariableA("HREMOTE4_TOOLS_PORT", v, sizeof(v));
    const int port = n && n < sizeof(v) ? std::atoi(v) : 0;
    return port > 0 && port < 65536 ? port : 1;
}

struct Pipe {
    SOCKET s = INVALID_SOCKET;
    ~Pipe() { if (s != INVALID_SOCKET) closesocket(s); }
    bool open(int port) {
        s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
        if (s == INVALID_SOCKET) return false;
        sockaddr_in at{};
        at.sin_family = AF_INET;
        at.sin_port = htons(static_cast<u_short>(port));
        at.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        BOOL on = TRUE;
        setsockopt(s, IPPROTO_TCP, TCP_NODELAY, reinterpret_cast<const char*>(&on), sizeof(on));
        // Fail at once instead of retrying for two seconds when nothing listens there.
        TCP_INITIAL_RTO_PARAMETERS rto{TCP_INITIAL_RTO_UNSPECIFIED_RTT, TCP_INITIAL_RTO_NO_SYN_RETRANSMISSIONS};
        DWORD got = 0;
        WSAIoctl(s, SIO_TCP_INITIAL_RTO, &rto, sizeof(rto), nullptr, 0, &got, nullptr, nullptr);
        if (connect(s, reinterpret_cast<sockaddr*>(&at), sizeof(at))) return false;
        DWORD ms = 140000; // speech recognition may take two minutes
        setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, reinterpret_cast<const char*>(&ms), sizeof(ms));
        setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, reinterpret_cast<const char*>(&ms), sizeof(ms));
        return true;
    }
    bool send(const char* p, size_t n) {
        while (n) {
            const int sent = ::send(s, p, static_cast<int>(std::min<size_t>(n, 65536)), 0);
            if (sent <= 0) return false;
            p += sent;
            n -= static_cast<size_t>(sent);
        }
        return true;
    }
};

std::string encoded(std::string_view text, bool slash) {
    constexpr char hex[] = "0123456789ABCDEF";
    std::string out;
    for (const unsigned char c : text) {
        if ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-' || c == '_' ||
            c == '.' || c == '~' || (slash && c == '/')) {
            out += static_cast<char>(c);
        } else {
            out += '%';
            out += hex[c >> 4];
            out += hex[c & 15];
        }
    }
    return out;
}
std::string lowered(std::string_view s) {
    std::string out(s);
    for (auto& c : out) if (c >= 'A' && c <= 'Z') c += 'a' - 'A';
    return out;
}
void unavailable(Res& res) {
    replyError(res, "Phần công cụ trên máy đích chưa chạy. Hãy thử lại sau vài giây.", 503);
}

void forward(int port, const std::string& token, const Req& r, Res& res, const http::ContentReader* reader) {
    if (r.has_header("Transfer-Encoding")) return replyError(res, "Content-Length required", 411);
    auto pipe = std::make_shared<Pipe>();
    if (!pipe->open(port)) return unavailable(res);
    std::string head = r.method + " " + encoded(r.path, true);
    char sep = '?';
    for (const auto& [k, v] : r.params) {
        head += sep + encoded(k, false) + "=" + encoded(v, false);
        sep = '&';
    }
    // HTTP/1.0 keeps the answer free of chunked framing.
    head += " HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n";
    head += std::string(tools::kHeader) + ": " + token + "\r\n";
    if (auto type = r.get_header_value("Content-Type"); !type.empty()) head += "Content-Type: " + type + "\r\n";
    if (reader) head += "Content-Length: " + std::to_string(r.contentLength) + "\r\n";
    head += "\r\n";
    if (!pipe->send(head.data(), head.size())) return unavailable(res);
    // The companion may refuse a body early, for example a photo that is too large. Keep
    // draining the caller then, so that the reason still reaches the page.
    bool taking = true;
    if (reader && !(*reader)([&](const char* p, size_t n) {
            if (taking) taking = pipe->send(p, n);
            return true;
        })) return replyError(res, "Upload interrupted", 400);

    std::string got;
    size_t end = std::string::npos;
    char buf[16384];
    while (end == std::string::npos) {
        const int n = recv(pipe->s, buf, sizeof(buf), 0);
        if (n <= 0 || got.size() > kMaxHead) return unavailable(res);
        got.append(buf, static_cast<size_t>(n));
        end = got.find("\r\n\r\n");
    }
    std::string rest = got.substr(end + 4);
    got.resize(end + 2);
    if (got.size() < 13 || !got.starts_with("HTTP/1.")) return unavailable(res);
    const int status = std::atoi(got.c_str() + 9);
    bool sized = false;
    uint64_t size = 0;
    http::Fields headers;
    for (size_t at = got.find("\r\n") + 2; at < got.size();) {
        const size_t eol = got.find("\r\n", at);
        const std::string_view line(got.data() + at, eol - at);
        at = eol + 2;
        const auto colon = line.find(':');
        if (colon == line.npos) continue;
        const std::string name = lowered(line.substr(0, colon));
        auto value = line.substr(colon + 1);
        while (!value.empty() && value.front() == ' ') value.remove_prefix(1);
        if (name == "content-length") {
            sized = true;
            size = std::strtoull(std::string(value).c_str(), nullptr, 10);
        }
        for (const char* keep : {"Content-Type", "Content-Encoding", "Content-Disposition", "Content-Security-Policy", "Cache-Control"})
            if (name == lowered(keep)) headers[keep] = std::string(value);
    }
    res.status = status;
    if (status >= 400) {
        // The page reads errors from {"error": …}; the companion answers in plain text.
        while (rest.size() < 4096) {
            const int n = recv(pipe->s, buf, sizeof(buf), 0);
            if (n <= 0) break;
            rest.append(buf, static_cast<size_t>(n));
        }
        while (!rest.empty() && (rest.back() == '\n' || rest.back() == '\r')) rest.pop_back();
        return replyError(res, rest, status);
    }
    for (auto& [k, v] : headers) res.set_header(k, v);
    if (status == 204 || r.method == "HEAD") return;
    if (!sized) {
        for (int n; (n = recv(pipe->s, buf, sizeof(buf), 0)) > 0;) {
            rest.append(buf, static_cast<size_t>(n));
            if (rest.size() > kMaxUnsized) return unavailable(res);
        }
        res.body = std::move(rest);
        return;
    }
    res.fileSize = size;
    res.provider = [pipe, size, first = std::move(rest)](const http::Sink& sink) {
        uint64_t left = size;
        const size_t head = static_cast<size_t>(std::min<uint64_t>(left, first.size()));
        if (head && !sink(first.data(), head)) return false;
        left -= head;
        char chunk[65536];
        while (left) {
            const int n = recv(pipe->s, chunk, static_cast<int>(std::min<uint64_t>(sizeof(chunk), left)), 0);
            if (n <= 0 || !sink(chunk, static_cast<size_t>(n))) return false;
            left -= static_cast<uint64_t>(n);
        }
        return true;
    };
}
} // namespace

bool isToolRoute(std::string_view path) {
    if (path.starts_with("/api/scan/")) return true;
    for (const char* p : {"/api/scan", "/api/apps", "/api/photo", "/api/attach", "/api/voice", "/api/voice/setup",
                          "/api/shortcuts", "/api/focus", "/api/scroll", "/api/tools", "/api/view", "/api/input",
                          "/api/display", "/api/unlock", "/api/share", "/api/share/photo", "/api/share/photos", "/api/share/end"})
        if (path == p) return true;
    return false;
}

void registerToolRoutes(http::Server& srv, HostState& state) {
    const int port = toolsPort(state.test);
    const std::string token = digest("tools:" + state.localKey);
    tools::InputLink::configure(port, tools::kHeader, token);
    auto get = [port, token](const Req& r, Res& res) { forward(port, token, r, res, nullptr); };
    http::Server::StreamHandler post = [port, token](const Req& r, Res& res, const http::ContentReader& reader) {
        forward(port, token, r, res, &reader);
    };
    for (const char* p : {"/scan/", "/scan/{file}", "/api/scan", "/api/scan/{part}", "/api/apps", "/api/voice",
                          "/api/shortcuts", "/api/focus", "/api/scroll", "/api/tools", "/api/view", "/api/display",
                          "/api/share", "/api/share/photo"}) srv.Get(p, get);
    for (const char* p : {"/api/scan/{part}", "/api/apps", "/api/photo", "/api/attach", "/api/voice",
                          "/api/voice/setup", "/api/shortcuts", "/api/input", "/api/display", "/api/unlock", "/api/share",
                          "/api/share/photos", "/api/share/end"}) srv.Post(p, post);
}
} // namespace tv::host_detail
