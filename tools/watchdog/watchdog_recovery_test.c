// Exercise recovery without touching Explorer or a real journal.
// From a Developer Command Prompt in the test output directory:
// cl /W4 /O2 <path>\watchdog_recovery_test.c user32.lib shell32.lib dwmapi.lib
//    ole32.lib oleaut32.lib uiautomationcore.lib uuid.lib /link /subsystem:console
#define UNICODE
#define _UNICODE
#define COBJMACROS
#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>
#include <dwmapi.h>
#include <stdio.h>

static HWND testTray;
static HWND testSecondary;
static int testDisplays = 1;
static BOOL testVisible;
static DWORD testCloaked;
static DWORD secondaryCloaked;
static RECT testBounds = {0, 0, 1920, 1080};
static RECT testBar;
static WCHAR testProfile[MAX_PATH];
static HWND testStart = (HWND)3;
static HWND testList = (HWND)4;
static BOOL startVisible;
static unsigned rehideChecks;
static int checks;
static int stateWrites;
static HWND hideDuringWait;
static BOOL xamlStart;
static int xamlQueries;
static HWND childOverride;
static RECT childRect;
static BOOL missingRect;

static BOOL test_window_rect(HWND hwnd, RECT *rect) {
    if (hwnd == childOverride && missingRect) return FALSE;
    *rect = hwnd == childOverride ? childRect : testBar;
    return TRUE;
}

// Keep the test off the live UI Automation tree. Model a failed worker start.
static HANDLE test_query_thread(LPTHREAD_START_ROUTINE proc) {
    if (!proc) exit(2);
    xamlQueries++;
    return NULL;
}

static void test_sleep(DWORD ms) {
    if (!hideDuringWait || !ms) return;
    if (hideDuringWait == testStart) startVisible = FALSE;
    if (hideDuringWait == testTray) testCloaked = 1;
    if (hideDuringWait == testSecondary) secondaryCloaked = 1;
}

static LPCWSTR test_class(HWND hwnd) {
    if (hwnd == testSecondary) return L"Shell_SecondaryTrayWnd";
    if (hwnd == testStart)
        return xamlStart ? L"Windows.UI.Composition.DesktopWindowContentBridge" : L"Start";
    if (hwnd == testList) return L"MSTaskListWClass";
    return L"Shell_TrayWnd";
}

static void test_show(HWND hwnd) {
    if (hwnd == testTray) testVisible = TRUE;
    if (hwnd == testStart) startVisible = TRUE;
}

static UINT_PTR test_appbar_message(DWORD message, const APPBARDATA *data) {
    if (data->hWnd != testTray) exit(2);
    if (message == ABM_SETSTATE) stateWrites++;
    if (message == ABM_GETSTATE) {
        // Explorer can hide Start again just before each verification sample.
        if (rehideChecks & 1u) startVisible = FALSE;
        rehideChecks >>= 1;
        checks++;
        return 0;
    }
    return 1;
}

// Model Explorer trays and display count. Keep the watchdog's own discovery,
// presentation checks and file reads in the test.
#define GetShellWindow() ((HWND)1)
#define GetWindowThreadProcessId(hwnd, pid) ((hwnd) ? (*(pid) = 1) : 0)
#define FindWindowExW(parent, after, name, text) ((after) ? NULL : testTray)
#define IsWindow(hwnd) ((hwnd) != NULL)
#define GetClassNameW(hwnd, name, size) (lstrcpynW(name, test_class(hwnd), size) != NULL)
#define IsWindowVisible(hwnd) ((hwnd) == testStart ? startVisible : testVisible)
#define IsChild(parent, hwnd) ((parent) == testTray && ((hwnd) == testStart || (hwnd) == testList))
#define EnumChildWindows(parent, proc, arg) ((proc)(testStart, arg) && (proc)(testList, arg))
#define EnumWindows(proc, arg) ((proc)(testTray, arg) && (!testSecondary || (proc)(testSecondary, arg)))
#define ShowWindow(hwnd, cmd) test_show(hwnd)
#define SetWindowPos(...) TRUE
#define GetPropW(hwnd, name) NULL
#define SetPropW(hwnd, name, value) FALSE
#define OpenDesktopW(...) NULL
#define SendMessageTimeoutW(...) 1
#define SHAppBarMessage(message, data) test_appbar_message(message, data)
#define GetSystemMetrics(index) testDisplays
#define RegisterWindowMessageW(name) 0
#define Sleep(ms) test_sleep(ms)
#define CreateThread(attrs, stack, proc, arg, flags, id) test_query_thread(proc)
#define GetWindowRect(hwnd, rect) test_window_rect(hwnd, rect)
#define DwmGetWindowAttribute(hwnd, attr, out, size) \
    (*(DWORD *)(out) = (hwnd) == testSecondary ? secondaryCloaked : testCloaked, S_OK)
