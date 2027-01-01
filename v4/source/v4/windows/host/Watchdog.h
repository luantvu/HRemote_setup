#pragma once
#include <cstdint>

// Without the Windows service nothing restarts the host, so a second copy of
// HRemote4.exe waits beside it and starts it again after a crash or a hang.
namespace tv::watchdog {
void start(uint16_t port);
int run(uintptr_t hostProcess, uint16_t port);
}
