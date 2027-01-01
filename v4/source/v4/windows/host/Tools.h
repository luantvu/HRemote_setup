#pragma once
#include <atomic>

namespace tv::tools {
inline constexpr const char* kHeader = "X-HRemote4-Tools";
inline constexpr int kPort = 17591;
// Keeps HRemote4.Tools.exe running in the signed-in user's session until quitting.
void superviseTools(const std::atomic_bool& quitting);
// The tray owns the companion. When the host runs in the Windows service and somebody closed
// the tray, open it again while a viewer needs it. Call every few seconds from one thread.
void reviveTray();
} // namespace tv::tools
