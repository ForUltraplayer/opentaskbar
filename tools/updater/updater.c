#define UNICODE
#define _UNICODE
#include <windows.h>
#include <bcrypt.h>
#include <shellapi.h>
#include <stdarg.h>
#include <wchar.h>
#include <stdlib.h>
#include <string.h>

#define UPDATER_PATH_CAP 2048
#define GRACEFUL_WAIT_MS 12000
#define SWAP_RETRIES     25
#define SWAP_SLEEP_MS    200
#define SHA256_SIZE      32
#define MAX_PAYLOAD_SIZE (128LL * 1024 * 1024)
#define UPDATER_LOG_MAX_BYTES (256LL * 1024)

// Append one bounded, non-sensitive line to
// %LOCALAPPDATA%\OpenTaskbar\logs\updater.log. Never log payload paths,
// command lines, digests or tokens: PIDs, result codes and Win32 errors are
// enough to attribute a failed update.
static void UpdaterLog(const WCHAR *format, ...) {
    WCHAR message[1024];
    va_list args;
    va_start(args, format);
    _vsnwprintf_s(message, _countof(message), _TRUNCATE, format, args);
    va_end(args);

    WCHAR base[UPDATER_PATH_CAP];
    DWORD length = GetEnvironmentVariableW(L"LOCALAPPDATA", base, UPDATER_PATH_CAP);
    if (length == 0 || length >= UPDATER_PATH_CAP) {
        return;
    }
    WCHAR dir[UPDATER_PATH_CAP];
    if (_snwprintf_s(dir, UPDATER_PATH_CAP, _TRUNCATE, L"%ls\\OpenTaskbar\\logs", base) < 0) {
        return;
    }
    WCHAR parent[UPDATER_PATH_CAP];
    if (_snwprintf_s(parent, UPDATER_PATH_CAP, _TRUNCATE, L"%ls\\OpenTaskbar", base) < 0) {
        return;
    }
    CreateDirectoryW(parent, NULL);
    CreateDirectoryW(dir, NULL);
    WCHAR path[UPDATER_PATH_CAP];
    if (_snwprintf_s(path, UPDATER_PATH_CAP, _TRUNCATE, L"%ls\\updater.log", dir) < 0) {
        return;
    }
    HANDLE file = CreateFileW(path, FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE,
        NULL, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE) {
        return;
    }
    LARGE_INTEGER size;
    if (GetFileSizeEx(file, &size) && size.QuadPart > UPDATER_LOG_MAX_BYTES) {
        SetFilePointer(file, 0, NULL, FILE_BEGIN);
        SetEndOfFile(file);
    }
    SYSTEMTIME now;
    GetLocalTime(&now);
    WCHAR line[1200];
    _snwprintf_s(line, _countof(line), _TRUNCATE,
        L"[%04u-%02u-%02u %02u:%02u:%02u] %ls\r\n",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond, message);
    char utf8[4096];
    int bytes = WideCharToMultiByte(CP_UTF8, 0, line, -1, utf8, sizeof(utf8), NULL, NULL);
    if (bytes > 1) {
        DWORD written = 0;
        WriteFile(file, utf8, (DWORD)(bytes - 1), &written, NULL);
    }
    CloseHandle(file);
}

typedef struct {
    DWORD pid;
} CloseEnumCtx;

static BOOL CALLBACK ClosePidWindowsProc(HWND hwnd, LPARAM lParam) {
    CloseEnumCtx *ctx = (CloseEnumCtx *)lParam;
    DWORD wpid = 0;
    GetWindowThreadProcessId(hwnd, &wpid);
    if (wpid == ctx->pid) {
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
    }
    return TRUE;
}

