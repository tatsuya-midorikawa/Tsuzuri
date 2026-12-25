// Reserves standard descriptors 0, 1, and 2 when closed at executable startup on POSIX (GD02),
// preventing subsequent open/socket/pipe calls from reusing them and capturing stdio traffic.
// Write descriptors are opened O_RDONLY and stdin is opened O_WRONLY so reads/writes still fail
// with EBADF; O_CLOEXEC ensures exec'd children still observe the closed descriptors.
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#if !defined(_WIN32) && !defined(__APPLE__) && !defined(__linux__) && !defined(_POSIX_C_SOURCE)
#define _POSIX_C_SOURCE 200809L
#endif

#include <errno.h>
#include <fcntl.h>
#include <unistd.h>

#define TZ_STD_RESERVE
static int tz_std_absent; // Bit n is set when descriptor n was closed at startup.

__attribute__((constructor)) static void tz_std_reserve(void) {
    for (int fd = 0; fd <= 2; fd++) {
        if (fcntl(fd, F_GETFD) != -1 || errno != EBADF) continue;
        int taken = open("/dev/null", (fd == 0 ? O_WRONLY : O_RDONLY) | O_CLOEXEC);
        if (taken == fd) tz_std_absent |= 1 << fd;
        else if (taken >= 0) close(taken);
    }
}