#define MonitorFromWindow(hwnd, flags) ((HMONITOR)1)
#define GetMonitorInfoW(monitor, info) ((info)->rcMonitor = testBounds, TRUE)
#define SHGetFolderPathW(hwnd, id, token, flags, path) (wcscpy_s(path, MAX_PATH, testProfile) ? E_FAIL : S_OK)
#define WinMain watchdog_main_unused
#include "watchdog.c"
#undef WinMain

static int failures;

static void check(BOOL expected, const char *label) {
    if (PrimaryTrayIsHidden() != expected) {
        fprintf(stderr, "FAIL: %s\n", label);
        failures++;
    }
}

static void save_state(const WCHAR *path, const char *value) {
    FILE *file = NULL;
    if (_wfopen_s(&file, path, L"wb") || fputs(value, file) < 0 || fclose(file)) {
        fprintf(stderr, "Could not write test journal\n");
        exit(2);
    }
}

static void check_restore(unsigned rehide, int secondaries, BOOL expected, int expectedChecks, const char *label) {
    WCHAR state[WATCHDOG_PATH_CAPACITY], content[WATCHDOG_PATH_CAPACITY];
    if (!GetJournalPath(L"taskbar-state.txt", state, WATCHDOG_PATH_CAPACITY) ||
        !GetJournalPath(L"taskbar-content.txt", content, WATCHDOG_PATH_CAPACITY)) exit(2);
    save_state(state, "0");
    save_state(content, "3"); // Classic Start and task list.
    startVisible = FALSE;
    rehideChecks = rehide;
    checks = 0;
    BOOL restored = RestoreNativeTaskbars(42, secondaries);
    BOOL hasState = GetFileAttributesW(state) != INVALID_FILE_ATTRIBUTES;
    BOOL hasContent = GetFileAttributesW(content) != INVALID_FILE_ATTRIBUTES;
    if (restored != expected || checks != expectedChecks || hasState != !expected || hasContent != !expected) {
        fprintf(stderr, "FAIL: %s (restored=%d checks=%d state=%d content=%d)\n",
            label, restored, checks, hasState, hasContent);
        failures++;
    }
    if ((hasState && !DeleteFileW(state)) || (hasContent && !DeleteFileW(content))) exit(2);
}

static void check_secondary(int displays, BOOL expected, const char *label) {
    testDisplays = displays;
    check_restore(0, 1, expected, expected ? 2 : 3, label);
    // With no journal and an already visible primary, keep the user's preferences.
    stateWrites = 0;
    if (RestoreNativeTaskbars(42, 1) != expected || stateWrites) {
        fprintf(stderr, "FAIL: %s without a journal (writes=%d)\n", label, stateWrites);
        failures++;
    }
    testDisplays = 1;
}

static void check_visible_fallback(BOOL damaged, HWND rehide, const char *label) {
    WCHAR state[WATCHDOG_PATH_CAPACITY], content[WATCHDOG_PATH_CAPACITY];
    if (!GetJournalPath(L"taskbar-state.txt", state, WATCHDOG_PATH_CAPACITY) ||
        !GetJournalPath(L"taskbar-content.txt", content, WATCHDOG_PATH_CAPACITY)) exit(2);
    if (damaged) save_state(state, "0bad");
    save_state(content, "3");
    startVisible = FALSE;
    stateWrites = 0;
    hideDuringWait = rehide;
    BOOL restored = RestoreNativeTaskbars(42, 1);
    hideDuringWait = NULL;
    if (restored != (rehide == NULL) || stateWrites || (!rehide && !startVisible)) {
        fprintf(stderr, "FAIL: %s (restored=%d writes=%d Start=%d)\n",
            label, restored, stateWrites, startVisible);
        failures++;
    }
    testCloaked = secondaryCloaked = 0;
    if ((damaged && !DeleteFileW(state)) || !DeleteFileW(content)) exit(2);
}

