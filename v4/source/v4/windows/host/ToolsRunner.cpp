#include "Tools.h"
#include "SettingsStore.h"
#include "Tailnet.h"
#include "WinFs.h"
#include <windows.h>
#include <algorithm>
#include <string>

namespace tv::tools {
void superviseTools(const std::atomic_bool& quitting) {
    const auto dir = executableDirectory();
    const auto exe = fs::join(dir, L"HRemote4.Tools.exe");
    if (!fs::exists(exe)) return;
    wchar_t local[MAX_PATH]{};
    const DWORD n = GetEnvironmentVariableW(L"LOCALAPPDATA", local, ARRAYSIZE(local));
    if (!n || n >= ARRAYSIZE(local)) return;
    const auto data = fs::join(fs::join(local, L"HRemote4"), L"Tools");
    const auto wait = [&](DWORD ms, HANDLE process) {
        for (DWORD at = 0; at < ms && !quitting; at += 200)
            if (process ? WaitForSingleObject(process, 200) != WAIT_TIMEOUT : (Sleep(200), false)) return;
    };
    DWORD pause = 1000;
    while (!quitting) {
        std::wstring cmd = L"\"" + exe + L"\" -tools \"" + settings::defaultLocalKeyPath() + L"\" -port " +
                           std::to_wstring(kPort) + L" -data \"" + data + L"\" -parent " +
                           std::to_wstring(GetCurrentProcessId());
        STARTUPINFOW si{sizeof(si)};
        PROCESS_INFORMATION pi{};
        const ULONGLONG started = GetTickCount64();
        if (CreateProcessW(exe.c_str(), cmd.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, dir.c_str(), &si, &pi)) {
            CloseHandle(pi.hThread);
            while (!quitting && WaitForSingleObject(pi.hProcess, 0) == WAIT_TIMEOUT) wait(5000, pi.hProcess);
            // On quit the child sees this process end, puts windows back and leaves by itself.
            CloseHandle(pi.hProcess);
        }
        if (GetTickCount64() - started > 60000) pause = 1000;
        wait(pause, nullptr);
        pause = std::min<DWORD>(pause * 2, 60000);
    }
}
} // namespace tv::tools
