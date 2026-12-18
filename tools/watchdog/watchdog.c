#define UNICODE
#define _UNICODE
#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>
#include <stdio.h>
#include <stdlib.h>
#include <wchar.h>

#define ABS_AUTOHIDE    0x0000001
#define ABS_ALWAYSONTOP 0x0000002

#define WATCHDOG_PATH_CAPACITY 1024
#define HEARTBEAT_TIMEOUT_MS 4000
#define HEARTBEAT_MISSES_REQUIRED 3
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
} TrayObservation;

static BOOL IsTaskbarPresented(HWND hwnd);

static BOOL CALLBACK EnumSecondaryTrays(HWND hwnd, LPARAM lParam) {
    WCHAR className[64];
    if (GetClassNameW(hwnd, className, 64) > 0) {
        if (wcscmp(className, L"Shell_SecondaryTrayWnd") == 0) {
            if (lParam) {
                TrayObservation *observation = (TrayObservation *)lParam;
                DWORD pid = 0;
                GetWindowThreadProcessId(hwnd, &pid);
                if (pid == observation->explorerPid) {
                    observation->count++;
                    if (!IsTaskbarPresented(hwnd)) observation->presented = FALSE;
                }
                return TRUE;
            }
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetWindowPos(hwnd, NULL, 0, 0, 0, 0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED);
        }
    }
    return TRUE;
}

static TrayObservation ObserveSecondaryTrays(HWND primary) {
    TrayObservation observation = {0, 0, TRUE};
    if (!primary || !GetWindowThreadProcessId(primary, &observation.explorerPid) ||
        !EnumWindows(EnumSecondaryTrays, (LPARAM)&observation)) {
        observation.presented = FALSE;
    }
    return observation;
}

static BOOL CALLBACK FindTaskband(HWND hwnd, LPARAM lParam) {
    WCHAR className[64];
    if (GetClassNameW(hwnd, className, 64) > 0 && wcscmp(className, L"MSTaskSwWClass") == 0) {
        *(HWND *)lParam = hwnd;
        return FALSE;
    }
    return TRUE;
}

