#pragma once
#include <atomic>

namespace tv::tools {
inline constexpr const char* kHeader = "X-HRemote4-Tools";
inline constexpr int kPort = 17591;
// Keeps HRemote4.Tools.exe running in the signed-in user's session until quitting.
void superviseTools(const std::atomic_bool& quitting);
} // namespace tv::tools
