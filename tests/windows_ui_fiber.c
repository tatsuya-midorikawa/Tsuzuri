/* W28: Win32 UI stack measurement scenarios (`a`..`f`) and `NT_TIB` committed stack reader
 * for `main` vs `Routine.with_locked_thread` fibers.
 * Never calls code under test inside `assert(...)` because `zig cc` defines `NDEBUG` at `-O1+`. */
#undef NDEBUG
#define COBJMACROS
#ifndef UNICODE
#define UNICODE
#endif
#ifndef _UNICODE
#define _UNICODE
#endif
#include <windows.h>
#include <commctrl.h>
#include <objbase.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <wchar.h>

typedef int64_t (*tz_ui_wndproc_fn)(int64_t hwnd, uint32_t msg, uint64_t wparam, int64_t lparam);
typedef BOOL (WINAPI *pfn_InitCommonControlsEx)(const INITCOMMONCONTROLSEX *);
typedef HRESULT (WINAPI *pfn_TaskDialogIndirect)(const TASKDIALOGCONFIG *, int *, int *, BOOL *);

int64_t w28_ui_stack_committed(void) {
    NT_TIB *tib = (NT_TIB *)NtCurrentTeb();
    if (!tib || (uintptr_t)tib->StackBase <= (uintptr_t)tib->StackLimit) return -1;
    return (int64_t)((uintptr_t)tib->StackBase - (uintptr_t)tib->StackLimit);
}

int64_t w28_ui_def_window_proc(int64_t hwnd, uint32_t msg, uint64_t wparam, int64_t lparam) {
    return (int64_t)DefWindowProcW((HWND)(intptr_t)hwnd, (UINT)msg, (WPARAM)wparam, (LPARAM)lparam);
}

int64_t w28_ui_send_message(int64_t hwnd, uint32_t msg, uint64_t wparam, int64_t lparam) {
    return (int64_t)SendMessageW((HWND)(intptr_t)hwnd, (UINT)msg, (WPARAM)wparam, (LPARAM)lparam);
}

static _Thread_local tz_ui_wndproc_fn g_tls_wndproc = NULL;

