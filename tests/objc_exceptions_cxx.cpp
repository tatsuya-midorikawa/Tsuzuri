// M05: a C++ exception, which an Objective-C exception boundary does not catch. The destructor
// would print if the frames were unwound; the search stops at the first Tsuzuri frame instead.
#include <cstdio>

namespace {
struct Noisy {
    // Flushed at once: an abort right after it would drop a buffered line (stdout is a pipe).
    ~Noisy() {
        std::puts("host destructor ran");
        std::fflush(stdout);
    }
};
}  // namespace

extern "C" void tzhost_throw_cxx(void) {
    Noisy noisy;
    throw 42;
}