static BOOL CloseAndWaitPid(DWORD pid, LPCWSTR exePath) {
    if (pid == 0) {
        return TRUE;
    }
    HANDLE hProc = OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!hProc) {
        return GetLastError() == ERROR_INVALID_PARAMETER;
    }
    WCHAR imagePath[UPDATER_PATH_CAP];
    DWORD len = UPDATER_PATH_CAP;
    DWORD wait = WaitForSingleObject(hProc, 0);
    if (wait == WAIT_TIMEOUT &&
        QueryFullProcessImageNameW(hProc, 0, imagePath, &len) &&
        CompareStringOrdinal(imagePath, -1, exePath, -1, TRUE) == CSTR_EQUAL) {
        CloseEnumCtx ctx = {pid};
        EnumWindows(ClosePidWindowsProc, (LPARAM)&ctx);
        wait = WaitForSingleObject(hProc, GRACEFUL_WAIT_MS);
    } else if (wait == WAIT_TIMEOUT) {
        // A Settings process can exit before the image query completes.
        wait = WaitForSingleObject(hProc, 0);
    }
    CloseHandle(hProc);
    return wait == WAIT_OBJECT_0;
}

static int HexDigit(WCHAR digit) {
    if (digit >= L'0' && digit <= L'9') return digit - L'0';
    if (digit >= L'a' && digit <= L'f') return digit - L'a' + 10;
    if (digit >= L'A' && digit <= L'F') return digit - L'A' + 10;
    return -1;
}

static BOOL ParseDigest(LPCWSTR text, BYTE digest[SHA256_SIZE]) {
    if (!text || wcslen(text) != 2 * SHA256_SIZE) {
        return FALSE;
    }
    for (size_t i = 0; i < SHA256_SIZE; ++i) {
        int high = HexDigit(text[2 * i]);
        int low = HexDigit(text[2 * i + 1]);
        if (high < 0 || low < 0) {
            return FALSE;
        }
        digest[i] = (BYTE)((high << 4) | low);
    }
    return TRUE;
}

// Verify the exact bytes installed, including across the elevation boundary.
// The new file inherits the installation directory's security descriptor.
static BOOL StagePayload(HANDLE source, HANDLE output, const BYTE expected[SHA256_SIZE]) {
    LARGE_INTEGER len;
    if (!GetFileSizeEx(source, &len) || len.QuadPart < 2 || len.QuadPart > MAX_PAYLOAD_SIZE) {
        return FALSE;
    }
    BCRYPT_ALG_HANDLE algorithm = NULL;
    BCRYPT_HASH_HANDLE hash = NULL;
    BOOL ok = FALSE;
    if (BCryptOpenAlgorithmProvider(&algorithm, BCRYPT_SHA256_ALGORITHM, NULL, 0) < 0 ||
        BCryptCreateHash(algorithm, &hash, NULL, 0, NULL, 0, 0) < 0) {
        goto cleanup;
    }

    BYTE buffer[64 * 1024];
    BYTE digest[SHA256_SIZE];
    LONGLONG remaining = len.QuadPart;
    while (remaining > 0) {
        DWORD count = remaining > (LONGLONG)sizeof(buffer) ? sizeof(buffer) : (DWORD)remaining;
        DWORD read = 0, written = 0;
        if (!ReadFile(source, buffer, count, &read, NULL) || read != count ||
            (remaining == len.QuadPart && (buffer[0] != 'M' || buffer[1] != 'Z')) ||
            BCryptHashData(hash, buffer, read, 0) < 0 ||
            !WriteFile(output, buffer, read, &written, NULL) || written != read) {
            goto cleanup;
        }
        remaining -= read;
    }
    if (BCryptFinishHash(hash, digest, sizeof(digest), 0) >= 0 &&
        memcmp(digest, expected, sizeof(digest)) == 0) {
        // Ask Windows to validate the image before closing any app windows.
        HANDLE image = CreateFileMappingW(source, NULL, PAGE_READONLY | SEC_IMAGE_NO_EXECUTE, 0, 0, NULL);
        if (image) {
            CloseHandle(image);
            ok = FlushFileBuffers(output);
        }
    }

cleanup:
    if (hash) BCryptDestroyHash(hash);
    if (algorithm) BCryptCloseAlgorithmProvider(algorithm, 0);
    return ok;
}

