#include "Watchdog.h"
#include "HttpClient.h"
#include "Tailnet.h"
#include "WinFs.h"
#include <windows.h>
#include <string>

namespace tv::watchdog {
namespace {
// Any HTTP answer, even a refusal, means the host still serves.
bool answers(uint16_t port) {
    http::RequestOptions opts;
    return http::requestDirect(L"127.0.0.1", port, opts, 1000, 2000, 2000, 5000).transportOk;
}
} // namespace

void start(uint16_t port) {
    const auto dir = executableDirectory();
    const auto exe = fs::join(dir, L"HRemote4.exe");
    HANDLE self = nullptr;
    if (!DuplicateHandle(GetCurrentProcess(), GetCurrentProcess(), GetCurrentProcess(), &self,
                         SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, TRUE, 0)) return;
    SIZE_T size = 0;
    InitializeProcThreadAttributeList(nullptr, 1, 0, &size);
    std::string storage(size, '\0');
    auto* list = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage.data());
    if (InitializeProcThreadAttributeList(list, 1, 0, &size)) {
        // Only this handle goes to the watcher, never a socket or a mutex of the host.
        if (UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &self, sizeof(self), nullptr, nullptr)) {
            std::wstring cmd = L"\"" + exe + L"\" --watch " + std::to_wstring(reinterpret_cast<uintptr_t>(self)) + L" " +
                               std::to_wstring(port);
            STARTUPINFOEXW si{};
            si.StartupInfo.cb = sizeof(si);
            si.lpAttributeList = list;
            PROCESS_INFORMATION pi{};
            if (CreateProcessW(exe.c_str(), cmd.data(), nullptr, nullptr, TRUE, CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
                               nullptr, dir.c_str(), &si.StartupInfo, &pi)) {
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
            }
        }
        DeleteProcThreadAttributeList(list);
    }
    CloseHandle(self);
}

int run(uintptr_t handle, uint16_t port) {
    const HANDLE host = reinterpret_cast<HANDLE>(handle);
    const ULONGLONG started = GetTickCount64();
    bool served = false;
    int silent = 0;
    while (WaitForSingleObject(host, served ? 10000 : 1000) == WAIT_TIMEOUT) {
        if (answers(port)) {
            served = true;
            silent = 0;
        } else if (served && ++silent >= 6) {
            TerminateProcess(host, 1); // hung for about a minute
            WaitForSingleObject(host, 5000);
            break;
        }
    }
    DWORD code = 0;
    if (!GetExitCodeProcess(host, &code) || code == 0) return 0; // closed on purpose
    CloseHandle(host);
    // A setup that ends the host ends this process too, before the pause is over.
    Sleep(8000);
    if (!served && GetTickCount64() - started < 60000) return 1; // cannot start at all: do not loop
    const auto dir = executableDirectory();
    const auto exe = fs::join(dir, L"HRemote4.exe");
    std::wstring cmd = L"\"" + exe + L"\" --tray";
    STARTUPINFOW si{sizeof(si)};
    PROCESS_INFORMATION pi{};
    if (!CreateProcessW(exe.c_str(), cmd.data(), nullptr, nullptr, FALSE, 0, nullptr, dir.c_str(), &si, &pi)) return 1;
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return 0;
}
} // namespace tv::watchdog
