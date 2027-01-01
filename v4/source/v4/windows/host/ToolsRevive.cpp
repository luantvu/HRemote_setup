#include "Tools.h"
#include "SettingsStore.h"
#include "Tailnet.h"
#include "WinFs.h"
#include "process/UserSessionLaunch.h"
#include "rtc/ToolsInput.h"
#include <windows.h>

namespace tv::tools {
void reviveTray() {
    static int misses = 0;
    static ULONGLONG last = 0;
    if (InputLink::reachable()) { misses = 0; return; }
    const ULONGLONG now = GetTickCount64();
    if (++misses < 3 || (last && now - last < 60000)) return;
    last = now;
    misses = 0;
    const auto dir = executableDirectory();
    relaunchAppForCurrentSession(fs::join(dir, L"HRemote4.exe"), dir, false);
}
} // namespace tv::tools
