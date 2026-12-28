#define UNICODE
#define _UNICODE
#define COBJMACROS
#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>
#include <dwmapi.h>
#include <UIAutomationClient.h>
#include <oleauto.h>
#include <ctype.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

#define ABS_AUTOHIDE    0x0000001
#define ABS_ALWAYSONTOP 0x0000002

#define WATCHDOG_PATH_CAPACITY 1024
#define HEARTBEAT_TIMEOUT_MS 4000
#define HEARTBEAT_MISSES_REQUIRED 3
#define HUNG_CHECKS_REQUIRED 12
#define FINAL_EXIT_TIMEOUT_MS 12000
#define SLOW_RECOVERY_ATTEMPTS 60
#define SLOW_RECOVERY_INTERVAL_MS 5000
#define TOKEN_CAPACITY 128

// Journal write failures are logged by the Rust side; the watchdog only reads
// and deletes journals, but a failed delete is worth a debugger trace because
// it can cause a stale restore on the next crash.
static void DebugLogW(LPCWSTR message) {
    OutputDebugStringW(L"OpenTaskbarWatchdog: ");
    OutputDebugStringW(message);
    OutputDebugStringW(L"\n");
}

static void AttachToDefaultDesktop(void) {
    HDESK hDesk = OpenDesktopW(L"Default", 0, FALSE, GENERIC_ALL);
    if (hDesk) {
        SetThreadDesktop(hDesk);
        CloseDesktop(hDesk);
    }
}

typedef struct {
    DWORD explorerPid;
    int count;
    BOOL presented;
    BOOL show;
} TrayObservation;

static BOOL IsTaskbarPresented(HWND hwnd);

// Window handles can be recycled. Only act on trays owned by the current shell.
static DWORD ShellProcessId(void) {
    HWND shell = GetShellWindow();
    DWORD pid = 0;
    if (shell) GetWindowThreadProcessId(shell, &pid);
    return pid;
}

static BOOL IsShellTray(HWND hwnd, LPCWSTR expectedClass, DWORD shellPid) {
    WCHAR className[64];
    DWORD pid = 0;
    return shellPid && hwnd && IsWindow(hwnd) &&
        GetWindowThreadProcessId(hwnd, &pid) && pid == shellPid &&
        GetClassNameW(hwnd, className, 64) && !lstrcmpiW(className, expectedClass) &&
        ShellProcessId() == shellPid;
}

typedef struct {
    DWORD pid;
    BOOL found;
    BOOL responsiveOrUnknown;
    unsigned int count;
} DockProbe;

static BOOL IsDockWindow(HWND hwnd, DWORD expectedPid) {
    WCHAR className[64];
    DWORD pid = 0;
    return GetWindowThreadProcessId(hwnd, &pid) && pid == expectedPid &&
        GetClassNameW(hwnd, className, 64) && !lstrcmpiW(className, L"OpenTaskBarDock");
}

static BOOL CALLBACK ProbeDockWindow(HWND hwnd, LPARAM param) {
    DockProbe *probe = (DockProbe *)param;
    if (!IsDockWindow(hwnd, probe->pid)) return TRUE;
    probe->found = TRUE;
    // An excessive or changing window set is inconclusive, never grounds for termination.
    if (++probe->count > 16) {
        probe->responsiveOrUnknown = TRUE;
        return FALSE;
    }
    SetLastError(ERROR_SUCCESS);
    LRESULT result = SendMessageTimeoutW(hwnd, WM_NULL, 0, 0,
        SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT, 250, NULL);
    DWORD error = GetLastError();
    if (result || !IsDockWindow(hwnd, probe->pid) || (error && error != ERROR_TIMEOUT))
        probe->responsiveOrUnknown = TRUE;
    return !probe->responsiveOrUnknown;
}

static BOOL DockIsUnresponsive(DWORD pid) {
    DockProbe probe = {pid, FALSE, FALSE, 0};
    // EnumWindows returns FALSE when the callback deliberately stops early.
    BOOL enumerated = EnumWindows(ProbeDockWindow, (LPARAM)&probe);
    return enumerated && probe.found && !probe.responsiveOrUnknown;
}

// Called only after the sustained-miss budget. Never terminate a process on
// heartbeat loss alone, or after a clean/final exit has begun.
static BOOL TryTerminateHungDock(HANDLE process, DWORD pid, HANDLE cleanExit, HANDLE finalExit, HANDLE heartbeat) {
    if (!process || GetProcessId(process) != pid || !cleanExit || !finalExit || !heartbeat ||
        !DockIsUnresponsive(pid) ||
        WaitForSingleObject(heartbeat, 0) != WAIT_TIMEOUT ||
        WaitForSingleObject(cleanExit, 0) != WAIT_TIMEOUT ||
        WaitForSingleObject(finalExit, 0) != WAIT_TIMEOUT ||
        WaitForSingleObject(process, 0) != WAIT_TIMEOUT) return FALSE;
    DebugLogW(L"Dock UI remained unresponsive; terminating the owned parent before recovery.");
    return TerminateProcess(process, 1) && WaitForSingleObject(process, 5000) == WAIT_OBJECT_0;
}

static HWND FindPrimaryTray(void) {
    DWORD pid = ShellProcessId();
    HWND hwnd = NULL;
    if (!pid) return NULL;
    while ((hwnd = FindWindowExW(NULL, hwnd, L"Shell_TrayWnd", NULL)) != NULL) {
        if (IsShellTray(hwnd, L"Shell_TrayWnd", pid)) return hwnd;
    }
    return NULL;
}