static LRESULT CALLBACK tz_ui_bridge_wndproc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    tz_ui_wndproc_fn fn = g_tls_wndproc;
    if (fn != NULL) {
        return (LRESULT)fn((int64_t)(intptr_t)hwnd, (uint32_t)msg, (uint64_t)wparam, (int64_t)lparam);
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static int ensure_ui_class(const wchar_t *name, WNDPROC proc) {
    WNDCLASSEXW wc;
    ZeroMemory(&wc, sizeof wc);
    wc.cbSize = sizeof wc;
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = name;
    if (!RegisterClassExW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) return 0;
    return 1;
}

/* Scenario a (1): message-only window (`HWND_MESSAGE`) with Tsuzuri WndProc and depth-64 nested `SendMessageW`. */
static int64_t scenario_a(tz_ui_wndproc_fn wnd_proc) {
    if (!ensure_ui_class(L"tz-w28-msg", tz_ui_bridge_wndproc)) return -(int64_t)GetLastError() - 1000;
    g_tls_wndproc = wnd_proc;
    HWND hwnd = CreateWindowExW(0, L"tz-w28-msg", L"w28-a", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, GetModuleHandleW(NULL), NULL);
    if (!hwnd) {
        g_tls_wndproc = NULL;
        return -(int64_t)GetLastError() - 2000;
    }
    LRESULT depth = SendMessageW(hwnd, WM_APP + 10, 64, 0);
    DestroyWindow(hwnd);
    g_tls_wndproc = NULL;
    if (depth != 65) return -3001;
    return w28_ui_stack_committed();
}

/* Creates and activates a Common-Controls 6.0 activation context from a temporary manifest file. */
static HANDLE activate_comctl6(ULONG_PTR *cookie_out) {
    static const char manifest_xml[] =
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n"
        "<assembly xmlns=\"urn:schemas-microsoft-com:asm.v1\" manifestVersion=\"1.0\">\r\n"
        "  <dependency>\r\n"
        "    <dependentAssembly>\r\n"
        "      <assemblyIdentity type=\"win32\" name=\"Microsoft.Windows.Common-Controls\"\r\n"
        "        version=\"6.0.0.0\" processorArchitecture=\"*\"\r\n"
        "        publicKeyToken=\"6595b64144ccf1df\" language=\"*\"/>\r\n"
        "    </dependentAssembly>\r\n"
        "  </dependency>\r\n"
        "</assembly>\r\n";
    wchar_t temp_dir[MAX_PATH];
    DWORD len = GetTempPathW(MAX_PATH, temp_dir);
    if (len == 0 || len >= MAX_PATH - 64) return INVALID_HANDLE_VALUE;
    wchar_t manifest_path[MAX_PATH];
    static _Atomic uint32_t seq = 0;
    uint32_t id = ++seq;
    swprintf(manifest_path, MAX_PATH, L"%stz-w28-cc6-%lu-%u.manifest", temp_dir, (unsigned long)GetCurrentProcessId(), id);
    HANDLE file = CreateFileW(manifest_path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE) return INVALID_HANDLE_VALUE;
    DWORD written = 0;
    BOOL ok = WriteFile(file, manifest_xml, (DWORD)(sizeof manifest_xml - 1), &written, NULL);
    CloseHandle(file);
    if (!ok || written != (DWORD)(sizeof manifest_xml - 1)) {
        DeleteFileW(manifest_path);
        return INVALID_HANDLE_VALUE;
    }
    ACTCTXW act;
    ZeroMemory(&act, sizeof act);
    act.cbSize = sizeof act;
    act.lpSource = manifest_path;
    HANDLE hctx = CreateActCtxW(&act);
    DeleteFileW(manifest_path);
    if (hctx == INVALID_HANDLE_VALUE) return INVALID_HANDLE_VALUE;
    if (!ActivateActCtx(hctx, cookie_out)) {
        ReleaseActCtx(hctx);
        return INVALID_HANDLE_VALUE;
    }
    return hctx;
}

/* Scenario b (2): Common-Controls 6.0 activation context, 10,000-row report ListView, TreeView, and Tooltip. */
static int64_t scenario_b(tz_ui_wndproc_fn wnd_proc) {
    ULONG_PTR cookie = 0;
    HANDLE hctx = activate_comctl6(&cookie);
    if (hctx == INVALID_HANDLE_VALUE) return -4001;
    HMODULE comctl = LoadLibraryW(L"comctl32.dll");
    if (!comctl) {
        DeactivateActCtx(0, cookie);
        ReleaseActCtx(hctx);
        return -4002;
    }
    pfn_InitCommonControlsEx init_cc = (pfn_InitCommonControlsEx)(void *)GetProcAddress(comctl, "InitCommonControlsEx");
    if (!init_cc) {
        FreeLibrary(comctl);
        DeactivateActCtx(0, cookie);
        ReleaseActCtx(hctx);
        return -4003;
    }
    INITCOMMONCONTROLSEX icc;
    icc.dwSize = sizeof icc;
    icc.dwICC = ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES | ICC_BAR_CLASSES;
    if (!init_cc(&icc)) {
        FreeLibrary(comctl);
        DeactivateActCtx(0, cookie);
        ReleaseActCtx(hctx);
        return -4004;
    }
    if (!ensure_ui_class(L"tz-w28-host", tz_ui_bridge_wndproc)) {
        FreeLibrary(comctl);
        DeactivateActCtx(0, cookie);
        ReleaseActCtx(hctx);
        return -4005;
    }
    g_tls_wndproc = wnd_proc;
    HINSTANCE inst = GetModuleHandleW(NULL);
    HWND parent = CreateWindowExW(0, L"tz-w28-host", L"w28-b", WS_POPUP, 0, 0, 400, 300, NULL, NULL, inst, NULL);
    if (!parent) {
        g_tls_wndproc = NULL;
        FreeLibrary(comctl);
        DeactivateActCtx(0, cookie);
        ReleaseActCtx(hctx);
        return -4006;
    }
    HWND lv = CreateWindowExW(0, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_REPORT, 0, 0, 200, 200, parent, (HMENU)101, inst, NULL);
    HWND tv = CreateWindowExW(0, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE, 200, 0, 200, 200, parent, (HMENU)102, inst, NULL);
    HWND tt = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, NULL, WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
                              CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, parent, NULL, inst, NULL);
    if (!lv || !tv || !tt) {
        DestroyWindow(parent);
        g_tls_wndproc = NULL;
        FreeLibrary(comctl);
        DeactivateActCtx(0, cookie);
        ReleaseActCtx(hctx);
        return -4007;
    }
    LVCOLUMNW col;
    ZeroMemory(&col, sizeof col);
    col.mask = LVCF_TEXT | LVCF_WIDTH;
    col.cx = 120;
    col.pszText = L"Item";
    (void)SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
    (void)SendMessageW(lv, LVM_SETITEMCOUNT, 10000, LVSICF_NOINVALIDATEALL | LVSICF_NOSCROLL);
    wchar_t label[32] = L"row";
    LVITEMW item;
    ZeroMemory(&item, sizeof item);
    item.mask = LVIF_TEXT;
    item.pszText = label;
    for (int i = 0; i < 10000; ++i) {
        item.iItem = i;
        if (SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&item) < 0) {
            DestroyWindow(parent);
            g_tls_wndproc = NULL;
            FreeLibrary(comctl);
            DeactivateActCtx(0, cookie);
            ReleaseActCtx(hctx);
            return -4008;
        }
    }
    TVINSERTSTRUCTW tvi;
    ZeroMemory(&tvi, sizeof tvi);
    tvi.hParent = TVI_ROOT;
    tvi.hInsertAfter = TVI_LAST;
    tvi.item.mask = TVIF_TEXT;
    tvi.item.pszText = L"root";
    HTREEITEM root_item = (HTREEITEM)SendMessageW(tv, TVM_INSERTITEMW, 0, (LPARAM)&tvi);
    tvi.hParent = root_item;
    tvi.item.pszText = L"child";
    (void)SendMessageW(tv, TVM_INSERTITEMW, 0, (LPARAM)&tvi);

    TTTOOLINFOW ti;
    ZeroMemory(&ti, sizeof ti);
    ti.cbSize = (UINT)(offsetof(TTTOOLINFOW, lpszText) + sizeof(LPWSTR));
    ti.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
    ti.hwnd = parent;
    ti.uId = (UINT_PTR)lv;
    ti.lpszText = L"listview tooltip";
    (void)SendMessageW(tt, TTM_ADDTOOLW, 0, (LPARAM)&ti);

    MSG msg;
    while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    DestroyWindow(tt);
    DestroyWindow(parent);
    g_tls_wndproc = NULL;
    int64_t committed = w28_ui_stack_committed();
    FreeLibrary(comctl);
    DeactivateActCtx(0, cookie);
    ReleaseActCtx(hctx);
    return committed;
}

