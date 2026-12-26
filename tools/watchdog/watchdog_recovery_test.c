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
static BOOL testVisible;
static DWORD testCloaked;
static RECT testBounds = {0, 0, 1920, 1080};
static RECT testBar;
static WCHAR testProfile[MAX_PATH];
static HWND testStart = (HWND)3;
static HWND testList = (HWND)4;
static BOOL startVisible;
static unsigned rehideChecks;
static int checks;

static LPCWSTR test_class(HWND hwnd) {
    if (hwnd == testStart) return L"Start";
    if (hwnd == testList) return L"MSTaskListWClass";
    return L"Shell_TrayWnd";
}

static void test_show(HWND hwnd) {
    if (hwnd == testStart) startVisible = TRUE;
}

static UINT_PTR test_appbar_message(DWORD message, const APPBARDATA *data) {
    if (data->hWnd != testTray) exit(2);
    if (message == ABM_GETSTATE) {
        // Explorer can hide Start again just before each verification sample.
        if (rehideChecks & 1u) startVisible = FALSE;
        rehideChecks >>= 1;
        checks++;
        return 0;
    }
    return 1;
}

// Model a single Explorer tray and monitor. Keep the watchdog's own discovery,
// presentation checks and file reads in the test.
#define GetShellWindow() ((HWND)1)
#define GetWindowThreadProcessId(hwnd, pid) ((hwnd) ? (*(pid) = 1) : 0)
#define FindWindowExW(parent, after, name, text) ((after) ? NULL : testTray)
#define IsWindow(hwnd) ((hwnd) != NULL)
#define GetClassNameW(hwnd, name, size) (lstrcpynW(name, test_class(hwnd), size) != NULL)
#define IsWindowVisible(hwnd) ((hwnd) == testStart ? startVisible : testVisible)
#define IsChild(parent, hwnd) ((parent) == testTray && ((hwnd) == testStart || (hwnd) == testList))
#define EnumChildWindows(parent, proc, arg) ((proc)(testStart, arg) && (proc)(testList, arg))
#define EnumWindows(proc, arg) ((proc)(testTray, arg))
#define ShowWindow(hwnd, cmd) test_show(hwnd)
#define SetWindowPos(...) TRUE
#define GetPropW(hwnd, name) NULL
#define SetPropW(hwnd, name, value) FALSE
#define OpenDesktopW(...) NULL
#define SendMessageTimeoutW(...) 1
#define SHAppBarMessage(message, data) test_appbar_message(message, data)
#define GetSystemMetrics(index) 1
#define RegisterWindowMessageW(name) 0
#define Sleep(ms) ((void)0)
#define GetWindowRect(hwnd, rect) (*(rect) = testBar, TRUE)
#define DwmGetWindowAttribute(hwnd, attr, out, size) (*(DWORD *)(out) = testCloaked, S_OK)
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

static void check_restore(unsigned rehide, BOOL expected, int expectedChecks, const char *label) {
    WCHAR state[WATCHDOG_PATH_CAPACITY], content[WATCHDOG_PATH_CAPACITY];
    if (!GetJournalPath(L"taskbar-state.txt", state, WATCHDOG_PATH_CAPACITY) ||
        !GetJournalPath(L"taskbar-content.txt", content, WATCHDOG_PATH_CAPACITY)) exit(2);
    save_state(state, "0");
    save_state(content, "3"); // Classic Start and task list.
    startVisible = FALSE;
    rehideChecks = rehide;
    checks = 0;
    BOOL restored = RestoreNativeTaskbars(42, 0);
    BOOL hasState = GetFileAttributesW(state) != INVALID_FILE_ATTRIBUTES;
    BOOL hasContent = GetFileAttributesW(content) != INVALID_FILE_ATTRIBUTES;
    if (restored != expected || checks != expectedChecks || hasState != !expected || hasContent != !expected) {
        fprintf(stderr, "FAIL: %s (restored=%d checks=%d state=%d content=%d)\n",
            label, restored, checks, hasState, hasContent);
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
    check_restore(0, TRUE, 2, "stable after initial reveal");
    check_restore(1, TRUE, 3, "two clean checks after a single re-hide");
    check_restore(2, FALSE, 3, "a re-hide breaks the clean streak");
    check_restore(7, FALSE, 3, "persistent re-hides retain both journals");

    if (!RemoveDirectoryW(directory) || !RemoveDirectoryW(testProfile)) return 2;
    return failures ? 1 : 0;
}