static BOOL CALLBACK EnumSecondaryTrays(HWND hwnd, LPARAM lParam) {
    TrayObservation *observation = (TrayObservation *)lParam;
    if (observation && IsShellTray(hwnd, L"Shell_SecondaryTrayWnd", observation->explorerPid)) {
        observation->count++;
        if (observation->show) {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetWindowPos(hwnd, NULL, 0, 0, 0, 0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED);
        }
        if (!IsTaskbarPresented(hwnd)) observation->presented = FALSE;
    }
    return TRUE;
}

static TrayObservation ObserveSecondaryTrays(HWND primary, BOOL show) {
    TrayObservation observation = {0, 0, TRUE, show};
    if (!primary || !GetWindowThreadProcessId(primary, &observation.explorerPid) ||
        !IsShellTray(primary, L"Shell_TrayWnd", observation.explorerPid) ||
        !EnumWindows(EnumSecondaryTrays, (LPARAM)&observation)) {
        observation.presented = FALSE;
    }
    return observation;
}

static BOOL SecondaryTraysRestored(TrayObservation trays, int expected) {
    if (!trays.presented) return FALSE;
    if (trays.count >= expected) return TRUE;
    // A disconnected monitor no longer needs a tray. A failed display query
    // (zero) is not evidence that a monitor was disconnected.
    int displays = GetSystemMetrics(SM_CMONITORS);
    return displays > 0 && trays.count >= displays - 1;
}

typedef struct {
    HWND tray;
    DWORD pid;
    HWND band;
} TaskbandSearch;

static BOOL IsTaskband(HWND hwnd, const TaskbandSearch *search) {
    WCHAR className[64];
    DWORD pid = 0;
    return hwnd && IsChild(search->tray, hwnd) && GetWindowThreadProcessId(hwnd, &pid) &&
        pid == search->pid && GetClassNameW(hwnd, className, 64) > 0 &&
        lstrcmpiW(className, L"MSTaskSwWClass") == 0;
}

static BOOL CALLBACK FindTaskband(HWND hwnd, LPARAM lParam) {
    TaskbandSearch *search = (TaskbandSearch *)lParam;
    if (IsTaskband(hwnd, search)) {
        search->band = hwnd;
        return FALSE;
    }
    return TRUE;
}

typedef struct {
    HWND primary;
    DWORD pid;
    DWORD reveal;
    DWORD visible;
    BOOL xamlHost;
    RECT trayRect;
} TrayContent;

static BOOL CALLBACK ObserveTrayContent(HWND hwnd, LPARAM lParam) {
    TrayContent *content = (TrayContent *)lParam;
    WCHAR className[64];
    DWORD pid = 0, bit = 0;
    if (!IsChild(content->primary, hwnd) || !GetWindowThreadProcessId(hwnd, &pid) || pid != content->pid ||
        !GetClassNameW(hwnd, className, 64)) return TRUE;
    if (!lstrcmpiW(className, L"Start")) bit = 1;
    else if (!lstrcmpiW(className, L"MSTaskListWClass")) bit = 2;
    else if (!lstrcmpiW(className, L"MSTaskSwWClass")) bit = 4;
    else if (!lstrcmpiW(className, L"Windows.UI.Composition.DesktopWindowContentBridge")) bit = 8;
    if (!bit) return TRUE;
    if (content->reveal) {
        if ((content->reveal & bit) && !IsWindowVisible(hwnd)) ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        return TRUE;
    }

    // Match native_tray::enumerate_content: WS_VISIBLE alone also includes
    // empty children and children that Explorer placed outside the tray.
    RECT rect, overlap;
    if (IsWindowVisible(hwnd) && GetWindowRect(hwnd, &rect) &&
        IntersectRect(&overlap, &rect, &content->trayRect)) {
        if (bit == 8) content->xamlHost = TRUE;
        else content->visible |= bit;
    }
    return TRUE;
}

// UIA providers can stall independently of Explorer's window thread. Keep at
// most one query alive and bound the wait for each query.
typedef struct { HWND tray; DWORD pid; } StartQuery;
static volatile LONG startQueryRunning = 0;