/* Scenario c (3): `TaskDialogIndirect` (`TDF_CALLBACK_TIMER`) closed via `TDM_CLICK_BUTTON` on `TDN_TIMER`. */
static HRESULT CALLBACK task_dialog_cb(HWND hwnd, UINT notification, WPARAM wparam, LPARAM lparam, LONG_PTR ref_data) {
    (void)wparam;
    (void)lparam;
    int *clicked = (int *)ref_data;
    if (notification == TDN_TIMER && clicked != NULL && !*clicked) {
        *clicked = 1;
        SendMessageW(hwnd, TDM_CLICK_BUTTON, IDOK, 0);
    }
    return S_OK;
}

static int64_t scenario_c(void) {
    ULONG_PTR cookie = 0;
    HANDLE hctx = activate_comctl6(&cookie);
    if (hctx == INVALID_HANDLE_VALUE) return -5001;
    HMODULE comctl = LoadLibraryW(L"comctl32.dll");
    if (!comctl) {
        DeactivateActCtx(0, cookie);
        ReleaseActCtx(hctx);
        return -5002;
    }
    pfn_TaskDialogIndirect task_dlg = (pfn_TaskDialogIndirect)(void *)GetProcAddress(comctl, "TaskDialogIndirect");
    if (!task_dlg) {
        FreeLibrary(comctl);
        DeactivateActCtx(0, cookie);
        ReleaseActCtx(hctx);
        return -5003;
    }
    int clicked = 0;
    int button = 0;
    TASKDIALOGCONFIG cfg;
    ZeroMemory(&cfg, sizeof cfg);
    cfg.cbSize = sizeof cfg;
    cfg.hInstance = GetModuleHandleW(NULL);
    cfg.dwFlags = TDF_CALLBACK_TIMER;
    cfg.dwCommonButtons = TDCBF_OK_BUTTON;
    cfg.pszWindowTitle = L"tz-w28";
    cfg.pszMainInstruction = L"TaskDialog fiber stack check";
    cfg.pfCallback = task_dialog_cb;
    cfg.lpCallbackData = (LONG_PTR)&clicked;
    HRESULT hr = task_dlg(&cfg, &button, NULL, NULL);
    int64_t committed = w28_ui_stack_committed();
    FreeLibrary(comctl);
    DeactivateActCtx(0, cookie);
    ReleaseActCtx(hctx);
    if (FAILED(hr) || button != IDOK) return hr < 0 ? (int64_t)hr : -5004;
    return committed;
}