static void check_locked_flyout(void) {
    WCHAR path[WATCHDOG_PATH_CAPACITY];
    if (!GetJournalPath(L"flyout-positions.txt", path, WATCHDOG_PATH_CAPACITY)) exit(2);
    save_state(path, "6 1 0 1040\n");
    // A temporary reader can deny other reads while still allowing deletion.
    HANDLE lock = CreateFileW(path, GENERIC_READ, FILE_SHARE_DELETE, NULL, OPEN_EXISTING, 0, NULL);
    if (lock == INVALID_HANDLE_VALUE) exit(2);
    testVisible = startVisible = TRUE;
    BOOL restored = RestoreNativeTaskbars(42, 0);
    if (!CloseHandle(lock)) exit(2);
    if (restored || GetFileAttributesW(path) == INVALID_FILE_ATTRIBUTES) {
        fprintf(stderr, "FAIL: a locked flyout journal must survive until retry\n");
        failures++;
    }
    if (!RestoreNativeTaskbars(42, 0) || GetFileAttributesW(path) != INVALID_FILE_ATTRIBUTES) {
        fprintf(stderr, "FAIL: an unlocked flyout journal should recover on retry\n");
        failures++;
    }
}

static void check_flyout_recovery(const char *records, BOOL expected, const char *label) {
    WCHAR path[WATCHDOG_PATH_CAPACITY];
    if (!GetJournalPath(L"flyout-positions.txt", path, WATCHDOG_PATH_CAPACITY)) exit(2);
    save_state(path, records);
    // The simulated windows all belong to PID 1 and report the tray's position.
    testVisible = startVisible = TRUE;
    BOOL restored = RestoreNativeTaskbars(42, 0);
    BOOL retained = GetFileAttributesW(path) != INVALID_FILE_ATTRIBUTES;
    if (restored != expected || retained != !expected) {
        fprintf(stderr, "FAIL: %s (restored=%d retained=%d)\n", label, restored, retained);
        failures++;
    }
    if (retained && !DeleteFileW(path)) exit(2);
}

static void check_damaged_journal(const char *stateText, const char *contentText,
    BOOL invalidState, const char *label) {
    WCHAR state[WATCHDOG_PATH_CAPACITY], content[WATCHDOG_PATH_CAPACITY];
    if (!GetJournalPath(L"taskbar-state.txt", state, WATCHDOG_PATH_CAPACITY) ||
        !GetJournalPath(L"taskbar-content.txt", content, WATCHDOG_PATH_CAPACITY)) exit(2);
    save_state(state, stateText);
    save_state(content, contentText);
    startVisible = TRUE;
    stateWrites = 0;
    BOOL restored = RestoreNativeTaskbars(42, 0);
    BOOL hasState = GetFileAttributesW(state) != INVALID_FILE_ATTRIBUTES;
    BOOL hasContent = GetFileAttributesW(content) != INVALID_FILE_ATTRIBUTES;
    // An invalid state must not override a visible tray's preferences. A
    // damaged content mask cannot authorize deleting the recovery records.
    if ((invalidState ? stateWrites != 0 : restored) || !hasState || !hasContent) {
        fprintf(stderr, "FAIL: %s (writes=%d state=%d content=%d)\n",
            label, stateWrites, hasState, hasContent);
        failures++;
    }
    if ((hasState && !DeleteFileW(state)) || (hasContent && !DeleteFileW(content))) exit(2);
}

static void check_missing_content(const char *mask, BOOL expectStart, const char *label) {
    WCHAR state[WATCHDOG_PATH_CAPACITY], content[WATCHDOG_PATH_CAPACITY];
    if (!GetJournalPath(L"taskbar-state.txt", state, WATCHDOG_PATH_CAPACITY) ||
        !GetJournalPath(L"taskbar-content.txt", content, WATCHDOG_PATH_CAPACITY)) exit(2);
    save_state(state, "0");
    if (mask) save_state(content, mask);
    startVisible = FALSE;
    rehideChecks = 0;
    BOOL restored = RestoreNativeTaskbars(42, 0);
    if (restored || startVisible != expectStart || GetFileAttributesW(state) == INVALID_FILE_ATTRIBUTES) {
        fprintf(stderr, "FAIL: %s (restored=%d start=%d)\n", label, restored, startVisible);
        failures++;
    }
    if (!DeleteFileW(state) || (mask && !DeleteFileW(content))) exit(2);
}