static DWORD WINAPI QueryXamlStart(LPVOID parameter) {
    StartQuery query = *(StartQuery *)parameter;
    free(parameter);
    BOOL found = FALSE;
    HRESULT initialized = CoInitializeEx(NULL, COINIT_MULTITHREADED);
    IUIAutomation *automation = NULL;
    IUIAutomation2 *bounded = NULL;
    IUIAutomationCondition *condition = NULL;
    IUIAutomationElement *root = NULL;
    IUIAutomationElementArray *elements = NULL;
    DPI_AWARENESS_CONTEXT previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    VARIANT value;
    VariantInit(&value);
    RECT trayRect;
    if (FAILED(initialized) || !previous) goto done;
    if (FAILED(CoCreateInstance(&CLSID_CUIAutomation8, NULL, CLSCTX_INPROC_SERVER,
        &IID_IUIAutomation, (void **)&automation)) ||
        FAILED(IUIAutomation_QueryInterface(automation, &IID_IUIAutomation2, (void **)&bounded)) ||
        FAILED(IUIAutomation2_put_ConnectionTimeout(bounded, 500)) ||
        FAILED(IUIAutomation2_put_TransactionTimeout(bounded, 500))) goto done;
    if (!IsShellTray(query.tray, L"Shell_TrayWnd", query.pid) ||
        !GetWindowRect(query.tray, &trayRect)) goto done;
    V_VT(&value) = VT_BSTR;
    V_BSTR(&value) = SysAllocString(L"StartButton");
    if (!V_BSTR(&value) ||
        FAILED(IUIAutomation_CreatePropertyCondition(automation, UIA_AutomationIdPropertyId, value, &condition)) ||
        FAILED(IUIAutomation_ElementFromHandle(automation, query.tray, &root)) ||
        FAILED(IUIAutomationElement_FindAll(root, TreeScope_Descendants, condition, &elements))) goto done;
    int length = 0;
    if (FAILED(IUIAutomationElementArray_get_Length(elements, &length))) goto done;
    for (int i = 0; i < length && i < 16 && !found; ++i) {
        IUIAutomationElement *element = NULL;
        int pid = 0, type = 0;
        BOOL offscreen = TRUE;
        RECT rect;
        if (SUCCEEDED(IUIAutomationElementArray_GetElement(elements, i, &element))) {
            if (SUCCEEDED(IUIAutomationElement_get_CurrentProcessId(element, &pid)) && (DWORD)pid == query.pid &&
                SUCCEEDED(IUIAutomationElement_get_CurrentControlType(element, &type)) && type == UIA_ButtonControlTypeId &&
                SUCCEEDED(IUIAutomationElement_get_CurrentIsOffscreen(element, &offscreen)) && !offscreen &&
                SUCCEEDED(IUIAutomationElement_get_CurrentBoundingRectangle(element, &rect)) &&
                rect.right > rect.left && rect.bottom > rect.top &&
                rect.right > trayRect.left && rect.left < trayRect.right &&
                rect.bottom > trayRect.top && rect.top < trayRect.bottom) found = TRUE;
            IUIAutomationElement_Release(element);
        }
    }
done:
    VariantClear(&value);
    if (elements) IUIAutomationElementArray_Release(elements);
    if (root) IUIAutomationElement_Release(root);
    if (condition) IUIAutomationCondition_Release(condition);
    if (bounded) IUIAutomation2_Release(bounded);
    if (automation) IUIAutomation_Release(automation);
    if (SUCCEEDED(initialized)) CoUninitialize();
    if (previous) SetThreadDpiAwarenessContext(previous);
    InterlockedExchange(&startQueryRunning, 0);
    return found ? 1 : 0;
}

static BOOL XamlStartPresent(HWND tray, DWORD pid) {
    if (InterlockedCompareExchange(&startQueryRunning, 1, 0) != 0) return FALSE;
    StartQuery *query = (StartQuery *)malloc(sizeof(*query));
    if (!query) {
        InterlockedExchange(&startQueryRunning, 0);
        return FALSE;
    }
    query->tray = tray;
    query->pid = pid;
    HANDLE thread = CreateThread(NULL, 0, QueryXamlStart, query, 0, NULL);
    if (!thread) {
        free(query);
        InterlockedExchange(&startQueryRunning, 0);
        return FALSE;
    }
    DWORD exitCode = 0;
    if (WaitForSingleObject(thread, 900) == WAIT_OBJECT_0) GetExitCodeThread(thread, &exitCode);
    CloseHandle(thread);
    return exitCode == 1 && IsShellTray(tray, L"Shell_TrayWnd", pid);
}

static DWORD PrimaryContent(HWND primary, DWORD reveal) {
    TrayContent content = {primary, ShellProcessId(), reveal, 0, FALSE, {0}};
    if (!IsShellTray(primary, L"Shell_TrayWnd", content.pid) ||
        (!reveal && !GetWindowRect(primary, &content.trayRect))) return 0;
    EnumChildWindows(primary, ObserveTrayContent, (LPARAM)&content);
    // Only a read-only sample uses the result of the bounded UIA query.
    if (!reveal && content.xamlHost && !(content.visible & 1) && (content.visible & (2 | 4)) &&
        XamlStartPresent(primary, content.pid)) content.visible |= 8;
    return IsShellTray(primary, L"Shell_TrayWnd", content.pid) ? content.visible : 0;
}

static BOOL ContentIsRestored(DWORD expected, DWORD visible) {
    BOOL ready = (visible & (1 | 8)) && (visible & (2 | 4));
    DWORD required = expected & ~(1u | 8u);
    return ready && (visible & required) == required;
}

// Mirrors native_tray::tray_is_presented on the Rust side: a WS_VISIBLE tray
// that was parked off every monitor is not a restored taskbar.
static BOOL IsTaskbarPresented(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd) || !IsWindowVisible(hwnd)) return FALSE;
    RECT rc;
    if (!GetWindowRect(hwnd, &rc)) return FALSE;
    DWORD cloaked = 0;
    if (FAILED(DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked))) || cloaked) return FALSE;
    if (rc.right <= rc.left || rc.bottom <= rc.top) return FALSE;
    HMONITOR monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
    if (!monitor) return FALSE;
    MONITORINFO info;
    ZeroMemory(&info, sizeof(info));
    info.cbSize = sizeof(info);
    if (!GetMonitorInfoW(monitor, &info)) return FALSE;
    RECT bounds = info.rcMonitor;
    return rc.right > bounds.left && rc.left < bounds.right
        && rc.bottom > bounds.top && rc.top < bounds.bottom;
}