/* Scenario d (4): `MessageBoxW` modal loop closed from the owner window's `SetTimer` callback. */
static BOOL CALLBACK close_msgbox_enum(HWND hwnd, LPARAM lparam) {
    HWND owner = (HWND)lparam;
    if (hwnd == owner) return TRUE;
    wchar_t cls[32];
    if (GetClassNameW(hwnd, cls, 32) > 0 && wcscmp(cls, L"#32770") == 0) {
        HWND ok_btn = GetDlgItem(hwnd, IDOK);
        if (ok_btn != NULL) {
            (void)SendMessageW(hwnd, WM_COMMAND, MAKEWPARAM(IDOK, BN_CLICKED), (LPARAM)ok_btn);
        } else {
            (void)EndDialog(hwnd, IDOK);
        }
        return FALSE;
    }
    return TRUE;
}

static void CALLBACK msgbox_timer_proc(HWND hwnd, UINT msg, UINT_PTR id, DWORD time) {
    (void)msg;
    (void)id;
    (void)time;
    EnumThreadWindows(GetCurrentThreadId(), close_msgbox_enum, (LPARAM)hwnd);
}

static int64_t scenario_d(tz_ui_wndproc_fn wnd_proc) {
    if (!ensure_ui_class(L"tz-w28-mb-owner", tz_ui_bridge_wndproc)) return -6001;
    g_tls_wndproc = wnd_proc;
    HWND owner = CreateWindowExW(0, L"tz-w28-mb-owner", L"w28-d", WS_POPUP, 0, 0, 10, 10, NULL, NULL, GetModuleHandleW(NULL), NULL);
    if (!owner) {
        g_tls_wndproc = NULL;
        return -6002;
    }
    UINT_PTR timer = SetTimer(owner, 1, 20, msgbox_timer_proc);
    if (!timer) {
        DestroyWindow(owner);
        g_tls_wndproc = NULL;
        return -6003;
    }
    int res = MessageBoxW(owner, L"w28 modal check", L"tz-w28", MB_OKCANCEL);
    KillTimer(owner, timer);
    DestroyWindow(owner);
    g_tls_wndproc = NULL;
    if (res != IDOK) return -6004;
    return w28_ui_stack_committed();
}

/* Scenario e (5): STA `IFileOpenDialog` + `IFileDialogEvents::OnFolderChange` -> `IFileDialog::Close(S_FALSE)`. */
typedef struct tz_fde {
    CONST_VTBL IFileDialogEventsVtbl *lpVtbl;
    LONG refs;
    IFileDialog *dialog;
    int closed;
} tz_fde;