static void check_default_recovery(BOOL damaged, BOOL visible) {
    WCHAR state[WATCHDOG_PATH_CAPACITY], content[WATCHDOG_PATH_CAPACITY];
    if (!GetJournalPath(L"taskbar-state.txt", state, WATCHDOG_PATH_CAPACITY) ||
        !GetJournalPath(L"taskbar-content.txt", content, WATCHDOG_PATH_CAPACITY)) exit(2);
    if (damaged) {
        save_state(state, "5");
        save_state(content, "16");
    }
    testVisible = visible;
    startVisible = visible;
    stateWrites = 0;
    BOOL restored = RestoreNativeTaskbars(42, 0);
    BOOL hasState = GetFileAttributesW(state) != INVALID_FILE_ATTRIBUTES;
    BOOL hasContent = GetFileAttributesW(content) != INVALID_FILE_ATTRIBUTES;
    if (restored != !damaged || !testVisible || !startVisible || hasState != damaged ||
        hasContent != damaged || (visible && stateWrites)) {
        fprintf(stderr, "FAIL: default recovery (damaged=%d visible=%d restored=%d state=%d content=%d)\n",
            damaged, visible, restored, hasState, hasContent);
        failures++;
    }
    if ((hasState && !DeleteFileW(state)) || (hasContent && !DeleteFileW(content))) exit(2);
}