// The dock points the tray's "TaskbandHWND" property at its own window to receive ITaskbarList
// calls (overlay badges). If the dock died or hung while holding it, hand it back to Explorer's
// band so app overlays, progress and thumbnail buttons reach the native taskbar again.
static BOOL RestoreTaskbandProperty(HWND hTray, DWORD dockPid) {
    TaskbandSearch search = {hTray, ShellProcessId(), NULL};
    if (!IsShellTray(hTray, L"Shell_TrayWnd", search.pid)) return FALSE;
    HWND current = (HWND)GetPropW(hTray, L"TaskbandHWND");
    if (!current || IsTaskband(current, &search)) return TRUE;
    DWORD ownerPid = 0;
    if (current && IsWindow(current)) {
        WCHAR className[64];
        if (!GetWindowThreadProcessId(current, &ownerPid) || ownerPid != dockPid ||
            !GetClassNameW(current, className, 64) || lstrcmpiW(className, L"OpenTaskbarOverlayIconTap")) {
            return FALSE; // A live foreign property must never be overwritten.
        }
    }
    EnumChildWindows(hTray, FindTaskband, (LPARAM)&search);
    if (!search.band || !IsShellTray(hTray, L"Shell_TrayWnd", search.pid) ||
        !IsTaskband(search.band, &search) || (HWND)GetPropW(hTray, L"TaskbandHWND") != current) return FALSE;
    return SetPropW(hTray, L"TaskbandHWND", (HANDLE)search.band) &&
        (HWND)GetPropW(hTray, L"TaskbandHWND") == search.band && IsTaskband(search.band, &search);
}

// A zero state is valid. Reject an absent or unresponsive shell separately.
static BOOL TaskbarMessage(HWND tray, DWORD message, APPBARDATA *data, UINT_PTR *result) {
    DWORD pid = ShellProcessId();
    if (!IsShellTray(tray, L"Shell_TrayWnd", pid) ||
        !SendMessageTimeoutW(tray, WM_NULL, 0, 0, SMTO_ABORTIFHUNG | SMTO_BLOCK, 250, NULL)) return FALSE;
    if (!IsShellTray(tray, L"Shell_TrayWnd", pid)) return FALSE;
    *result = SHAppBarMessage(message, data);
    return IsShellTray(tray, L"Shell_TrayWnd", pid) &&
        SendMessageTimeoutW(tray, WM_NULL, 0, 0, SMTO_ABORTIFHUNG | SMTO_BLOCK, 250, NULL) != 0;
}

typedef enum FlyoutRestoreStatus {
    FLYOUT_JOURNAL_CLEAN = 0,
    FLYOUT_JOURNAL_DEFERRED = 1,
    FLYOUT_JOURNAL_FOREIGN = 2
} FlyoutRestoreStatus;

static BOOL GetJournalPath(LPCWSTR fileName, WCHAR *path, DWORD capacity) {
    if (!fileName || !path || capacity == 0) return FALSE;
    // Resolve LocalAppData through the Windows Shell API rather than the
    // process environment block so a caller cannot redirect journal reads
    // or deletes by spoofing LOCALAPPDATA.
    WCHAR localAppData[MAX_PATH] = {0};
    if (FAILED(SHGetFolderPathW(NULL, CSIDL_LOCAL_APPDATA, NULL, SHGFP_TYPE_CURRENT, localAppData))) {
        return FALSE;
    }
    if (localAppData[0] == L'\0' || wcsstr(localAppData, L"..") != NULL) {
        return FALSE;
    }
    // Reject UNC paths and non-basename file names as defense-in-depth.
    if (localAppData[0] == L'\\' && localAppData[1] == L'\\') {
        return FALSE;
    }
    if (wcschr(fileName, L'\\') != NULL || wcschr(fileName, L'/') != NULL || wcsstr(fileName, L"..") != NULL) {
        return FALSE;
    }
    return _snwprintf_s(path, capacity, _TRUNCATE, L"%s\\OpenTaskbar\\%s", localAppData, fileName) >= 0;
}

// Returns Start/Search/Control Center to the positions recorded before the dock anchored them. The journal is
// atomic (written via flyout-positions.txt.tmp by BOTH the reference writer and Rust flyout_writer) and PID-checked
// so a recycled HWND can never be moved by a stale entry. The four scanned fields are the shared wire format
// "<hwnd> <pid> <left> <top>" with optional generation/seq tokens on the same line.
// The journal is deleted later only when every entry was restored: a not-yet-created HWND (shell flyout host
// starts late) or a foreign owner keeps the only recovery clue for a later pass, matching flyout_writer.rs.
static FlyoutRestoreStatus RestoreFlyoutPositions(void) {
    WCHAR path[WATCHDOG_PATH_CAPACITY];
    if (!GetJournalPath(L"flyout-positions.txt", path, WATCHDOG_PATH_CAPACITY)) {
        return FLYOUT_JOURNAL_CLEAN;
    }
    FILE *file = _wfopen(path, L"rb");
    if (!file) return errno == ENOENT ? FLYOUT_JOURNAL_CLEAN : FLYOUT_JOURNAL_DEFERRED;

    // Both Rust writers emit at most 16 rows. Scan one at a time so metadata
    // cannot stop the next read or a short row consume the next window handle.
    FlyoutRestoreStatus status = FLYOUT_JOURNAL_CLEAN;
    char line[256];
    for (int row = 0; row < 16 && fgets(line, sizeof(line), file); ++row) {
        if (!strchr(line, '\n') && !feof(file)) {
            status = FLYOUT_JOURNAL_DEFERRED;
            break;
        }
        unsigned long long handleValue;
        unsigned int processId;
        int left, top;
        if (sscanf_s(line, "%llu %u %d %d", &handleValue, &processId, &left, &top) != 4 ||
            !handleValue || (UINT_PTR)handleValue != handleValue) continue;
        HWND handle = (HWND)(UINT_PTR)handleValue;
        if (!IsWindow(handle)) {
            status = FLYOUT_JOURNAL_DEFERRED;
            continue;
        }

        DWORD actualProcessId = 0;
        GetWindowThreadProcessId(handle, &actualProcessId);
        if (actualProcessId != (DWORD)processId) {
            if (status != FLYOUT_JOURNAL_DEFERRED) status = FLYOUT_JOURNAL_FOREIGN;
            continue;
        }

        RECT rect;
        DWORD verifiedPid = 0;
        if (!SetWindowPos(handle, NULL, left, top, 0, 0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) ||
            !GetWindowThreadProcessId(handle, &verifiedPid) || verifiedPid != processId ||
            !GetWindowRect(handle, &rect) || rect.left != left || rect.top != top) {
            status = FLYOUT_JOURNAL_DEFERRED;
        }
    }
    if (ferror(file)) status = FLYOUT_JOURNAL_DEFERRED;
    fclose(file);
    return status;
}

