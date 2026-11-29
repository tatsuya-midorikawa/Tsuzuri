// M05: a C++ exception, which an Objective-C exception boundary does not catch. The destructor
// would print if the frames were unwound; the search stops at the first Tsuzuri frame instead.
#include <cstdio>

namespace {
struct Noisy {
    ~Noisy() { std::puts("host destructor ran"); }
};
}  // namespace

extern "C" void tzhost_throw_cxx(void) {
    Noisy noisy;
    throw 42;
}