static BOOL LaunchExecutable(LPCWSTR exePath) {
    WCHAR dir[UPDATER_PATH_CAP];
    if (wcsncpy_s(dir, UPDATER_PATH_CAP, exePath, _TRUNCATE) != 0) {
        return FALSE;
    }
    WCHAR *lastSlash = wcsrchr(dir, L'\\');
    if (lastSlash && lastSlash[1]) {
        lastSlash[1] = L'\0';
    }
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    ZeroMemory(&si, sizeof(si));
    ZeroMemory(&pi, sizeof(pi));
    si.cb = sizeof(si);
    BOOL ok = CreateProcessW(
        exePath,
        NULL,
        NULL,
        NULL,
        FALSE,
        DETACHED_PROCESS | CREATE_DEFAULT_ERROR_MODE,
        NULL,
        lastSlash ? dir : NULL,
        &si,
        &pi
    );
    if (ok) {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    return ok;
}

int WINAPI wWinMain(HINSTANCE hInstance, HINSTANCE hPrevInstance, LPWSTR lpCmdLine, int nCmdShow) {
    (void)hInstance;
    (void)hPrevInstance;
    (void)lpCmdLine;
    (void)nCmdShow;
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);

    int argc = 0;
    LPWSTR *argv = CommandLineToArgvW(GetCommandLineW(), &argc);
    if (!argv) {
        return 1;
    }

    DWORD dockPid = 0;
    DWORD settingsPid = 0;
    LPCWSTR srcPath = NULL;
    LPCWSTR dstPath = NULL;
    LPCWSTR sha256 = NULL;

    for (int i = 1; i < argc; i++) {
        if (wcsncmp(argv[i], L"--pid=", 6) == 0) {
            dockPid = (DWORD)wcstoul(argv[i] + 6, NULL, 10);
        } else if (wcsncmp(argv[i], L"--settings-pid=", 15) == 0) {
            settingsPid = (DWORD)wcstoul(argv[i] + 15, NULL, 10);
        } else if (wcsncmp(argv[i], L"--src=", 6) == 0) {
            srcPath = argv[i] + 6;
        } else if (wcsncmp(argv[i], L"--dst=", 6) == 0) {
            dstPath = argv[i] + 6;
        } else if (wcsncmp(argv[i], L"--sha256=", 9) == 0) {
            sha256 = argv[i] + 9;
        }
    }

    BYTE expected[SHA256_SIZE];
    if (!srcPath || !dstPath || !srcPath[0] || !dstPath[0] || !ParseDigest(sha256, expected)) {
        UpdaterLog(L"invalid arguments");
        LocalFree(argv);
        return 2;
    }
    UpdaterLog(L"start dockPid=%lu settingsPid=%lu", dockPid, settingsPid);

    WCHAR bakPath[UPDATER_PATH_CAP], newPath[UPDATER_PATH_CAP], lockPath[UPDATER_PATH_CAP];
    unsigned long pid = GetCurrentProcessId();
    if (_snwprintf_s(bakPath, UPDATER_PATH_CAP, _TRUNCATE, L"%ls.bak.%lu", dstPath, pid) < 0 ||
        _snwprintf_s(newPath, UPDATER_PATH_CAP, _TRUNCATE, L"%ls.new.%lu", dstPath, pid) < 0 ||
        _snwprintf_s(lockPath, UPDATER_PATH_CAP, _TRUNCATE, L"%ls.update-lock", dstPath) < 0) {
        UpdaterLog(L"could not build update paths");
        LocalFree(argv);
        return 4;
    }

    // Serialize all updaters for this destination, including Settings and the watcher.
    HANDLE lock = CreateFileW(lockPath, GENERIC_WRITE, 0, NULL, CREATE_NEW,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_DELETE_ON_CLOSE, NULL);
    if (lock == INVALID_HANDLE_VALUE) {
        UpdaterLog(L"another updater holds the lock (error=%lu)", GetLastError());
        LocalFree(argv);
        return 4;
    }

    int result = 3;
    BOOL staged = FALSE;
    BOOL dockClosed = FALSE;
    HANDLE source = CreateFileW(srcPath, GENERIC_READ | DELETE, FILE_SHARE_READ, NULL,
        OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (source == INVALID_HANDLE_VALUE) {
        UpdaterLog(L"staged payload could not be opened (error=%lu)", GetLastError());
        goto cleanup;
    }
    // Preserve any recovery backup left by a previous failed transaction.
    if (GetFileAttributesW(bakPath) != INVALID_FILE_ATTRIBUTES || GetLastError() != ERROR_FILE_NOT_FOUND) {
        UpdaterLog(L"recovery backup already exists; refusing to overwrite it");
        result = 4;
        goto cleanup;
    }
    HANDLE output = CreateFileW(newPath, GENERIC_WRITE, 0, NULL, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, NULL);
    if (output == INVALID_HANDLE_VALUE) {
        UpdaterLog(L"staged output could not be created (error=%lu)", GetLastError());
        goto cleanup;
    }
    staged = TRUE;
    BOOL verified = StagePayload(source, output, expected);
    CloseHandle(output);
    if (!verified) {
        UpdaterLog(L"staged payload failed verification");
        goto cleanup;
    }

    // Close the dock first: its shutdown path also closes spawned Settings
    // windows. If Settings still refuses to exit afterwards, the dock has
    // already been closed, so cleanup must relaunch the installed binary.
    // A hung dock or PID mismatch aborts installation.
    if (!CloseAndWaitPid(dockPid, dstPath)) {
        UpdaterLog(L"dock pid %lu did not exit", dockPid);
        result = 7;
        goto cleanup;
    }
    dockClosed = dockPid != 0;
    UpdaterLog(L"dock pid %lu closed", dockPid);
    if (!CloseAndWaitPid(settingsPid, dstPath)) {
        UpdaterLog(L"settings pid %lu did not exit", settingsPid);
        result = 7;
        goto cleanup;
    }

    result = 5;
    for (int attempt = 0; attempt < SWAP_RETRIES; attempt++) {
        if (ReplaceFileW(dstPath, newPath, bakPath, 0, NULL, NULL)) {
            staged = FALSE;
            if (LaunchExecutable(dstPath)) {
                DeleteFileW(bakPath);
                result = 0;
                goto cleanup;
            }
            result = 6;
            if (!MoveFileExW(bakPath, dstPath, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
                result = 8;
                goto cleanup;
            }
            break;
        }
        DWORD error = GetLastError();
        if (error == ERROR_UNABLE_TO_MOVE_REPLACEMENT_2) {
            // ReplaceFile can move the original to the backup before reporting failure.
            if (!MoveFileExW(bakPath, dstPath, MOVEFILE_WRITE_THROUGH)) {
                result = 8;
                goto cleanup;
            }
            break;
        }
        if (error != ERROR_SHARING_VIOLATION && error != ERROR_LOCK_VIOLATION &&
            error != ERROR_ACCESS_DENIED && error != ERROR_USER_MAPPED_FILE) {
            break;
        }
        Sleep(SWAP_SLEEP_MS);
    }
    UpdaterLog(L"swap did not complete; last error=%lu", GetLastError());

cleanup:
    // Every failure after the dock was closed must leave the user with a
    // runnable app. On an uncertain swap (8), first try to put the preserved
    // original back; launch only a destination we can identify.
    if (result == 8 && dockClosed &&
        GetFileAttributesW(dstPath) == INVALID_FILE_ATTRIBUTES &&
        GetFileAttributesW(bakPath) != INVALID_FILE_ATTRIBUTES &&
        MoveFileExW(bakPath, dstPath, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
        result = 6;
    }
    if (result != 0 && result != 8 && dockClosed && !LaunchExecutable(dstPath)) {
        result = 6;
        UpdaterLog(L"installed binary could not be relaunched");
    } else if (result != 0 && dockClosed) {
        UpdaterLog(L"installed binary relaunched after failure");
    }
    UpdaterLog(L"finish result=%d dockClosed=%d", result, dockClosed);
    if (staged) {
        DeleteFileW(newPath);
    }
    if (source != INVALID_HANDLE_VALUE) {
        if (result == 0) {
            FILE_DISPOSITION_INFO disposition = {TRUE};
            SetFileInformationByHandle(source, FileDispositionInfo, &disposition, sizeof(disposition));
        }
        CloseHandle(source);
    }
    CloseHandle(lock);
    LocalFree(argv);
    return result;
}