// A killed tray host leaves app icons registered with its destroyed window; ask apps to re-register them.
static void BroadcastTaskbarCreated(void) {
    UINT message = RegisterWindowMessageW(L"TaskbarCreated");
    if (message) SendNotifyMessageW((HWND)0xFFFF, message, 0, 0);
}

// Like journal.rs, accept one decimal value with surrounding whitespace.
// Reading one extra byte distinguishes a 64-byte record from a longer prefix.
static BOOL ReadTaskbarValue(LPCWSTR path, DWORD maximum, DWORD *value) {
    FILE *file = _wfopen(path, L"rb");
    if (!file) return FALSE;
    unsigned char bytes[65];
    size_t length = fread(bytes, 1, sizeof(bytes), file);
    BOOL complete = !ferror(file) && length < sizeof(bytes);
    fclose(file);
    if (!complete) return FALSE;

    size_t pos = 0;
    while (pos < length && isspace(bytes[pos])) pos++;
    while (pos < length && isspace(bytes[length - 1])) length--;
    if (pos == length) return FALSE;
    DWORD parsed = 0;
    for (; pos < length; pos++) {
        if (bytes[pos] < '0' || bytes[pos] > '9') return FALSE;
        DWORD digit = (DWORD)(bytes[pos] - '0');
        if (digit > maximum || parsed > (maximum - digit) / 10) return FALSE;
        parsed = parsed * 10 + digit;
    }
    *value = parsed;
    return TRUE;
}

// A verification sample must not reveal the windows it is checking.
static BOOL TaskbarsPresented(HWND primary, int expectedSecondary, DWORD content) {
    return primary == FindPrimaryTray() && IsTaskbarPresented(primary) &&
        SecondaryTraysRestored(ObserveSecondaryTrays(primary, FALSE), expectedSecondary) &&
        ContentIsRestored(content, PrimaryContent(primary, 0));
}