int main(void) {
    WCHAR temp[MAX_PATH], directory[MAX_PATH], path[WATCHDOG_PATH_CAPACITY];
    DWORD length = GetTempPathW(MAX_PATH, temp);
    if (!length || length >= MAX_PATH ||
        swprintf_s(testProfile, MAX_PATH, L"%sotb-retry-%lu", temp, GetCurrentProcessId()) < 0 ||
        !CreateDirectoryW(testProfile, NULL) ||
        swprintf_s(directory, MAX_PATH, L"%s\\OpenTaskbar", testProfile) < 0 ||
        !CreateDirectoryW(directory, NULL) ||
        swprintf_s(path, WATCHDOG_PATH_CAPACITY, L"%s\\taskbar-state.txt", directory) < 0) return 2;

    check(TRUE, "missing tray");
    testTray = (HWND)2;
    check(TRUE, "hidden tray without a journal");
    testVisible = TRUE;
    testBar = (RECT){0, 1080, 1920, 1120};
    check(FALSE, "off-screen without a journal");
    save_state(path, "1");
    check(FALSE, "user auto-hide");
    save_state(path, "0");
    check(TRUE, "visible flag but entirely off screen");
    testBar.top--;
    check(FALSE, "one-pixel strip still on screen");
    testBar = (RECT){0, 1040, 1920, 1080};
    check(FALSE, "presented tray");
    testCloaked = 1;
    save_state(path, "2");
    check(TRUE, "cloaked always-on-top tray");
    testCloaked = 0;
    check(FALSE, "tray returned while waiting");
    testCloaked = 1;
    save_state(path, "3");
    check(FALSE, "cloaked tray with user auto-hide");
    save_state(path, "");
    check(FALSE, "empty journal");
    save_state(path, "0bad");
    check(FALSE, "malformed journal");
    save_state(path, "4");
    check(FALSE, "unsupported state bits");

    if (!DeleteFileW(path)) return 2;
    testCloaked = 0;
    check_restore(0, 0, TRUE, 2, "stable after initial reveal");
    check_restore(1, 0, TRUE, 3, "two clean checks after a single re-hide");
    check_restore(2, 0, FALSE, 3, "a re-hide breaks the clean streak");
    check_restore(7, 0, FALSE, 3, "persistent re-hides retain both journals");

    childOverride = testStart;
    childRect = (RECT){0, 1000, 40, 1040};
    check_restore(0, 0, FALSE, 3, "Start only touches the top edge of the tray");
    childRect.bottom++;
    check_restore(0, 0, TRUE, 2, "one pixel of Start inside the tray");
    childOverride = testList;
    childRect = (RECT){40, 1040, 40, 1080};
    check_restore(0, 0, FALSE, 3, "empty task list rectangle");
    missingRect = TRUE;
    check_restore(0, 0, FALSE, 3, "unavailable task list rectangle");
    missingRect = FALSE;
    childOverride = NULL;

    check_secondary(2, FALSE, "missing secondary on connected display");
    check_secondary(0, FALSE, "unknown display count keeps the original expectation");
    check_secondary(1, TRUE, "secondary display disconnected");
    testSecondary = (HWND)5;
    check_secondary(2, TRUE, "secondary returned");
    check_secondary(0, TRUE, "secondary returned despite unknown display count");
    secondaryCloaked = 1;
    check_secondary(2, FALSE, "cloaked secondary cannot count as restored");
    secondaryCloaked = 0;
    check_visible_fallback(FALSE, NULL, "visible tray with a stable Start");
    check_visible_fallback(TRUE, NULL, "damaged state still allows a stable restore");
    check_visible_fallback(FALSE, testStart, "Start hides again without state");
    check_visible_fallback(TRUE, testStart, "Start hides again with damaged state");
    check_visible_fallback(FALSE, testTray, "primary cloaks without state");
    check_visible_fallback(TRUE, testSecondary, "secondary cloaks with damaged state");
    testSecondary = NULL;

    xamlStart = TRUE;
    startVisible = FALSE;
    PrimaryContent(testTray, 8);
    if (!startVisible || xamlQueries) {
        fprintf(stderr, "FAIL: revealing the XAML host must not start an unused query\n");
        failures++;
    }
    xamlQueries = 0;
    if (TaskbarsPresented(testTray, 0, 8) || xamlQueries != 1) {
        fprintf(stderr, "FAIL: a visible XAML host without a verified Start is insufficient\n");
        failures++;
    }
    childOverride = testStart;
    childRect = (RECT){1920, 1040, 1960, 1080};
    if (TaskbarsPresented(testTray, 0, 8) || xamlQueries != 1) {
        fprintf(stderr, "FAIL: an out-of-tray XAML host must not trigger a Start query\n");
        failures++;
    }
    childOverride = NULL;
    xamlStart = FALSE;

    check_damaged_journal("5", "3", TRUE, "unknown state bits");
    check_damaged_journal("4294967296", "3", TRUE, "32-bit state overflow wrapping to zero");
    check_damaged_journal("4294967295", "3", TRUE, "u32 max state");
    check_damaged_journal("0bad", "3", TRUE, "trailing state data");
    check_damaged_journal("-1", "3", TRUE, "signed state");
    check_damaged_journal("0", "3bad", FALSE, "trailing content data");
    check_damaged_journal("0", "3 2", FALSE, "multiple content values");
    char oversized[66];
    memset(oversized, '0', sizeof(oversized));
    oversized[64] = '3';
    oversized[65] = '\0';
    check_damaged_journal("0", oversized, FALSE, "oversized content");

    check_missing_content(NULL, TRUE, "legacy journal without a content mask");
    check_missing_content("16", TRUE, "unsupported content bits");
    check_missing_content("0", FALSE, "explicit empty mask");

    check_flyout_recovery("6 1 0 1040 generation=42 seq=1\r\n7 1 -320 10 generation=42 seq=2\n",
        FALSE, "later flyout still moving after a metadata row");
    check_flyout_recovery("6 1 0 1040 generation=42 seq=1\n7 2 0 1040",
        FALSE, "foreign flyout after a metadata row");
    check_flyout_recovery("6 1 0\n1040 2 0 1040\n",
        FALSE, "a short row must not borrow the next window handle");
    check_flyout_recovery("6 1 0 1040\n7 1 0 1040 generation=42 seq=2",
        TRUE, "verified legacy and metadata rows without a final newline");

    char longRow[300] = "6 1 0 1040 ";
    size_t prefix = strlen(longRow);
    memset(longRow + prefix, ' ', sizeof(longRow) - prefix - 1);
    check_flyout_recovery(longRow, FALSE, "an overlong flyout row is not a complete record");
    check_locked_flyout();

    check_default_recovery(FALSE, FALSE);
    check_default_recovery(FALSE, TRUE);
    check_default_recovery(TRUE, FALSE);
    check_default_recovery(TRUE, TRUE);

    DWORD value = 0;
    save_state(path, " \t015\r\n");
    if (!ReadTaskbarValue(path, 15, &value) || value != 15 || ReadTaskbarValue(path, 3, &value)) {
        fprintf(stderr, "FAIL: whitespace, leading zeros or content limit\n");
        failures++;
    }
    save_state(path, oversized + 1);
    if (!ReadTaskbarValue(path, 3, &value) || value != 3) {
        fprintf(stderr, "FAIL: valid 64-byte state\n");
        failures++;
    }
    if (!DeleteFileW(path)) return 2;

    if (!RemoveDirectoryW(directory) || !RemoveDirectoryW(testProfile)) return 2;
    return failures ? 1 : 0;
}