static HRESULT STDMETHODCALLTYPE fde_QueryInterface(IFileDialogEvents *This, REFIID riid, void **ppv) {
    if (!ppv) return E_POINTER;
    if (IsEqualIID(riid, &IID_IUnknown) || IsEqualIID(riid, &IID_IFileDialogEvents)) {
        *ppv = This;
        This->lpVtbl->AddRef(This);
        return S_OK;
    }
    *ppv = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE fde_AddRef(IFileDialogEvents *This) {
    tz_fde *self = (tz_fde *)This;
    return (ULONG)InterlockedIncrement(&self->refs);
}
static ULONG STDMETHODCALLTYPE fde_Release(IFileDialogEvents *This) {
    tz_fde *self = (tz_fde *)This;
    return (ULONG)InterlockedDecrement(&self->refs);
}
static HRESULT STDMETHODCALLTYPE fde_OnFileOk(IFileDialogEvents *This, IFileDialog *pfd) {
    (void)This; (void)pfd; return S_OK;
}
static HRESULT STDMETHODCALLTYPE fde_OnFolderChanging(IFileDialogEvents *This, IFileDialog *pfd, IShellItem *psi) {
    (void)This; (void)pfd; (void)psi; return S_OK;
}
static HRESULT STDMETHODCALLTYPE fde_OnFolderChange(IFileDialogEvents *This, IFileDialog *pfd) {
    tz_fde *self = (tz_fde *)This;
    if (!self->closed) {
        self->closed = 1;
        (void)pfd->lpVtbl->Close(pfd, S_FALSE);
    }
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fde_OnSelectionChange(IFileDialogEvents *This, IFileDialog *pfd) {
    (void)This; (void)pfd; return S_OK;
}
static HRESULT STDMETHODCALLTYPE fde_OnShareViolation(IFileDialogEvents *This, IFileDialog *pfd, IShellItem *psi, FDE_SHAREVIOLATION_RESPONSE *resp) {
    (void)This; (void)pfd; (void)psi; if (resp) *resp = FDESVR_DEFAULT; return S_OK;
}
static HRESULT STDMETHODCALLTYPE fde_OnTypeChange(IFileDialogEvents *This, IFileDialog *pfd) {
    (void)This; (void)pfd; return S_OK;
}
static HRESULT STDMETHODCALLTYPE fde_OnOverwrite(IFileDialogEvents *This, IFileDialog *pfd, IShellItem *psi, FDE_OVERWRITE_RESPONSE *resp) {
    (void)This; (void)pfd; (void)psi; if (resp) *resp = FDEOR_DEFAULT; return S_OK;
}

static CONST_VTBL IFileDialogEventsVtbl g_fde_vtbl = {
    fde_QueryInterface,
    fde_AddRef,
    fde_Release,
    fde_OnFileOk,
    fde_OnFolderChanging,
    fde_OnFolderChange,
    fde_OnSelectionChange,
    fde_OnShareViolation,
    fde_OnTypeChange,
    fde_OnOverwrite,
};

static _Thread_local tz_fde *g_tls_fde = NULL;

static void CALLBACK file_dlg_timer_proc(HWND hwnd, UINT msg, UINT_PTR id, DWORD time) {
    (void)hwnd; (void)msg; (void)id; (void)time;
    tz_fde *fde = g_tls_fde;
    if (fde != NULL && fde->dialog != NULL && !fde->closed) {
        fde->closed = 1;
        (void)fde->dialog->lpVtbl->Close(fde->dialog, S_FALSE);
    }
}

static int64_t scenario_e(tz_ui_wndproc_fn wnd_proc) {
    HRESULT hr_init = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    if (FAILED(hr_init)) return (int64_t)hr_init;
    if (!ensure_ui_class(L"tz-w28-fd-owner", tz_ui_bridge_wndproc)) {
        CoUninitialize();
        return -7001;
    }
    g_tls_wndproc = wnd_proc;
    HWND owner = CreateWindowExW(0, L"tz-w28-fd-owner", L"w28-e", WS_POPUP, 0, 0, 10, 10, NULL, NULL, GetModuleHandleW(NULL), NULL);
    if (!owner) {
        g_tls_wndproc = NULL;
        CoUninitialize();
        return -7002;
    }
    IFileOpenDialog *dlg = NULL;
    HRESULT hr = CoCreateInstance(&CLSID_FileOpenDialog, NULL, CLSCTX_INPROC_SERVER, &IID_IFileOpenDialog, (void **)&dlg);
    if (FAILED(hr) || !dlg) {
        DestroyWindow(owner);
        g_tls_wndproc = NULL;
        CoUninitialize();
        return hr < 0 ? (int64_t)hr : -7003;
    }
    tz_fde events;
    events.lpVtbl = &g_fde_vtbl;
    events.refs = 1;
    events.dialog = (IFileDialog *)dlg;
    events.closed = 0;
    DWORD cookie = 0;
    hr = dlg->lpVtbl->Advise(dlg, (IFileDialogEvents *)&events, &cookie);
    if (FAILED(hr)) {
        dlg->lpVtbl->Release(dlg);
        DestroyWindow(owner);
        g_tls_wndproc = NULL;
        CoUninitialize();
        return (int64_t)hr;
    }
    g_tls_fde = &events;
    UINT_PTR timer = SetTimer(owner, 1, 250, file_dlg_timer_proc);
    HRESULT show_hr = dlg->lpVtbl->Show(dlg, owner);
    if (timer) KillTimer(owner, timer);
    g_tls_fde = NULL;
    (void)dlg->lpVtbl->Unadvise(dlg, cookie);
    dlg->lpVtbl->Release(dlg);
    DestroyWindow(owner);
    g_tls_wndproc = NULL;
    int64_t committed = w28_ui_stack_committed();
    CoUninitialize();
    if (FAILED(show_hr) && show_hr != HRESULT_FROM_WIN32(ERROR_CANCELLED)) {
        return (int64_t)show_hr;
    }
    return committed;
}

/* Scenario f (6): `SHCreateDefaultContextMenu` + `IContextMenu::QueryContextMenu` on a real file item. */
static int64_t scenario_f(tz_ui_wndproc_fn wnd_proc) {
    HRESULT hr_init = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    if (FAILED(hr_init)) return (int64_t)hr_init;
    wchar_t temp_dir[MAX_PATH];
    DWORD len = GetTempPathW(MAX_PATH, temp_dir);
    if (len == 0 || len >= MAX_PATH - 64) {
        CoUninitialize();
        return -8001;
    }
    wchar_t sample_path[MAX_PATH];
    static _Atomic uint32_t seq = 0;
    uint32_t id = ++seq;
    swprintf(sample_path, MAX_PATH, L"%stz-w28-ctx-%lu-%u.txt", temp_dir, (unsigned long)GetCurrentProcessId(), id);
    HANDLE file = CreateFileW(sample_path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE) {
        CoUninitialize();
        return -8002;
    }
    DWORD written = 0;
    (void)WriteFile(file, "w28", 3, &written, NULL);
    CloseHandle(file);

    if (!ensure_ui_class(L"tz-w28-cm-owner", tz_ui_bridge_wndproc)) {
        DeleteFileW(sample_path);
        CoUninitialize();
        return -8003;
    }
    g_tls_wndproc = wnd_proc;
    HWND owner = CreateWindowExW(0, L"tz-w28-cm-owner", L"w28-f", WS_POPUP, 0, 0, 10, 10, NULL, NULL, GetModuleHandleW(NULL), NULL);

    PIDLIST_ABSOLUTE pidl = NULL;
    HRESULT hr = SHParseDisplayName(sample_path, NULL, &pidl, 0, NULL);
    if (FAILED(hr) || !pidl) {
        if (owner) DestroyWindow(owner);
        g_tls_wndproc = NULL;
        DeleteFileW(sample_path);
        CoUninitialize();
        return hr < 0 ? (int64_t)hr : -8004;
    }
    IShellFolder *parent = NULL;
    PCUITEMID_CHILD child = NULL;
    hr = SHBindToParent(pidl, &IID_IShellFolder, (void **)&parent, &child);
    if (FAILED(hr) || !parent) {
        CoTaskMemFree((void *)pidl);
        if (owner) DestroyWindow(owner);
        g_tls_wndproc = NULL;
        DeleteFileW(sample_path);
        CoUninitialize();
        return hr < 0 ? (int64_t)hr : -8005;
    }
    DEFCONTEXTMENU dcm;
    ZeroMemory(&dcm, sizeof dcm);
    dcm.hwnd = owner;
    dcm.psf = parent;
    dcm.cidl = 1;
    dcm.apidl = &child;
    IContextMenu *cm = NULL;
    hr = SHCreateDefaultContextMenu(&dcm, &IID_IContextMenu, (void **)&cm);
    if (SUCCEEDED(hr) && cm != NULL) {
        HMENU menu = CreatePopupMenu();
        if (menu != NULL) {
            hr = cm->lpVtbl->QueryContextMenu(cm, menu, 0, 1, 0x7FFF, CMF_NORMAL);
            DestroyMenu(menu);
        } else {
            hr = E_FAIL;
        }
        cm->lpVtbl->Release(cm);
    }
    parent->lpVtbl->Release(parent);
    CoTaskMemFree((void *)pidl);
    if (owner) DestroyWindow(owner);
    g_tls_wndproc = NULL;
    DeleteFileW(sample_path);
    int64_t committed = w28_ui_stack_committed();
    CoUninitialize();
    if (FAILED(hr)) return (int64_t)hr;
    return committed;
}

int64_t w28_ui_scenario(int32_t which, tz_ui_wndproc_fn wnd_proc) {
    switch (which) {
    case 1: return scenario_a(wnd_proc);
    case 2: return scenario_b(wnd_proc);
    case 3: return scenario_c();
    case 4: return scenario_d(wnd_proc);
    case 5: return scenario_e(wnd_proc);
    case 6: return scenario_f(wnd_proc);
    default: return -9999;
    }
}