static BOOL RestoreNativeTaskbars(DWORD dockPid, int expectedSecondary) {
    AttachToDefaultDesktop();

    // 0. The dock may be gone, but its flyouts are hosted by long-lived shell processes. Put them back first.
    FlyoutRestoreStatus flyoutStatus = RestoreFlyoutPositions();
    WCHAR flyoutPath[WATCHDOG_PATH_CAPACITY] = {0};
    BOOL hasFlyoutJournal = GetJournalPath(L"flyout-positions.txt", flyoutPath, WATCHDOG_PATH_CAPACITY);

    // 1. Read journal if available to recover original auto-hide/always-on-top state. Keep it until the
    //    taskbar is actually visible; deleting it on an Explorer restart would destroy the only recovery clue.
    WCHAR journalPath[WATCHDOG_PATH_CAPACITY] = {0};
    BOOL hasJournal = GetJournalPath(L"taskbar-state.txt", journalPath, WATCHDOG_PATH_CAPACITY);
    DWORD state = 0;
    BOOL journalLoaded = hasJournal &&
        ReadTaskbarValue(journalPath, ABS_AUTOHIDE | ABS_ALWAYSONTOP, &state);
    DWORD content = 0;
    WCHAR contentPath[WATCHDOG_PATH_CAPACITY] = {0};
    BOOL hasContent = GetJournalPath(L"taskbar-content.txt", contentPath, WATCHDOG_PATH_CAPACITY);
    BOOL contentLoaded = hasContent && ReadTaskbarValue(contentPath, 15, &content);
    // A damaged state file is still a pending recovery. As in taskbar.rs,
    // require the saved content mask before confirming any pending restore.
    BOOL pending = journalLoaded || (hasJournal && GetFileAttributesW(journalPath) != INVALID_FILE_ATTRIBUTES);

    // 2. Locate primary taskbar
    HWND hPrimary = FindPrimaryTray();
    if (!hPrimary) return FALSE;
    BOOL bandRestored = RestoreTaskbandProperty(hPrimary, dockPid);

    // 2b. Missing or unreadable journal (e.g. the app data was removed by an MSIX uninstall while the
    //     dock was running). A hidden taskbar must still come back, with the Windows defaults: visible,
    //     auto-hide off. If the primary tray is already visible, preserve the user's auto-hide
    //     preference while restoring secondary trays and recorded children.
    if (!journalLoaded) {
        if (IsWindowVisible(hPrimary)) {
            ObserveSecondaryTrays(hPrimary, TRUE);
            if (content) PrimaryContent(hPrimary, content);
            if (hasFlyoutJournal && flyoutStatus == FLYOUT_JOURNAL_CLEAN
                && DeleteFileW(flyoutPath) == 0 && GetLastError() != ERROR_FILE_NOT_FOUND) {
                DebugLogW(L"Could not delete flyout position recovery journal.");
            }
            if ((pending && !contentLoaded) || flyoutStatus != FLYOUT_JOURNAL_CLEAN || !bandRestored)
                return FALSE;
            // Explorer can undo the reveal even when no AppBar state was written.
            if (!TaskbarsPresented(hPrimary, expectedSecondary, content)) return FALSE;
            Sleep(60);
            return TaskbarsPresented(hPrimary, expectedSecondary, content);
        }
        DebugLogW(L"No taskbar-state journal; restoring the hidden taskbar with default state.");
        state = 0;
    }

    // Older journals have no content mask. Like the Rust restore path, try
    // Start, the task list and the task band without treating a guess as proof.
    DWORD reveal = contentLoaded ? content : (1u | 2u | 4u);

    // 3. Re-assert state and visibility with retries (defeats transient Explorer re-hides)
    for (int attempt = 0; attempt < 3; attempt++) {
        if (hPrimary != FindPrimaryTray()) return FALSE;
        APPBARDATA abd;
        ZeroMemory(&abd, sizeof(abd));
        abd.cbSize = sizeof(APPBARDATA);
        abd.hWnd = hPrimary;
        abd.lParam = (LPARAM)state;
        UINT_PTR result = 0;
        if (!TaskbarMessage(hPrimary, ABM_SETSTATE, &abd, &result)) return FALSE;
        bandRestored = RestoreTaskbandProperty(hPrimary, dockPid);

        ShowWindow(hPrimary, SW_SHOW);
        SetWindowPos(hPrimary, NULL, 0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED);

        ObserveSecondaryTrays(hPrimary, TRUE);
        if (reveal) PrimaryContent(hPrimary, reveal);

        if (attempt < 2) Sleep(60);
    }

    // 4. Match the Rust path: two CONSECUTIVE presented observations 60 ms
    //    apart. Explorer may re-hide the tray right after we show it; one
    //    positive observation is not enough to delete the only recovery clue.
    //    Observe children without revealing them. Only retry after a failed check.
    int cleanPasses = 0;
    for (int attempt = 0; attempt < 3; attempt++) {
        APPBARDATA query = {0};
        query.cbSize = sizeof(query);
        query.hWnd = hPrimary;
        UINT_PTR observed = 0;
        BOOL stateObserved = TaskbarMessage(hPrimary, ABM_GETSTATE, &query, &observed);
        bandRestored = RestoreTaskbandProperty(hPrimary, dockPid);
        if (stateObserved && bandRestored && TaskbarsPresented(hPrimary, expectedSecondary, content) &&
            (observed & (ABS_AUTOHIDE | ABS_ALWAYSONTOP)) == state) {
            cleanPasses++;
            if (cleanPasses >= 2) break;
        } else {
            cleanPasses = 0;
            if (hPrimary != FindPrimaryTray()) return FALSE;
            ShowWindow(hPrimary, SW_SHOW);
            ObserveSecondaryTrays(hPrimary, TRUE);
            if (reveal) PrimaryContent(hPrimary, reveal);
        }
        if (attempt < 2) Sleep(60);
    }
    if (cleanPasses < 2 || flyoutStatus != FLYOUT_JOURNAL_CLEAN || (pending && !contentLoaded)) return FALSE;

    if (hasJournal && DeleteFileW(journalPath) == 0 && GetLastError() != ERROR_FILE_NOT_FOUND) {
        DebugLogW(L"Could not delete taskbar-state recovery journal.");
        return FALSE;
    } else if (hasContent) {
        if (!DeleteFileW(contentPath) && GetLastError() != ERROR_FILE_NOT_FOUND) return FALSE;
    }
    if (hasFlyoutJournal && flyoutStatus == FLYOUT_JOURNAL_CLEAN
        && DeleteFileW(flyoutPath) == 0 && GetLastError() != ERROR_FILE_NOT_FOUND) {
        DebugLogW(L"Could not delete flyout position recovery journal.");
        return FALSE;
    }
    BroadcastTaskbarCreated();
    return TRUE;
}

// The dock uses the existence of this named object as its single-instance
// gate. While it is held, a new dock cannot take over a taskbar that this
// watchdog is restoring for an older session.
static HANDLE AcquireRecoveryLease(void) {
    HANDLE lease = CreateMutexW(NULL, FALSE, L"Local\\OpenTaskbar.SingleInstance");
    if (!lease) {
        DebugLogW(L"Could not acquire the recovery lease.");
    } else if (GetLastError() == ERROR_ALREADY_EXISTS) {
        CloseHandle(lease);
        lease = NULL;
        DebugLogW(L"Another dock owns the session; leaving recovery to it.");
    }
    return lease;
}

static BOOL PrimaryTrayIsHidden(void) {
    HWND tray = FindPrimaryTray();
    if (!tray || !IsWindowVisible(tray)) return TRUE;
    if (IsTaskbarPresented(tray)) return FALSE;

    // A WS_VISIBLE tray can be cloaked or parked outside every monitor. Auto-hide
    // can do that intentionally. Extend recovery only for the exact single-byte
    // states written by journal.rs with auto-hide off (0 or ABS_ALWAYSONTOP).
    WCHAR path[WATCHDOG_PATH_CAPACITY];
    if (!GetJournalPath(L"taskbar-state.txt", path, WATCHDOG_PATH_CAPACITY)) return FALSE;
    FILE *journal = _wfopen(path, L"rb");
    if (!journal) return FALSE;
    int state = fgetc(journal);
    BOOL retry = (state == '0' || state == '0' + ABS_ALWAYSONTOP) &&
        fgetc(journal) == EOF && !ferror(journal);
    fclose(journal);
    return retry;
}