// Mirrors native_tray::tray_is_presented on the Rust side: a WS_VISIBLE tray
// that was parked off every monitor is not a restored taskbar.
static BOOL IsTaskbarPresented(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd) || !IsWindowVisible(hwnd)) return FALSE;
    RECT rc;
    if (!GetWindowRect(hwnd, &rc)) return FALSE;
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
static void RestoreTaskbandProperty(HWND hTray, DWORD dockPid) {
    HWND current = (HWND)GetPropW(hTray, L"TaskbandHWND");
    DWORD ownerPid = 0;
    if (current && IsWindow(current)) {
        GetWindowThreadProcessId(current, &ownerPid);
        if (ownerPid != dockPid) return;
    }
    HWND band = NULL;
    EnumChildWindows(hTray, FindTaskband, (LPARAM)&band);
    if (band && band != current) SetPropW(hTray, L"TaskbandHWND", (HANDLE)band);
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
// "<hwnd> <pid> <left> <top>"; Rust may append generation/seq tokens, which fwscanf intentionally ignores.
// The journal is deleted later only when every entry was restored: a not-yet-created HWND (shell flyout host
// starts late) or a foreign owner keeps the only recovery clue for a later pass, matching flyout_writer.rs.
static FlyoutRestoreStatus RestoreFlyoutPositions(void) {
    WCHAR path[WATCHDOG_PATH_CAPACITY];
    if (!GetJournalPath(L"flyout-positions.txt", path, WATCHDOG_PATH_CAPACITY)) {
        return FLYOUT_JOURNAL_CLEAN;
    }
    FILE *file = _wfopen(path, L"r");
    if (!file) return FLYOUT_JOURNAL_CLEAN;

    FlyoutRestoreStatus status = FLYOUT_JOURNAL_CLEAN;
    unsigned long long handleValue = 0;
    unsigned int processId = 0;
    int left = 0;
    int top = 0;
    while (fwscanf(file, L"%llu %u %d %d", &handleValue, &processId, &left, &top) == 4) {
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

        SetWindowPos(handle, NULL, left, top, 0, 0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    fclose(file);
    return status;
}

// A killed tray host leaves app icons registered with its destroyed window; ask apps to re-register them.
static void BroadcastTaskbarCreated(void) {
    UINT message = RegisterWindowMessageW(L"TaskbarCreated");
    if (message) SendNotifyMessageW((HWND)0xFFFF, message, 0, 0);
}

static void RestoreNativeTaskbars(DWORD dockPid, int expectedSecondary) {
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
    BOOL journalLoaded = FALSE;
    if (hasJournal) {
        FILE *jf = _wfopen(journalPath, L"r");
        if (jf) {
            unsigned int readVal = 0;
            if (fwscanf(jf, L"%u", &readVal) == 1) {
                state = (DWORD)readVal & (ABS_AUTOHIDE | ABS_ALWAYSONTOP);
                journalLoaded = TRUE;
            }
            fclose(jf);
        }
    }

    // 2. Locate primary taskbar
    HWND hPrimary = FindWindowW(L"Shell_TrayWnd", NULL);
    if (!hPrimary) return;
    RestoreTaskbandProperty(hPrimary, dockPid);

    // 2b. Missing or unreadable journal (e.g. the app data was removed by an MSIX uninstall while the
    //     dock was running). A hidden taskbar must still come back, with the Windows defaults: visible,
    //     auto-hide off. A taskbar that is already visible was never hidden by us, so leave the user's own
    //     auto-hide preference untouched and only make sure the secondary taskbars are shown.
    if (!journalLoaded) {
        if (IsWindowVisible(hPrimary)) {
            EnumWindows(EnumSecondaryTrays, 0);
            if (hasFlyoutJournal && flyoutStatus == FLYOUT_JOURNAL_CLEAN
                && DeleteFileW(flyoutPath) == 0 && GetLastError() != ERROR_FILE_NOT_FOUND) {
                DebugLogW(L"Could not delete flyout position recovery journal.");
            }
            DebugLogW(L"No taskbar-state journal and the taskbar is visible; nothing to restore.");
            return;
        }
        DebugLogW(L"No taskbar-state journal; restoring the hidden taskbar with default state.");
        state = 0;
    }

    // 3. Re-assert state and visibility with retries (defeats transient Explorer re-hides)
    for (int attempt = 0; attempt < 3; attempt++) {
        APPBARDATA abd;
        ZeroMemory(&abd, sizeof(abd));
        abd.cbSize = sizeof(APPBARDATA);
        abd.hWnd = hPrimary;
        abd.lParam = (LPARAM)state;
        SHAppBarMessage(ABM_SETSTATE, &abd);

        ShowWindow(hPrimary, SW_SHOW);
        SetWindowPos(hPrimary, NULL, 0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED);

        EnumWindows(EnumSecondaryTrays, 0);

        if (attempt < 2) Sleep(60);
    }

    // 4. Match the Rust path: two CONSECUTIVE presented observations 60 ms
    //    apart. Explorer may re-hide the tray right after we show it; one
    //    positive observation is not enough to delete the only recovery clue.
    int cleanPasses = 0;
    for (int attempt = 0; attempt < 3; attempt++) {
        TrayObservation trays = ObserveSecondaryTrays(hPrimary);
        int available = GetSystemMetrics(SM_CMONITORS) - 1;
        int required = expectedSecondary < available ? expectedSecondary : available;
        APPBARDATA query = {0};
        query.cbSize = sizeof(query);
        query.hWnd = hPrimary;
        DWORD observed = (DWORD)SHAppBarMessage(ABM_GETSTATE, &query);
        if (hPrimary == FindWindowW(L"Shell_TrayWnd", NULL) && IsTaskbarPresented(hPrimary) &&
            trays.presented && trays.count >= required &&
            (observed & (ABS_AUTOHIDE | ABS_ALWAYSONTOP)) == state) {
            cleanPasses++;
            if (cleanPasses >= 2) break;
        } else {
            cleanPasses = 0;
            ShowWindow(hPrimary, SW_SHOW);
            EnumWindows(EnumSecondaryTrays, 0);
        }
        if (attempt < 2) Sleep(60);
    }
    if (cleanPasses < 2) return;

    if (hasJournal && DeleteFileW(journalPath) == 0 && GetLastError() != ERROR_FILE_NOT_FOUND) {
        DebugLogW(L"Could not delete taskbar-state recovery journal.");
    }
    if (hasFlyoutJournal && flyoutStatus == FLYOUT_JOURNAL_CLEAN
        && DeleteFileW(flyoutPath) == 0 && GetLastError() != ERROR_FILE_NOT_FOUND) {
        DebugLogW(L"Could not delete flyout position recovery journal.");
    }
    BroadcastTaskbarCreated();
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
    int expectedSecondary = ObserveSecondaryTrays(FindWindowW(L"Shell_TrayWnd", NULL)).count;
    HANDLE hProcess = OpenProcess(SYNCHRONIZE, FALSE, (DWORD)parentPid);
    if (!hProcess) {
        RestoreNativeTaskbars((DWORD)parentPid, expectedSecondary);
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

    WCHAR heartbeatName[256];
    HANDLE hHeartbeat = NULL;
    if (_snwprintf_s(heartbeatName, 256, _TRUNCATE, L"Local\\OpenTaskbar.Heartbeat.%d.%s", parentPid, token) >= 0) {
        hHeartbeat = OpenEventW(SYNCHRONIZE, FALSE, heartbeatName);
    } else {
        DebugLogW(L"Heartbeat event name was truncated.");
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
        if (waitResult >= WAIT_OBJECT_0 && waitResult < WAIT_OBJECT_0 + waitCount) {
            HANDLE signalled = waitHandles[waitResult - WAIT_OBJECT_0];
            if (signalled == hProcess) {
                // Process death: only a previously signalled clean-exit event
                // makes this a clean shutdown.
                cleanExit = hCleanExit && WaitForSingleObject(hCleanExit, 0) == WAIT_OBJECT_0;
                break;
            }
            if (signalled == hCleanExit) {
                cleanExit = TRUE;
                break;
            }
            if (signalled == hHeartbeat) {
                heartbeatMisses = 0;
                continue;
            }
        }
        if (waitResult == WAIT_TIMEOUT) {
            if (hHeartbeat && ++heartbeatMisses >= HEARTBEAT_MISSES_REQUIRED) break;
            continue;
        }
        break;
    }

    if (hHeartbeat) CloseHandle(hHeartbeat);
    if (hCleanExit) CloseHandle(hCleanExit);
    CloseHandle(hProcess);

    if (!cleanExit) {
        RestoreNativeTaskbars((DWORD)parentPid, expectedSecondary);
    }

    return 0;
}
