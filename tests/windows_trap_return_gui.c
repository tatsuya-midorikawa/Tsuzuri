/* W35: C GUI host for `--trap-mode return` on Windows.
 * Inside `WM_TIMER` on a message-only window (`HWND_MESSAGE`), tick 1 calls `tsuzuri_try_div(10, 2)`
 * (status 0), tick 2 calls `tsuzuri_try_div(10, 0)` (status 1, unwinds across Tsuzuri `.pdata` frames
 * without tearing down the message pump), and tick 3 calls `tsuzuri_try_div(7, 1)` (status 0) and
 * closes the window (`PostQuitMessage(7)` -> exit code 7).
 * With `--raw-trap`, calls `tz_div(1, 0)` outside any boundary (W07 fail-fast `0xC000001D`). */
#undef NDEBUG
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef UNICODE
#define UNICODE
#endif
#include <assert.h>
#include <stdint.h>
#include <string.h>
#include <windows.h>

#include "trap_return_plain.h"

int64_t e14_reenter(int64_t value) { return value; }
void e14_host_buffer(tsuzuri_i64_buffer *out, int64_t count) {
    out->ptr = tsuzuri_alloc(count * (int64_t)sizeof *out->ptr);
    out->len = count;
    for (int64_t index = 0; index < count; ++index) out->ptr[index] = index;
}

static int g_tick = 0;
static int g_exit_code = 1;

static LRESULT CALLBACK trap_gui_wndproc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_TIMER && wparam == 1) {
        tsuzuri_trap_info trap = { 0, 0 };
        int64_t result = -1;
        ++g_tick;
        if (g_tick == 1) {
            int32_t s = tsuzuri_try_div(&trap, &result, 10, 2);
            if (s != 0 || result != 5) {
                g_exit_code = 11;
                DestroyWindow(hwnd);
            }
        } else if (g_tick == 2) {
            int32_t s = tsuzuri_try_div(&trap, &result, 10, 0);
            if (s != 1 || trap.site == 0 || trap.kind != 1 || result != -1) {
                g_exit_code = 12;
                DestroyWindow(hwnd);
            }
        } else if (g_tick == 3) {
            int32_t s = tsuzuri_try_div(&trap, &result, 7, 1);
            if (s != 0 || result != 7) {
                g_exit_code = 13;
            } else {
                g_exit_code = (int)result;
            }
            KillTimer(hwnd, 1);
            DestroyWindow(hwnd);
        }
        return 0;
    }
    if (msg == WM_DESTROY) {
        PostQuitMessage(g_exit_code);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

int main(int argc, char **argv) {
    if (argc > 1 && strcmp(argv[1], "--raw-trap") == 0) {
        volatile int64_t zero = 0;
        return (int)tz_div(1, zero);
    }

    WNDCLASSEXW wc;
    ZeroMemory(&wc, sizeof wc);
    wc.cbSize = sizeof wc;
    wc.lpfnWndProc = trap_gui_wndproc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"tz-w35-trap-gui";
    if (!RegisterClassExW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) return 2;

    HWND hwnd = CreateWindowExW(0, L"tz-w35-trap-gui", L"trap", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, wc.hInstance, NULL);
    if (!hwnd) return 3;

    UINT_PTR guard = SetTimer(NULL, 0, 5000, NULL);
    if (!SetTimer(hwnd, 1, 10, NULL)) {
        if (guard) KillTimer(NULL, guard);
        DestroyWindow(hwnd);
        return 4;
    }

    MSG msg;
    while (GetMessageW(&msg, NULL, 0, 0) > 0) {
        if (msg.hwnd == NULL && msg.message == WM_TIMER && msg.wParam == guard) {
            g_exit_code = 99;
            if (IsWindow(hwnd)) DestroyWindow(hwnd);
            break;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    if (guard) KillTimer(NULL, guard);
    return (int)msg.wParam;
}