// Explorer may be absent while it restarts. Keep the journal and retry for a
// bounded interval, rediscovering the shell on every attempt.
static void RecoverNativeTaskbars(DWORD dockPid, int expectedSecondary) {
    HANDLE recoveryLease = AcquireRecoveryLease();
    if (!recoveryLease) return;
    for (int attempt = 0; attempt < 20; attempt++) {
        if (RestoreNativeTaskbars(dockPid, expectedSecondary)) {
            CloseHandle(recoveryLease);
            return;
        }
        if (attempt < 19) Sleep(250);
    }
    CloseHandle(recoveryLease);

    // A hung Explorer refuses every quick attempt, and nobody else would show
    // the taskbar once it answers again. Keep trying at a slow pace, but only
    // while the taskbar is hidden, and let a new dock start between attempts.
    for (int attempt = 0; attempt < SLOW_RECOVERY_ATTEMPTS && PrimaryTrayIsHidden(); attempt++) {
        Sleep(SLOW_RECOVERY_INTERVAL_MS);
        recoveryLease = AcquireRecoveryLease();
        if (!recoveryLease) return;
        // Explorer may have recovered while the lease was released.
        if (!PrimaryTrayIsHidden()) {
            CloseHandle(recoveryLease);
            break;
        }
        BOOL restored = RestoreNativeTaskbars(dockPid, expectedSecondary);
        CloseHandle(recoveryLease);
        if (restored) return;
    }
    DebugLogW(L"Taskbar recovery was not verified; retaining the recovery journal.");
}

static BOOL IsHexToken(LPCWSTR token) {
    size_t length = wcslen(token);
    if (length != 16 && length != 32) return FALSE;
    for (size_t i = 0; i < length; i++) {
        WCHAR c = token[i];
        if (!((c >= L'0' && c <= L'9') || (c >= L'a' && c <= L'f') || (c >= L'A' && c <= L'F'))) {
            return FALSE;
        }
    }
    return TRUE;
}

// Mirrors watchdog.rs parse_watchdog_arg: --watchdog=<decimal pid>:<16|32 hex token>.
// Rejecting malformed arguments prevents an injection path into the named-event
// and journal paths, and keeps C/Rust parsing on the same vector.
static BOOL ParseWatchdogArgument(int argc, LPWSTR *argv, int *parentPid, WCHAR *token, DWORD tokenCapacity) {
    *parentPid = 0;
    token[0] = L'\0';
    for (int i = 1; i < argc; i++) {
        if (wcsncmp(argv[i], L"--watchdog=", 11) != 0) continue;
        LPCWSTR data = argv[i] + 11;
        LPCWSTR colon = wcschr(data, L':');
        if (!colon || colon == data) continue;

        DWORD pid = 0;
        BOOL digitsOnly = TRUE;
        for (LPCWSTR p = data; p < colon; p++) {
            if (*p < L'0' || *p > L'9') { digitsOnly = FALSE; break; }
            DWORD digit = (DWORD)(*p - L'0');
            if (pid > (MAXDWORD - digit) / 10) { digitsOnly = FALSE; break; }
            pid = pid * 10 + digit;
        }
        LPCWSTR tokenText = colon + 1;
        if (!digitsOnly || pid == 0 || !IsHexToken(tokenText)) continue;
        if (wcslen(tokenText) >= tokenCapacity) continue;

        *parentPid = (int)pid;
        wcscpy_s(token, tokenCapacity, tokenText);
        return TRUE;
    }
    return FALSE;
}

int WINAPI WinMain(HINSTANCE hInstance, HINSTANCE hPrevInstance, LPSTR lpCmdLine, int nCmdShow) {
    (void)hInstance;
    (void)hPrevInstance;
    (void)lpCmdLine;
    (void)nCmdShow;

    AttachToDefaultDesktop();

    int argc = 0;
    LPWSTR *argv = CommandLineToArgvW(GetCommandLineW(), &argc);
    if (!argv) return 1;
    int parentPid = 0;
    WCHAR token[TOKEN_CAPACITY] = {0};
    BOOL argsValid = ParseWatchdogArgument(argc, argv, &parentPid, token, TOKEN_CAPACITY);
    LocalFree(argv);
    if (!argsValid) return 1;

    // The taskbar may already be hidden. Count actual Explorer trays instead
    // of assuming the user enables a taskbar on every connected display.
    int expectedSecondary = ObserveSecondaryTrays(FindPrimaryTray(), FALSE).count;
    HANDLE hProcess = OpenProcess(SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, (DWORD)parentPid);
    BOOL canTerminate = hProcess != NULL;
    if (!hProcess) hProcess = OpenProcess(SYNCHRONIZE, FALSE, (DWORD)parentPid);
    if (!hProcess) {
        // Access denied is not evidence that the parent exited.
        if (GetLastError() == ERROR_INVALID_PARAMETER)
            RecoverNativeTaskbars((DWORD)parentPid, expectedSecondary);
        else
            DebugLogW(L"Cannot identify the parent process; recovery deferred.");
        return 0;
    }

    WCHAR eventName[256];
    if (_snwprintf_s(eventName, 256, _TRUNCATE, L"Local\\OpenTaskbar.CleanExit.%d.%s", parentPid, token) < 0) {
        DebugLogW(L"Clean-exit event name was truncated.");
        CloseHandle(hProcess);
        return 1;
    }
    HANDLE hCleanExit = OpenEventW(SYNCHRONIZE, FALSE, eventName);
    if (!hCleanExit) DebugLogW(L"Clean-exit event could not be opened; fail-closed on restore.");

    HANDLE hFinalExit = NULL;
    if (_snwprintf_s(eventName, 256, _TRUNCATE, L"Local\\OpenTaskbar.FinalExit.%d.%s", parentPid, token) >= 0)
        hFinalExit = OpenEventW(SYNCHRONIZE, FALSE, eventName);

    WCHAR heartbeatName[256];
    HANDLE hHeartbeat = NULL;
    if (_snwprintf_s(heartbeatName, 256, _TRUNCATE, L"Local\\OpenTaskbar.Heartbeat.%d.%s", parentPid, token) >= 0) {
        hHeartbeat = OpenEventW(SYNCHRONIZE, FALSE, heartbeatName);
    } else {
        DebugLogW(L"Heartbeat event name was truncated.");
    }

    // A recycled PID can open an unrelated process. Both session-specific
    // events disappearing means this watchdog can no longer identify the dock.
    if (!hCleanExit && !hHeartbeat) {
        // The PID may already belong to an unrelated process. The recovery
        // lease protects a newer dock without waiting on that process.
        CloseHandle(hProcess);
        RecoverNativeTaskbars((DWORD)parentPid, expectedSecondary);
        if (hFinalExit) CloseHandle(hFinalExit);
        return 0;
    }

    // No `(DWORD)-1` index sentinels: a missing handle is never a wait index,
    // so WAIT_FAILED can never alias "clean exit" (0 + MAXDWORD).
    HANDLE waitHandles[3];
    DWORD waitCount = 0;
    if (hCleanExit) waitHandles[waitCount++] = hCleanExit;
    waitHandles[waitCount++] = hProcess;
    if (hHeartbeat) waitHandles[waitCount++] = hHeartbeat;

    BOOL cleanExit = FALSE;
    int heartbeatMisses = 0;
    int unresponsiveChecks = 0;
    for (;;) {
        DWORD waitResult = WaitForMultipleObjects(
            waitCount, waitHandles, FALSE, hHeartbeat ? HEARTBEAT_TIMEOUT_MS : INFINITE);

        // Classify errors and abandoned handles as "not clean": restore instead
        // of trusting an ambiguous wait result.
        if (waitResult == WAIT_FAILED) {
            DebugLogW(L"Wait failed; restoring taskbar (fail closed).");
            break;
        }
        if (waitResult >= WAIT_ABANDONED_0 && waitResult < WAIT_ABANDONED_0 + waitCount) {
            DebugLogW(L"Wait abandoned; restoring taskbar (fail closed).");
            break;
        }
        if (waitResult < WAIT_OBJECT_0 + waitCount) {
            HANDLE signalled = waitHandles[waitResult - WAIT_OBJECT_0];
            if (signalled == hProcess) {
                // Process death: only a previously signalled clean-exit event
                // makes this a clean shutdown.
                cleanExit = hCleanExit && hFinalExit &&
                    WaitForSingleObject(hCleanExit, 0) == WAIT_OBJECT_0 &&
                    WaitForSingleObject(hFinalExit, 0) != WAIT_OBJECT_0;
                break;
            }
            if (signalled == hCleanExit) {
                // Intermediate teardown can release the watchdog immediately.
                // On final shutdown, verify again after the dock has exited.
                if (!hFinalExit || WaitForSingleObject(hFinalExit, 0) == WAIT_OBJECT_0) {
                    DWORD exited = WaitForSingleObject(hProcess, FINAL_EXIT_TIMEOUT_MS);
                    // ExitProcess can deadlock in DLL detach after terminating
                    // the dock's own deadline thread. The authenticated final
                    // handoff lets this external process finish that shutdown.
                    if (exited == WAIT_TIMEOUT && canTerminate && hFinalExit &&
                        WaitForSingleObject(hFinalExit, 0) == WAIT_OBJECT_0 &&
                        GetProcessId(hProcess) == (DWORD)parentPid &&
                        WaitForSingleObject(hProcess, 0) == WAIT_TIMEOUT) {
                        DebugLogW(L"Final exit stalled; terminating the owned dock before recovery.");
                        if (TerminateProcess(hProcess, 1))
                            exited = WaitForSingleObject(hProcess, 5000);
                    }
                    // Verify even if termination was denied or timed out. A live,
                    // stuck parent must not cause recovery to be skipped.
                    cleanExit = FALSE;
                    if (exited != WAIT_OBJECT_0) DebugLogW(L"Final exit timed out; verifying recovery.");
                } else {
                    cleanExit = TRUE;
                }
                break;
            }
            if (signalled == hHeartbeat) {
                heartbeatMisses = 0;
                unresponsiveChecks = 0;
                continue;
            }
        }
        if (waitResult == WAIT_TIMEOUT) {
            if (hHeartbeat && ++heartbeatMisses >= HEARTBEAT_MISSES_REQUIRED) {
                // A missing pulse alone can mean the dock suspended its timer.
                // Require repeated failed probes of this process's actual dock
                // windows before terminating our own unresponsive parent.
                if (canTerminate && hCleanExit && hFinalExit && DockIsUnresponsive((DWORD)parentPid)) {
                    if (++unresponsiveChecks >= HUNG_CHECKS_REQUIRED) {
                        if (TryTerminateHungDock(hProcess, (DWORD)parentPid, hCleanExit, hFinalExit, hHeartbeat)) break;
                        unresponsiveChecks = 0;
                    }
                } else {
                    unresponsiveChecks = 0;
                }
                heartbeatMisses = HEARTBEAT_MISSES_REQUIRED;
            }
            continue;
        }
        break;
    }

    if (hHeartbeat) CloseHandle(hHeartbeat);
    if (hCleanExit) CloseHandle(hCleanExit);
    if (hFinalExit) CloseHandle(hFinalExit);
    CloseHandle(hProcess);

    if (!cleanExit) {
        RecoverNativeTaskbars((DWORD)parentPid, expectedSecondary);
    }

    return 0;
}
