#define UNICODE
#define _UNICODE
#include <windows.h>
#include <bcrypt.h>
#include <shellapi.h>
#include <userenv.h>
#include <wchar.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>

#define UPDATER_PATH_CAP 2048
#define GRACEFUL_WAIT_MS 12000
#define SWAP_RETRIES     25
#define SWAP_SLEEP_MS    200
#define SHA256_SIZE      32
#define MAX_PAYLOAD_SIZE (128LL * 1024 * 1024)
#define STARTUP_WAIT_MS 45000

typedef struct {
    WCHAR path[UPDATER_PATH_CAP];
    WCHAR temporary[UPDATER_PATH_CAP];
    char id[33];
    char current[81];
    char target[81];
    char digest[65];
    char previousDigest[65];
    char helperDigest[65];
    DWORD backupPid;
} UpdateTransaction;

typedef struct {
    UpdateTransaction transaction;
    char phase[32];
    char result[16];
    char error[32];
} UpdateRecord;

static BOOL HexText(const char *text, size_t length) {
    if (strlen(text) != length) return FALSE;
    for (size_t i = 0; i < length; ++i) {
        char c = text[i];
        if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') ||
            (c >= 'A' && c <= 'F'))) return FALSE;
    }
    return TRUE;
}

static BOOL VersionText(const char *text) {
    size_t length = strlen(text);
    if (!length || length > 80) return FALSE;
    for (size_t i = 0; i < length; ++i) {
        char c = text[i];
        if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'z') ||
            (c >= 'A' && c <= 'Z') || c == '.' || c == '-' || c == '+')) return FALSE;
    }
    return TRUE;
}

static BOOL OutcomeValid(const char *phase, const char *result, const char *error) {
    if (!strcmp(phase, "Idle") || !strcmp(phase, "Downloading") || !strcmp(phase, "Verifying") ||
        !strcmp(phase, "AwaitingShutdown") || !strcmp(phase, "Installing") ||
        !strcmp(phase, "VerifyingStartup")) return !strcmp(result, "pending") && !strcmp(error, "none");
    if (!strcmp(phase, "RollingBack")) return !strcmp(result, "pending") && !strcmp(error, "startup_failed");
    if (!strcmp(phase, "Completed")) return !strcmp(result, "success") && !strcmp(error, "none");
    if (!strcmp(phase, "RolledBack")) return !strcmp(result, "failure") &&
        (!strcmp(error, "startup_failed") || !strcmp(error, "installation_failed"));
    if (!strcmp(phase, "Failed")) return !strcmp(result, "failure") &&
        (!strcmp(error, "startup_failed") || !strcmp(error, "shutdown_failed") ||
         !strcmp(error, "installation_failed") || !strcmp(error, "download_failed") ||
         !strcmp(error, "verification_failed"));
    return FALSE;
}

static char *ReadField(char **cursor, const char *prefix) {
    size_t length = strlen(prefix);
    if (!*cursor || strncmp(*cursor, prefix, length)) return NULL;
    char *value = *cursor + length;
    char *end = strchr(value, '\n');
    if (!end || end == value) return NULL;
    *end = '\0';
    *cursor = end + 1;
    return value;
}

static BOOL IsSafeDiskFile(HANDLE file) {
    BY_HANDLE_FILE_INFORMATION info;
    return file != INVALID_HANDLE_VALUE &&
        GetFileType(file) == FILE_TYPE_DISK &&
        GetFileInformationByHandle(file, &info) &&
        !(info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY)) &&
        info.nNumberOfLinks == 1;
}

static BOOL ValidateNoReparseAncestors(LPCWSTR path) {
    if (!path || !path[0]) return FALSE;
    size_t len = wcsnlen(path, UPDATER_PATH_CAP);
    if (len < 4 || len >= UPDATER_PATH_CAP) return FALSE;
    WCHAR buf[UPDATER_PATH_CAP];
    if (wcsncpy_s(buf, _countof(buf), path, _TRUNCATE)) return FALSE;
    // Check each existing ancestor directory component from `<drive>:\` down (excluding final leaf).
    for (size_t pos = 2; pos < len; ++pos) {
        if (buf[pos] != L'\\') continue;
        size_t cut = pos == 2 ? pos + 1 : pos;
        WCHAR savedCut = buf[cut];
        buf[cut] = L'\0';
        HANDLE dir = CreateFileW(buf, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
        if (dir == INVALID_HANDLE_VALUE) {
            DWORD err = GetLastError();
            buf[cut] = savedCut;
            if (err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND) return TRUE;
            return FALSE;
        }
        BY_HANDLE_FILE_INFORMATION info;
        BOOL ok = GetFileInformationByHandle(dir, &info) &&
            !(info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) &&
            (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY);
        CloseHandle(dir);
        buf[cut] = savedCut;
        if (!ok) return FALSE;
    }
    return TRUE;
}

static BOOL IsReservedDeviceSegment(LPCWSTR start, size_t len) {
    size_t stem = len;
    for (size_t i = 0; i < len; ++i) {
        if (start[i] == L'.') { stem = i; break; }
    }
    if (stem == 3) {
        if (!_wcsnicmp(start, L"CON", 3) || !_wcsnicmp(start, L"PRN", 3) ||
            !_wcsnicmp(start, L"AUX", 3) || !_wcsnicmp(start, L"NUL", 3)) return TRUE;
    } else if (stem == 4) {
        if ((!_wcsnicmp(start, L"COM", 3) || !_wcsnicmp(start, L"LPT", 3)) &&
            start[3] >= L'1' && start[3] <= L'9') return TRUE;
    }
    return FALSE;
}

static BOOL ValidateLocalFilePath(LPCWSTR path, LPCWSTR requiredLeaf, BOOL requireExe) {
    if (!path || !path[0]) return FALSE;
    size_t len = wcsnlen(path, UPDATER_PATH_CAP);
    if (len < 4 || len >= UPDATER_PATH_CAP) return FALSE;
    WCHAR drive = path[0];
    BOOL driveOk = (drive >= L'A' && drive <= L'Z') || (drive >= L'a' && drive <= L'z');
    // Require `<drive>:\...` to block UNC, device (`\\.\`), extended (`\\?\`), and relative paths.
    if (!driveOk || path[1] != L':' || path[2] != L'\\') return FALSE;
    WCHAR last = path[len - 1];
    if (last == L'\\' || last == L'.' || last == L' ') return FALSE;
    for (size_t i = 0; i < len; ++i) {
        WCHAR c = path[i];
        if (c < 0x20 || c == L'/' || c == L'"' || (i > 1 && c == L':')) return FALSE;
    }
    size_t pos = 3;
    LPCWSTR leaf = path + 3;
    while (pos < len) {
        size_t start = pos;
        while (pos < len && path[pos] != L'\\') ++pos;
        size_t segLen = pos - start;
        if (segLen == 0) return FALSE;
        if (segLen == 1 && path[start] == L'.') return FALSE;
        if (segLen == 2 && path[start] == L'.' && path[start + 1] == L'.') return FALSE;
        WCHAR segLast = path[pos - 1];
        if (segLast == L'.' || segLast == L' ') return FALSE;
        if (IsReservedDeviceSegment(path + start, segLen)) return FALSE;
        leaf = path + start;
        if (pos < len) ++pos;
    }
    if (requiredLeaf && CompareStringOrdinal(leaf, -1, requiredLeaf, -1, TRUE) != CSTR_EQUAL)
        return FALSE;
    if (requireExe) {
        size_t leafLen = wcslen(leaf);
        if (leafLen < 5 || _wcsicmp(leaf + leafLen - 4, L".exe") != 0) return FALSE;
    }
    return TRUE;
}

static BOOL IsSameNormalizedDirectory(LPCWSTR leftDir, LPCWSTR rightDir) {
    if (!ValidateNoReparseAncestors(leftDir) || !ValidateNoReparseAncestors(rightDir))
        return FALSE;
    HANDLE left = CreateFileW(leftDir, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    HANDLE right = CreateFileW(rightDir, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    BOOL ok = FALSE;
    if (left != INVALID_HANDLE_VALUE && right != INVALID_HANDLE_VALUE) {
        BY_HANDLE_FILE_INFORMATION li, ri;
        WCHAR lp[UPDATER_PATH_CAP], rp[UPDATER_PATH_CAP];
        if (GetFileInformationByHandle(left, &li) && GetFileInformationByHandle(right, &ri) &&
            !(li.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) &&
            !(ri.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)) {
            DWORD ll = GetFinalPathNameByHandleW(left, lp, _countof(lp), FILE_NAME_NORMALIZED);
            DWORD rl = GetFinalPathNameByHandleW(right, rp, _countof(rp), FILE_NAME_NORMALIZED);
            ok = ll > 0 && ll < _countof(lp) && rl > 0 && rl < _countof(rp) &&
                CompareStringOrdinal(lp, -1, rp, -1, TRUE) == CSTR_EQUAL;
        }
    }
    if (left != INVALID_HANDLE_VALUE) CloseHandle(left);
    if (right != INVALID_HANDLE_VALUE) CloseHandle(right);
    return ok;
}

// Normalizes `path` and revalidates the result. GetFullPathNameW must not
// rewrite an accepted path (no `.`/`..`, separators, device or relative forms
// survive ValidateLocalFilePath). GetLongPathNameW expands 8.3 aliases so the
// handle comparison below compares like with like; when the leaf does not
// exist yet (CREATE_NEW) only the parent directory is expanded.
static BOOL CanonicalPath(LPCWSTR path, LPCWSTR requiredLeaf, BOOL requireExe,
    WCHAR out[UPDATER_PATH_CAP]) {
    WCHAR full[UPDATER_PATH_CAP], dir[UPDATER_PATH_CAP];
    if (!ValidateLocalFilePath(path, requiredLeaf, requireExe)) return FALSE;
    DWORD length = GetFullPathNameW(path, _countof(full), full, NULL);
    if (!length || length >= _countof(full) ||
        CompareStringOrdinal(path, -1, full, -1, TRUE) != CSTR_EQUAL) return FALSE;
    DWORD longLength = GetLongPathNameW(full, out, UPDATER_PATH_CAP);
    if (!longLength || longLength >= UPDATER_PATH_CAP) {
        if (wcsncpy_s(dir, _countof(dir), full, _TRUNCATE)) return FALSE;
        WCHAR *slash = wcsrchr(dir, L'\\');
        if (!slash) return FALSE;
        *slash = L'\0';
        longLength = GetLongPathNameW(dir, out, UPDATER_PATH_CAP);
        if (!longLength || longLength >= UPDATER_PATH_CAP) {
            if (wcsncpy_s(out, UPDATER_PATH_CAP, full, _TRUNCATE)) return FALSE;
        } else if (wcscat_s(out, UPDATER_PATH_CAP, full + (slash - dir))) {
            return FALSE;
        }
    }
    return ValidateLocalFilePath(out, requiredLeaf, requireExe);
}

// Compares an open handle's canonical DOS path with `canonical` (long form).
// A handle resolving somewhere else - an 8.3 alias, a substituted drive or a
// swapped component - is rejected even when the literal path looked valid.
static BOOL HandleFinalPathIs(HANDLE handle, LPCWSTR canonical) {
    WCHAR final[UPDATER_PATH_CAP];
    DWORD length = GetFinalPathNameByHandleW(handle, final, _countof(final), FILE_NAME_NORMALIZED);
    if (!length || length >= _countof(final)) return FALSE;
    LPCWSTR normalized = final;
    if (!wcsncmp(normalized, L"\\\\?\\", 4)) normalized += 4;
    return CompareStringOrdinal(normalized, -1, canonical, -1, TRUE) == CSTR_EQUAL;
}

// Opens `path` with every path-level guard bound to the returned handle:
// canonical long form, reparse-free ancestors, and the handle's own final path
// must equal the canonical path. Callers still verify file identity
// (IsSafeDiskFile) or directory attributes where required. The handle cannot be
// redirected by swapping the path after validation; a later rename by path is
// revalidated at its call site.
static HANDLE OpenValidatedPath(LPCWSTR path, DWORD access, DWORD share, DWORD creation,
    DWORD attributes, LPCWSTR requiredLeaf, BOOL requireExe) {
    WCHAR canonical[UPDATER_PATH_CAP];
    if (!CanonicalPath(path, requiredLeaf, requireExe, canonical) ||
        !ValidateNoReparseAncestors(canonical)) return INVALID_HANDLE_VALUE;
    HANDLE handle = CreateFileW(canonical, access, share, NULL, creation,
        attributes | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (handle == INVALID_HANDLE_VALUE) return INVALID_HANDLE_VALUE;
    if (!HandleFinalPathIs(handle, canonical)) {
        CloseHandle(handle);
        return INVALID_HANDLE_VALUE;
    }
    return handle;
}

// A rename/replace pairs two paths; both must still resolve into the same
// normalized directory when the operation runs.
static BOOL ValidateSameDirectoryPair(LPCWSTR left, LPCWSTR right) {
    WCHAR leftDir[UPDATER_PATH_CAP], rightDir[UPDATER_PATH_CAP];
    if (!CanonicalPath(left, NULL, FALSE, leftDir) ||
        !CanonicalPath(right, NULL, FALSE, rightDir)) return FALSE;
    WCHAR *leftSlash = wcsrchr(leftDir, L'\\'), *rightSlash = wcsrchr(rightDir, L'\\');
    if (!leftSlash || !rightSlash) return FALSE;
    leftSlash[leftSlash == leftDir + 2 ? 1 : 0] = L'\0';
    rightSlash[rightSlash == rightDir + 2 ? 1 : 0] = L'\0';
    return IsSameNormalizedDirectory(leftDir, rightDir);
}

static BOOL ParsePid(LPCWSTR text, DWORD *out, BOOL allowZero) {
    if (!text || !text[0]) return FALSE;
    if (text[0] == L'0') {
        if (allowZero && text[1] == L'\0') { *out = 0; return TRUE; }
        return FALSE;
    }
    unsigned long long value = 0;
    for (LPCWSTR p = text; *p; ++p) {
        if (*p < L'0' || *p > L'9') return FALSE;
        value = value * 10 + (unsigned)(*p - L'0');
        if (value > MAXDWORD) return FALSE;
    }
    *out = (DWORD)value;
    return value != 0;
}

static BOOL HashHandle(HANDLE file, char output[65]) {
    LARGE_INTEGER zero = {0}, size;
    BCRYPT_ALG_HANDLE algorithm = NULL;
    BCRYPT_HASH_HANDLE hash = NULL;
    BOOL ok = FALSE;
    if (!IsSafeDiskFile(file) || !SetFilePointerEx(file, zero, NULL, FILE_BEGIN) ||
        !GetFileSizeEx(file, &size) || size.QuadPart <= 0 || size.QuadPart > MAX_PAYLOAD_SIZE ||
        BCryptOpenAlgorithmProvider(&algorithm, BCRYPT_SHA256_ALGORITHM, NULL, 0) < 0 ||
        BCryptCreateHash(algorithm, &hash, NULL, 0, NULL, 0, 0) < 0) goto done;
    BYTE buffer[64 * 1024], digest[SHA256_SIZE];
    LONGLONG remaining = size.QuadPart;
    while (remaining > 0) {
        DWORD count = remaining > (LONGLONG)sizeof(buffer) ? sizeof(buffer) : (DWORD)remaining, read = 0;
        if (!ReadFile(file, buffer, count, &read, NULL) || read != count ||
            BCryptHashData(hash, buffer, read, 0) < 0) goto done;
        remaining -= read;
    }
    if (BCryptFinishHash(hash, digest, sizeof(digest), 0) < 0) goto done;
    const char *hex = "0123456789abcdef";
    for (size_t i = 0; i < sizeof(digest); ++i) {
        output[2 * i] = hex[digest[i] >> 4];
        output[2 * i + 1] = hex[digest[i] & 15];
    }
    output[64] = '\0';
    ok = TRUE;
done:
    if (hash) BCryptDestroyHash(hash);
    if (algorithm) BCryptCloseAlgorithmProvider(algorithm, 0);
    return ok;
}

static BOOL MatchesHandleHash(HANDLE file, const char *expected) {
    char actual[65];
    return expected && strlen(expected) == 64 && HashHandle(file, actual) &&
        _stricmp(actual, expected) == 0;
}

// Keep the bounded wire format and accepted outcomes identical to update_transaction.rs.
static BOOL ReadTransaction(LPCWSTR path, UpdateRecord *record) {
    HANDLE file = OpenValidatedPath(path, GENERIC_READ, FILE_SHARE_READ, OPEN_EXISTING, 0,
        NULL, FALSE);
    if (file == INVALID_HANDLE_VALUE) return FALSE;
    char data[1025];
    DWORD size = 0;
    BOOL ok = IsSafeDiskFile(file) && ReadFile(file, data, sizeof(data), &size, NULL);
    CloseHandle(file);
    if (!ok || !size || size > 1024 || memchr(data, '\0', size) || memchr(data, '\r', size)) return FALSE;
    data[size] = '\0';
    char *cursor = data;
    char *protocol = ReadField(&cursor, "protocol=");
    char *phase = ReadField(&cursor, "phase=");
    char *id = ReadField(&cursor, "id=");
    char *current = ReadField(&cursor, "current=");
    char *target = ReadField(&cursor, "target=");
    char *result = ReadField(&cursor, "result=");
    char *error = ReadField(&cursor, "error=");
    char *pid = ReadField(&cursor, "backup_pid=");
    char *digest = ReadField(&cursor, "sha256=");
    char *previous = ReadField(&cursor, "previous_sha256=");
    char *helper = ReadField(&cursor, "helper_sha256=");
    if (!protocol || strcmp(protocol, "1") || !phase || !id || !current || !target || !result ||
        !error || !pid || !digest || !previous || !helper || *cursor || strlen(phase) >= sizeof(record->phase) ||
        strlen(result) >= sizeof(record->result) || strlen(error) >= sizeof(record->error) ||
        !HexText(id, 32) || !HexText(digest, 64) || !HexText(previous, 64) || !HexText(helper, 64) ||
        !VersionText(current) || !VersionText(target) || !OutcomeValid(phase, result, error) ||
        pid[0] == '0') return FALSE;
    unsigned long long number = 0;
    for (const char *p = pid; *p; ++p) {
        if (*p < '0' || *p > '9') return FALSE;
        number = number * 10 + (unsigned)(*p - '0');
        if (number > MAXDWORD) return FALSE;
    }
    if (!number) return FALSE;
    strcpy_s(record->phase, sizeof(record->phase), phase);
    strcpy_s(record->result, sizeof(record->result), result);
    strcpy_s(record->error, sizeof(record->error), error);
    strcpy_s(record->transaction.id, sizeof(record->transaction.id), id);
    strcpy_s(record->transaction.current, sizeof(record->transaction.current), current);
    strcpy_s(record->transaction.target, sizeof(record->transaction.target), target);
    strcpy_s(record->transaction.digest, sizeof(record->transaction.digest), digest);
    strcpy_s(record->transaction.previousDigest, sizeof(record->transaction.previousDigest), previous);
    strcpy_s(record->transaction.helperDigest, sizeof(record->transaction.helperDigest), helper);
    record->transaction.backupPid = (DWORD)number;
    return TRUE;
}

static BOOL HashExecutable(LPCWSTR path, char output[65]) {
    HANDLE file = OpenValidatedPath(path, GENERIC_READ, FILE_SHARE_READ, OPEN_EXISTING, 0,
        NULL, FALSE);
    if (file == INVALID_HANDLE_VALUE) return FALSE;
    BOOL ok = HashHandle(file, output);
    CloseHandle(file);
    return ok;
}

static BOOL MatchesHash(LPCWSTR path, const char *expected) {
    char actual[65];
    return HashExecutable(path, actual) && _stricmp(actual, expected) == 0;
}

static BOOL CopyVersion(LPCWSTR source, char destination[81]) {
    if (!source || !source[0] || wcslen(source) > 80) return FALSE;
    size_t i = 0;
    for (; source[i]; ++i) {
        WCHAR c = source[i];
        if (!((c >= L'0' && c <= L'9') || (c >= L'a' && c <= L'z') ||
            (c >= L'A' && c <= L'Z') || c == L'.' || c == L'-' || c == L'+')) return FALSE;
        destination[i] = (char)c;
    }
    destination[i] = '\0';
    return TRUE;
}

// An interrupted transaction owns its backup until its outcome is known.
static BOOL TransactionMayStart(LPCWSTR path) {
    DWORD attributes = GetFileAttributesW(path);
    if (attributes == INVALID_FILE_ATTRIBUTES) return GetLastError() == ERROR_FILE_NOT_FOUND;
    UpdateRecord record = {0};
    return ReadTransaction(path, &record) && (!strcmp(record.phase, "Idle") || !strcmp(record.phase, "Completed") ||
        !strcmp(record.phase, "Failed") || !strcmp(record.phase, "RolledBack"));
}

static BOOL ValidateTransactionMetadata(LPCWSTR current, LPCWSTR target, LPCWSTR id,
    char currentOut[81], char targetOut[81], char idOut[33]) {
    if (!CopyVersion(current, currentOut) || !CopyVersion(target, targetOut) ||
        !id || wcslen(id) != 32) return FALSE;
    for (size_t i = 0; i < 32; ++i) {
        WCHAR c = id[i];
        if (!((c >= L'0' && c <= L'9') || (c >= L'a' && c <= L'f'))) return FALSE;
        idOut[i] = (char)c;
    }
    idOut[32] = '\0';
    return TRUE;
}

static BOOL InitializeTransaction(UpdateTransaction *transaction, LPCWSTR destination,
    LPCWSTR current, LPCWSTR target, LPCWSTR digest, LPCWSTR id, DWORD pid) {
    if (!ValidateTransactionMetadata(current, target, id,
        transaction->current, transaction->target, transaction->id)) return FALSE;
    for (size_t i = 0; i < 64; ++i) transaction->digest[i] = (char)digest[i];
    transaction->digest[64] = '\0';
    transaction->backupPid = pid;
    WCHAR module[UPDATER_PATH_CAP];
    DWORD length = GetModuleFileNameW(NULL, module, _countof(module));
    return length && length < _countof(module) &&
        HashExecutable(module, transaction->helperDigest) &&
        HashExecutable(destination, transaction->previousDigest) &&
        _snwprintf_s(transaction->path, _countof(transaction->path), _TRUNCATE,
        L"%ls.update-state", destination) >= 0 &&
        _snwprintf_s(transaction->temporary, _countof(transaction->temporary), _TRUNCATE,
        L"%ls.update-state.%lu", destination, pid) >= 0 && TransactionMayStart(transaction->path);
}

static BOOL RecordTransaction(const UpdateTransaction *transaction, const char *phase,
    const char *result, const char *error) {
    char data[1024];
    int length = _snprintf_s(data, sizeof(data), _TRUNCATE,
        "protocol=1\nphase=%s\nid=%s\ncurrent=%s\ntarget=%s\nresult=%s\nerror=%s\nbackup_pid=%lu\nsha256=%s\nprevious_sha256=%s\nhelper_sha256=%s\n",
        phase, transaction->id, transaction->current, transaction->target, result, error,
        transaction->backupPid, transaction->digest, transaction->previousDigest, transaction->helperDigest);
    if (length <= 0 || !OutcomeValid(phase, result, error)) return FALSE;
    WCHAR temporary[UPDATER_PATH_CAP];
    HANDLE file = INVALID_HANDLE_VALUE;
    for (unsigned attempt = 0; attempt < 8; ++attempt) {
        if (_snwprintf_s(temporary, _countof(temporary), _TRUNCATE, L"%ls.%u.tmp",
            transaction->temporary, attempt) < 0) return FALSE;
        file = OpenValidatedPath(temporary, GENERIC_WRITE, 0, CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL, NULL, FALSE);
        if (file != INVALID_HANDLE_VALUE) break;
        if (GetLastError() != ERROR_FILE_EXISTS) return FALSE;
    }
    if (file == INVALID_HANDLE_VALUE) return FALSE;
    DWORD written = 0;
    BOOL ok = WriteFile(file, data, (DWORD)length, &written, NULL) && written == (DWORD)length && FlushFileBuffers(file);
    CloseHandle(file);
    if (ok) ok = ValidateSameDirectoryPair(temporary, transaction->path) &&
        MoveFileExW(temporary, transaction->path,
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH);
    if (!ok) DeleteFileW(temporary);
    return ok;
}

typedef struct {
    DWORD pid;
    UINT message;
    WPARAM wparam;
} CloseEnumCtx;

static BOOL CALLBACK ClosePidWindowsProc(HWND hwnd, LPARAM lParam) {
    CloseEnumCtx *ctx = (CloseEnumCtx *)lParam;
    DWORD wpid = 0;
    GetWindowThreadProcessId(hwnd, &wpid);
    if (wpid == ctx->pid) {
        PostMessageW(hwnd, ctx->message, ctx->wparam, 0);
    }
    return TRUE;
}

static BOOL CloseAndWaitPid(DWORD pid, LPCWSTR exePath, BOOL updateRequest) {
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
        UINT message = updateRequest ? RegisterWindowMessageW(L"OpenTaskbar.UpdateShutdown.v1") : WM_CLOSE;
        if (!message) { CloseHandle(hProc); return FALSE; }
        CloseEnumCtx ctx = {pid, message, updateRequest ? GetCurrentProcessId() : 0};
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

// Only the launched process receives this event. Its process handle binds the
// acknowledgement to the executable we just installed.
static BOOL LaunchForVerification(LPCWSTR exePath, const char *digest, HANDLE desktopToken,
    HANDLE *ack, HANDLE *process, DWORD *pid) {
    HANDLE image = OpenValidatedPath(exePath, GENERIC_READ, FILE_SHARE_READ, OPEN_EXISTING, 0,
        NULL, TRUE);
    if (image == INVALID_HANDLE_VALUE) return FALSE;
    if (!MatchesHandleHash(image, digest)) { CloseHandle(image); return FALSE; }
    SECURITY_ATTRIBUTES security = {sizeof(security), NULL, TRUE};
    HANDLE event = CreateEventW(&security, TRUE, FALSE, NULL);
    if (!event) { CloseHandle(image); return FALSE; }
    SIZE_T size = 0;
    InitializeProcThreadAttributeList(NULL, 1, 0, &size);
    if (size == 0) { CloseHandle(event); CloseHandle(image); return FALSE; }
    LPPROC_THREAD_ATTRIBUTE_LIST attributes = (LPPROC_THREAD_ATTRIBUTE_LIST)malloc(size);
    if (!attributes) { CloseHandle(event); CloseHandle(image); return FALSE; }
    BOOL initialized = InitializeProcThreadAttributeList(attributes, 1, 0, &size);
    BOOL configured = initialized && UpdateProcThreadAttribute(attributes, 0,
        PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &event, sizeof(event), NULL, NULL);
    WCHAR command[UPDATER_PATH_CAP + 80];
    WCHAR directory[UPDATER_PATH_CAP];
    BOOL haveDirectory = wcsncpy_s(directory, _countof(directory), exePath, _TRUNCATE) == 0;
    WCHAR *slash = haveDirectory ? wcsrchr(directory, L'\\') : NULL;
    if (slash) slash[1] = L'\0';
    BOOL formatted = _snwprintf_s(command, _countof(command), _TRUNCATE,
        L"\"%ls\" --update-ack=%llu", exePath, (unsigned long long)(ULONG_PTR)event) >= 0;
    STARTUPINFOEXW si;
    PROCESS_INFORMATION pi;
    ZeroMemory(&si, sizeof(si));
    ZeroMemory(&pi, sizeof(pi));
    si.StartupInfo.cb = sizeof(si);
    si.lpAttributeList = attributes;
    if (desktopToken) si.StartupInfo.lpDesktop = L"winsta0\\default";
    DWORD flags = EXTENDED_STARTUPINFO_PRESENT | DETACHED_PROCESS | CREATE_DEFAULT_ERROR_MODE;
    BOOL ok = FALSE;
    // Re-check ancestor reparse points immediately before CreateProcess resolves exePath.
    if (configured && formatted && ValidateNoReparseAncestors(exePath)) {
        if (desktopToken) {
            LPVOID environment = NULL;
            if (CreateEnvironmentBlock(&environment, desktopToken, FALSE)) {
                ok = CreateProcessAsUserW(desktopToken, exePath, command, NULL, NULL, TRUE,
                    flags | CREATE_UNICODE_ENVIRONMENT, environment, slash ? directory : NULL,
                    &si.StartupInfo, &pi);
                DestroyEnvironmentBlock(environment);
            }
        } else {
            ok = CreateProcessW(exePath, command, NULL, NULL, TRUE, flags, NULL,
                slash ? directory : NULL, &si.StartupInfo, &pi);
        }
    }
    if (initialized) DeleteProcThreadAttributeList(attributes);
    free(attributes);
    CloseHandle(image);
    if (!ok) { CloseHandle(event); return FALSE; }
    CloseHandle(pi.hThread);
    *ack = event;
    *process = pi.hProcess;
    *pid = pi.dwProcessId;
    return TRUE;
}

static BOOL AwaitVerifiedStartup(LPCWSTR exePath, const char *digest, HANDLE desktopToken,
    BOOL *safeToRestore) {
    HANDLE ack = NULL, process = NULL;
    DWORD pid = 0;
    *safeToRestore = TRUE;
    if (!LaunchForVerification(exePath, digest, desktopToken, &ack, &process, &pid)) return FALSE;
    HANDLE waits[2] = {process, ack};
    DWORD result = WaitForMultipleObjects(2, waits, FALSE, STARTUP_WAIT_MS);
    BOOL verified = result == WAIT_OBJECT_0 + 1 && WaitForSingleObject(process, 0) == WAIT_TIMEOUT;
    if (!verified && WaitForSingleObject(process, 0) != WAIT_OBJECT_0) {
        CloseEnumCtx ctx = {pid, WM_CLOSE, 0};
        EnumWindows(ClosePidWindowsProc, (LPARAM)&ctx);
        *safeToRestore = WaitForSingleObject(process, GRACEFUL_WAIT_MS) == WAIT_OBJECT_0;
    }
    CloseHandle(process);
    CloseHandle(ack);
    return verified;
}

// Never start the desktop application with an elevated updater's token.
// A normal-user launch can finish the durable startup verification later.
static BOOL MayLaunchDesktop(void) {
    HANDLE token = NULL;
    TOKEN_ELEVATION elevation;
    DWORD size = 0;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return FALSE;
    BOOL ok = GetTokenInformation(token, TokenElevation, &elevation, sizeof(elevation), &size);
    CloseHandle(token);
    return ok && !elevation.TokenIsElevated;
}

// An elevated updater must use the original desktop process's non-elevated
// token. If it cannot obtain that token, abort before closing the application.
static HANDLE CaptureDesktopToken(DWORD pid, LPCWSTR exePath) {
    HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!process) return NULL;
    WCHAR image[UPDATER_PATH_CAP];
    DWORD length = _countof(image);
    HANDLE token = NULL, primary = NULL;
    TOKEN_ELEVATION elevation;
    DWORD size = 0, targetSession = 0, currentSession = 0;
    if (QueryFullProcessImageNameW(process, 0, image, &length) &&
        CompareStringOrdinal(image, -1, exePath, -1, TRUE) == CSTR_EQUAL &&
        ProcessIdToSessionId(pid, &targetSession) &&
        ProcessIdToSessionId(GetCurrentProcessId(), &currentSession) &&
        targetSession == currentSession &&
        OpenProcessToken(process, TOKEN_QUERY | TOKEN_DUPLICATE, &token) &&
        GetTokenInformation(token, TokenElevation, &elevation, sizeof(elevation), &size) &&
        !elevation.TokenIsElevated) {
        if (!DuplicateTokenEx(token, TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY |
            TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID, NULL, SecurityImpersonation,
            TokenPrimary, &primary)) primary = NULL;
    }
    if (token) CloseHandle(token);
    CloseHandle(process);
    return primary;
}

// Manual recovery may run elevated after the application has exited. Only
// use the interactive shell's verified, non-elevated token for its relaunch.
static HANDLE CaptureShellToken(void) {
    HWND shell = GetShellWindow();
    DWORD pid = 0;
    if (!shell || !GetWindowThreadProcessId(shell, &pid) || !pid) return NULL;
    WCHAR path[UPDATER_PATH_CAP];
    UINT length = GetWindowsDirectoryW(path, _countof(path));
    if (!length || length >= _countof(path) || wcscat_s(path, _countof(path), L"\\explorer.exe")) return NULL;
    DWORD shellSession = 0, currentSession = 0;
    if (!ProcessIdToSessionId(pid, &shellSession) ||
        !ProcessIdToSessionId(GetCurrentProcessId(), &currentSession) || shellSession != currentSession) return NULL;
    return CaptureDesktopToken(pid, path);
}

static BOOL RecoveryPath(WCHAR path[UPDATER_PATH_CAP], LPCWSTR destination, const char *id,
    LPCWSTR suffix) {
    WCHAR wideId[33];
    if (!HexText(id, 32)) return FALSE;
    for (size_t i = 0; i < 32; ++i) wideId[i] = (WCHAR)id[i];
    wideId[32] = L'\0';
    return _snwprintf_s(path, UPDATER_PATH_CAP, _TRUNCATE, L"%ls.%ls.%ls%ls", destination, suffix,
        wideId, !wcscmp(suffix, L"update-recovery") ? L".exe" : L"") >= 0;
}

// Hold a non-replaceable handle while verifying and deleting the same file.
static BOOL DeleteVerified(LPCWSTR path, const char *digest) {
    HANDLE file = OpenValidatedPath(path, GENERIC_READ | DELETE, FILE_SHARE_READ, OPEN_EXISTING,
        0, NULL, FALSE);
    if (file == INVALID_HANDLE_VALUE) return FALSE;
    FILE_DISPOSITION_INFO disposition = {TRUE};
    BOOL ok = MatchesHandleHash(file, digest) &&
        SetFileInformationByHandle(file, FileDispositionInfo, &disposition, sizeof(disposition));
    CloseHandle(file);
    return ok;
}

static BOOL RemoveIfVerified(LPCWSTR path, const char *digest) {
    DWORD attributes = GetFileAttributesW(path);
    if (attributes == INVALID_FILE_ATTRIBUTES) return GetLastError() == ERROR_FILE_NOT_FOUND;
    return DeleteVerified(path, digest);
}

// A crash can leave a partial helper copy. Reclaim it only when it is a
// non-empty exact prefix of the helper identified by the previous journal.
static BOOL RemoveHelperStaging(LPCWSTR path, const char *digest) {
    DWORD attributes = GetFileAttributesW(path);
    if (attributes == INVALID_FILE_ATTRIBUTES) return GetLastError() == ERROR_FILE_NOT_FOUND;
    if (DeleteVerified(path, digest)) return TRUE;
    WCHAR module[UPDATER_PATH_CAP];
    DWORD length = GetModuleFileNameW(NULL, module, _countof(module));
    if (!length || length >= _countof(module)) return FALSE;
    HANDLE source = OpenValidatedPath(module, GENERIC_READ, FILE_SHARE_READ, OPEN_EXISTING, 0,
        NULL, TRUE);
    if (source == INVALID_HANDLE_VALUE) return FALSE;
    LARGE_INTEGER zero = {0}, partialSize = {0};
    if (!MatchesHandleHash(source, digest) || !SetFilePointerEx(source, zero, NULL, FILE_BEGIN)) {
        CloseHandle(source);
        return FALSE;
    }
    HANDLE partial = OpenValidatedPath(path, GENERIC_READ | DELETE, FILE_SHARE_READ, OPEN_EXISTING,
        0, NULL, FALSE);
    if (partial == INVALID_HANDLE_VALUE) { CloseHandle(source); return FALSE; }
    BOOL ok = IsSafeDiskFile(partial) && GetFileSizeEx(partial, &partialSize) &&
        partialSize.QuadPart >= 0 && partialSize.QuadPart <= MAX_PAYLOAD_SIZE;
    BYTE actual[16384], expected[16384];
    while (ok) {
        DWORD count = 0, read = 0;
        if (!ReadFile(partial, actual, sizeof(actual), &count, NULL)) { ok = FALSE; break; }
        if (!count) break;
        ok = ReadFile(source, expected, count, &read, NULL) && read == count &&
            !memcmp(actual, expected, count);
    }
    FILE_DISPOSITION_INFO disposition = {TRUE};
    if (ok) ok = SetFileInformationByHandle(partial, FileDispositionInfo, &disposition, sizeof(disposition));
    CloseHandle(source);
    CloseHandle(partial);
    return ok;
}

// Do not overwrite a terminal journal until its verified artifacts have
// been reclaimed. Unknown or locked files keep the previous record intact.
static BOOL ReclaimPreviousTransaction(LPCWSTR destination) {
    WCHAR journal[UPDATER_PATH_CAP], backup[UPDATER_PATH_CAP], path[UPDATER_PATH_CAP];
    if (_snwprintf_s(journal, _countof(journal), _TRUNCATE, L"%ls.update-state", destination) < 0)
        return FALSE;
    if (GetFileAttributesW(journal) == INVALID_FILE_ATTRIBUTES)
        return GetLastError() == ERROR_FILE_NOT_FOUND;
    if (!TransactionMayStart(journal)) return FALSE;
    UpdateRecord record = {0};
    if (!ReadTransaction(journal, &record)) return FALSE;
    UpdateTransaction *t = &record.transaction;
    const char *expected = !strcmp(record.phase, "Completed") ? t->digest : t->previousDigest;
    if (!MatchesHash(destination, expected) ||
        _snwprintf_s(backup, _countof(backup), _TRUNCATE, L"%ls.bak.%lu", destination, t->backupPid) < 0)
        return FALSE;
    return RemoveIfVerified(backup, t->previousDigest) &&
        RecoveryPath(path, destination, t->id, L"update-restore") && RemoveIfVerified(path, t->previousDigest) &&
        RecoveryPath(path, destination, t->id, L"update-displaced") && RemoveIfVerified(path, t->digest) &&
        RecoveryPath(path, destination, t->id, L"update-helper-staging") && RemoveHelperStaging(path, t->helperDigest) &&
        RecoveryPath(path, destination, t->id, L"update-recovery") && RemoveIfVerified(path, t->helperDigest);
}

static BOOL CopyVerifiedImage(LPCWSTR sourcePath, LPCWSTR destination, const char *digest) {
    HANDLE source = OpenValidatedPath(sourcePath, GENERIC_READ, FILE_SHARE_READ, OPEN_EXISTING,
        0, NULL, FALSE);
    if (source == INVALID_HANDLE_VALUE) return FALSE;
    BYTE expected[SHA256_SIZE];
    WCHAR wideDigest[65];
    for (size_t i = 0; i < 64; ++i) wideDigest[i] = (WCHAR)digest[i];
    wideDigest[64] = L'\0';
    BOOL valid = IsSafeDiskFile(source) && ParseDigest(wideDigest, expected);
    HANDLE output = valid ? OpenValidatedPath(destination, GENERIC_WRITE, 0, CREATE_NEW,
        FILE_ATTRIBUTE_NORMAL, NULL, FALSE) : INVALID_HANDLE_VALUE;
    BOOL ok = output != INVALID_HANDLE_VALUE && StagePayload(source, output, expected);
    if (output != INVALID_HANDLE_VALUE) CloseHandle(output);
    CloseHandle(source);
    // A partial file is retained for inspection if verification fails.
    return ok;
}

// Keep a verified recovery entry point outside the temporary staging directory
// before any process is closed or executable is replaced.
static BOOL PrepareRecoveryHelper(LPCWSTR destination, const UpdateTransaction *transaction) {
    WCHAR module[UPDATER_PATH_CAP], helper[UPDATER_PATH_CAP], staging[UPDATER_PATH_CAP];
    DWORD length = GetModuleFileNameW(NULL, module, _countof(module));
    if (!length || length >= _countof(module) ||
        !RecoveryPath(helper, destination, transaction->id, L"update-recovery") ||
        !RecoveryPath(staging, destination, transaction->id, L"update-helper-staging") ||
        !MatchesHash(module, transaction->helperDigest)) return FALSE;
    if (MatchesHash(helper, transaction->helperDigest)) return TRUE;
    if (!CopyVerifiedImage(module, staging, transaction->helperDigest) ||
        !ValidateSameDirectoryPair(staging, helper) ||
        !MoveFileExW(staging, helper, MOVEFILE_WRITE_THROUGH)) return FALSE;
    return MatchesHash(helper, transaction->helperDigest);
}

static HANDLE AcquireStagingLease(LPCWSTR source) {
    WCHAR path[UPDATER_PATH_CAP], module[UPDATER_PATH_CAP];
    if (!ValidateLocalFilePath(source, L"payload.exe", FALSE)) return INVALID_HANDLE_VALUE;
    DWORD moduleLen = GetModuleFileNameW(NULL, module, _countof(module));
    if (!moduleLen || moduleLen >= _countof(module) ||
        !ValidateLocalFilePath(module, NULL, TRUE) ||
        wcsncpy_s(path, _countof(path), source, _TRUNCATE)) return INVALID_HANDLE_VALUE;
    WCHAR *sourceSlash = wcsrchr(path, L'\\'), *moduleSlash = wcsrchr(module, L'\\');
    if (!sourceSlash || !moduleSlash) return INVALID_HANDLE_VALUE;
    // Keep the trailing backslash for drive roots (`C:\`) so CreateFileW does not open the CWD.
    WCHAR sourceDir[UPDATER_PATH_CAP], moduleDir[UPDATER_PATH_CAP];
    if (wcsncpy_s(sourceDir, _countof(sourceDir), path, _TRUNCATE) ||
        wcsncpy_s(moduleDir, _countof(moduleDir), module, _TRUNCATE)) return INVALID_HANDLE_VALUE;
    WCHAR *sdSlash = wcsrchr(sourceDir, L'\\'), *mdSlash = wcsrchr(moduleDir, L'\\');
    if (!sdSlash || !mdSlash) return INVALID_HANDLE_VALUE;
    sdSlash[sdSlash == sourceDir + 2 ? 1 : 0] = L'\0';
    mdSlash[mdSlash == moduleDir + 2 ? 1 : 0] = L'\0';
    *sourceSlash = L'\0';
    if (!IsSameNormalizedDirectory(sourceDir, moduleDir) ||
        wcscat_s(path, _countof(path), L"\\.active")) return INVALID_HANDLE_VALUE;
    for (unsigned attempt = 0; attempt < 100; ++attempt) {
        HANDLE lease = OpenValidatedPath(path, GENERIC_READ | GENERIC_WRITE, 0, OPEN_EXISTING,
            0, NULL, FALSE);
        if (lease != INVALID_HANDLE_VALUE) {
            if (IsSafeDiskFile(lease)) return lease;
            CloseHandle(lease);
            return INVALID_HANDLE_VALUE;
        }
        if (GetLastError() != ERROR_SHARING_VIOLATION) return INVALID_HANDLE_VALUE;
        Sleep(50);
    }
    return INVALID_HANDLE_VALUE;
}

// Verify that `module` sits in the same normalized directory as `destination`
// and matches `<destLeaf>.update-recovery.<32hex>.exe` before touching files.
static BOOL VerifyRecoveryHelperLocation(LPCWSTR destination, LPCWSTR module) {
    WCHAR dstDir[UPDATER_PATH_CAP], modDir[UPDATER_PATH_CAP];
    if (wcsncpy_s(dstDir, _countof(dstDir), destination, _TRUNCATE) ||
        wcsncpy_s(modDir, _countof(modDir), module, _TRUNCATE)) return FALSE;
    WCHAR *dstSlash = wcsrchr(dstDir, L'\\'), *modSlash = wcsrchr(modDir, L'\\');
    LPCWSTR dstOrigSlash = wcsrchr(destination, L'\\'), modOrigSlash = wcsrchr(module, L'\\');
    if (!dstSlash || !modSlash || !dstOrigSlash || !modOrigSlash) return FALSE;
    // Read leaf names from the unmodified inputs so drive-root NUL termination cannot truncate them.
    LPCWSTR dstLeaf = dstOrigSlash + 1, modLeaf = modOrigSlash + 1;
    dstSlash[dstSlash == dstDir + 2 ? 1 : 0] = L'\0';
    modSlash[modSlash == modDir + 2 ? 1 : 0] = L'\0';
    if (!IsSameNormalizedDirectory(dstDir, modDir)) return FALSE;
    WCHAR prefix[UPDATER_PATH_CAP];
    if (_snwprintf_s(prefix, _countof(prefix), _TRUNCATE, L"%ls.update-recovery.", dstLeaf) < 0)
        return FALSE;
    size_t prefixLen = wcslen(prefix);
    size_t modLeafLen = wcslen(modLeaf);
    if (modLeafLen != prefixLen + 32 + 4 ||
        CompareStringOrdinal(modLeaf, (int)prefixLen, prefix, (int)prefixLen, TRUE) != CSTR_EQUAL ||
        _wcsicmp(modLeaf + prefixLen + 32, L".exe") != 0) return FALSE;
    for (size_t i = 0; i < 32; ++i) {
        WCHAR c = modLeaf[prefixLen + i];
        if (!((c >= L'0' && c <= L'9') || (c >= L'a' && c <= L'f') ||
            (c >= L'A' && c <= L'F'))) return FALSE;
    }
    return TRUE;
}

// Manual recovery is available even when the installed executable is missing.
// It never replaces an unrecognized image and keeps the original backup until
// the restored application has acknowledged a safe startup.
static int RecoverUpdate(LPCWSTR destination) {
    WCHAR journal[UPDATER_PATH_CAP], lockPath[UPDATER_PATH_CAP], module[UPDATER_PATH_CAP];
    WCHAR helper[UPDATER_PATH_CAP], backup[UPDATER_PATH_CAP], restore[UPDATER_PATH_CAP];
    WCHAR displaced[UPDATER_PATH_CAP];
    UpdateRecord record = {0};
    if (!ValidateLocalFilePath(destination, NULL, TRUE) ||
        !ValidateNoReparseAncestors(destination)) return 2;
    DWORD length = GetModuleFileNameW(NULL, module, _countof(module));
    if (!length || length >= _countof(module) || !ValidateLocalFilePath(module, NULL, TRUE) ||
        !ValidateNoReparseAncestors(module) ||
        !VerifyRecoveryHelperLocation(destination, module)) return 8;
    if (_snwprintf_s(journal, _countof(journal), _TRUNCATE, L"%ls.update-state", destination) < 0 ||
        _snwprintf_s(lockPath, _countof(lockPath), _TRUNCATE, L"%ls.update-lock", destination) < 0)
        return 4;
    HANDLE lock = OpenValidatedPath(lockPath, GENERIC_WRITE, 0, CREATE_NEW,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_DELETE_ON_CLOSE, NULL, FALSE);
    if (lock == INVALID_HANDLE_VALUE) return 4;
    int result = 8;
    if (!ReadTransaction(journal, &record)) goto done;
    UpdateTransaction *t = &record.transaction;
    if (!RecoveryPath(helper, destination, t->id, L"update-recovery") ||
        CompareStringOrdinal(module, -1, helper, -1, TRUE) != CSTR_EQUAL ||
        !MatchesHash(module, t->helperDigest) ||
        _snwprintf_s(backup, _countof(backup), _TRUNCATE, L"%ls.bak.%lu", destination, t->backupPid) < 0 ||
        !RecoveryPath(restore, destination, t->id, L"update-restore") ||
        !RecoveryPath(displaced, destination, t->id, L"update-displaced") ||
        _snwprintf_s(t->path, _countof(t->path), _TRUNCATE, L"%ls", journal) < 0 ||
        _snwprintf_s(t->temporary, _countof(t->temporary), _TRUNCATE,
            L"%ls.update-state.%lu", destination, GetCurrentProcessId()) < 0) goto done;
    if (!strcmp(record.phase, "Completed") || !strcmp(record.phase, "RolledBack") ||
        !strcmp(record.phase, "Failed") || !MatchesHash(backup, t->previousDigest)) goto done;
    BOOL oldPresent = MatchesHash(destination, t->previousDigest);
    BOOL newPresent = !oldPresent && MatchesHash(destination, t->digest);
    DWORD attributes = GetFileAttributesW(destination);
    BOOL missing = attributes == INVALID_FILE_ATTRIBUTES && GetLastError() == ERROR_FILE_NOT_FOUND;
    if (!oldPresent && !newPresent && !missing) goto done;
    if (newPresent) {
        HWND dock = FindWindowW(L"OpenTaskBarDock", NULL);
        DWORD pid = 0;
        if (dock && GetWindowThreadProcessId(dock, &pid) &&
            !CloseAndWaitPid(pid, destination, FALSE)) goto done;
    }
    if (!RecordTransaction(t, "RollingBack", "pending", "startup_failed")) goto done;
    if (!oldPresent) {
        if (!MatchesHash(restore, t->previousDigest) &&
            !CopyVerifiedImage(backup, restore, t->previousDigest)) goto done;
        if (missing) {
            if (!ValidateSameDirectoryPair(restore, destination) ||
                !MoveFileExW(restore, destination, MOVEFILE_WRITE_THROUGH)) goto done;
        } else {
            if (GetFileAttributesW(displaced) != INVALID_FILE_ATTRIBUTES ||
                GetLastError() != ERROR_FILE_NOT_FOUND ||
                !ValidateNoReparseAncestors(destination) ||
                !ValidateSameDirectoryPair(destination, restore) ||
                !ValidateSameDirectoryPair(destination, displaced) ||
                // REPLACEFILE_WRITE_THROUGH (0x1) is documented as unsupported on Windows;
                // staged durability is provided by FlushFileBuffers before swap.
                !ReplaceFileW(destination, restore, displaced, 0, NULL, NULL))
                goto done;
        }
    }
    if (!MatchesHash(destination, t->previousDigest)) goto done;
    HANDLE desktopToken = NULL;
    if (!MayLaunchDesktop() && !(desktopToken = CaptureShellToken())) { result = 10; goto done; }
    {
        BOOL safe;
        BOOL ready = AwaitVerifiedStartup(destination, t->previousDigest, desktopToken, &safe);
        if (desktopToken) CloseHandle(desktopToken);
        if (!ready) goto done;
    }
    if (!RecordTransaction(t, "RolledBack", "failure", "startup_failed")) goto done;
    DeleteVerified(backup, t->previousDigest);
    DeleteVerified(displaced, t->digest);
    result = 0;
done:
    CloseHandle(lock);
    return result;
}

// A failed startup must not trigger the same automatic update on every launch.
// Publish the digest only after the temporary record has been flushed.
static BOOL RecordStartupFailure(LPCWSTR destination, LPCWSTR digest) {
    if (!ValidateLocalFilePath(destination, NULL, TRUE) ||
        !ValidateNoReparseAncestors(destination)) return FALSE;
    WCHAR path[UPDATER_PATH_CAP], temporary[UPDATER_PATH_CAP];
    if (_snwprintf_s(path, _countof(path), _TRUNCATE, L"%ls.update-failed", destination) < 0 ||
        _snwprintf_s(temporary, _countof(temporary), _TRUNCATE, L"%ls.update-failed.%lu",
            destination, GetCurrentProcessId()) < 0) return FALSE;
    char bytes[2 * SHA256_SIZE];
    for (size_t i = 0; i < sizeof(bytes); ++i) bytes[i] = (char)digest[i];
    HANDLE file = OpenValidatedPath(temporary, GENERIC_WRITE, 0, CREATE_NEW,
        FILE_ATTRIBUTE_NORMAL, NULL, FALSE);
    if (file == INVALID_HANDLE_VALUE) return FALSE;
    DWORD written = 0;
    BOOL ok = WriteFile(file, bytes, sizeof(bytes), &written, NULL) &&
        written == sizeof(bytes) && FlushFileBuffers(file);
    CloseHandle(file);
    if (ok) ok = ValidateSameDirectoryPair(temporary, path) &&
        MoveFileExW(temporary, path, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH);
    if (!ok) DeleteFileW(temporary);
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
    if (argc == 2 && wcsncmp(argv[1], L"--validate-record=", 18) == 0 && argv[1][18]) {
        UpdateRecord record = {0};
        int result = ValidateLocalFilePath(argv[1] + 18, NULL, FALSE) &&
            ReadTransaction(argv[1] + 18, &record) ? 0 : 9;
        LocalFree(argv);
        return result;
    }
    if (argc == 2 && wcsncmp(argv[1], L"--recover=", 10) == 0 && argv[1][10]) {
        int result = RecoverUpdate(argv[1] + 10);
        LocalFree(argv);
        return result;
    }

    DWORD dockPid = 0;
    DWORD settingsPid = 0;
    BOOL seenDockPid = FALSE, seenSettingsPid = FALSE;
    LPCWSTR srcPath = NULL;
    LPCWSTR dstPath = NULL;
    LPCWSTR sha256 = NULL;
    LPCWSTR currentVersion = NULL, targetVersion = NULL, transactionId = NULL;

    for (int i = 1; i < argc; i++) {
        if (wcsncmp(argv[i], L"--pid=", 6) == 0) {
            if (seenDockPid || !ParsePid(argv[i] + 6, &dockPid, TRUE)) { LocalFree(argv); return 2; }
            seenDockPid = TRUE;
        } else if (wcsncmp(argv[i], L"--settings-pid=", 15) == 0) {
            if (seenSettingsPid || !ParsePid(argv[i] + 15, &settingsPid, FALSE)) { LocalFree(argv); return 2; }
            seenSettingsPid = TRUE;
        } else if (wcsncmp(argv[i], L"--src=", 6) == 0) {
            if (srcPath) { LocalFree(argv); return 2; }
            srcPath = argv[i] + 6;
        } else if (wcsncmp(argv[i], L"--dst=", 6) == 0) {
            if (dstPath) { LocalFree(argv); return 2; }
            dstPath = argv[i] + 6;
        } else if (wcsncmp(argv[i], L"--sha256=", 9) == 0) {
            if (sha256) { LocalFree(argv); return 2; }
            sha256 = argv[i] + 9;
        } else if (wcsncmp(argv[i], L"--current-version=", 18) == 0) {
            if (currentVersion) { LocalFree(argv); return 2; }
            currentVersion = argv[i] + 18;
        } else if (wcsncmp(argv[i], L"--target-version=", 17) == 0) {
            if (targetVersion) { LocalFree(argv); return 2; }
            targetVersion = argv[i] + 17;
        } else if (wcsncmp(argv[i], L"--transaction-id=", 17) == 0) {
            if (transactionId) { LocalFree(argv); return 2; }
            transactionId = argv[i] + 17;
        } else {
            LocalFree(argv);
            return 2;
        }
    }

    BYTE expected[SHA256_SIZE];
    if (!ValidateLocalFilePath(srcPath, L"payload.exe", FALSE) ||
        !ValidateLocalFilePath(dstPath, NULL, TRUE) ||
        !ParseDigest(sha256, expected)) {
        LocalFree(argv);
        return 2;
    }
    HANDLE stagingLease = AcquireStagingLease(srcPath);
    if (stagingLease == INVALID_HANDLE_VALUE) {
        LocalFree(argv);
        return 4;
    }

    WCHAR bakPath[UPDATER_PATH_CAP], newPath[UPDATER_PATH_CAP], lockPath[UPDATER_PATH_CAP];
    unsigned long pid = GetCurrentProcessId();
    if (_snwprintf_s(bakPath, UPDATER_PATH_CAP, _TRUNCATE, L"%ls.bak.%lu", dstPath, pid) < 0 ||
        _snwprintf_s(newPath, UPDATER_PATH_CAP, _TRUNCATE, L"%ls.new.%lu", dstPath, pid) < 0 ||
        _snwprintf_s(lockPath, UPDATER_PATH_CAP, _TRUNCATE, L"%ls.update-lock", dstPath) < 0) {
        LocalFree(argv);
        CloseHandle(stagingLease);
        return 4;
    }

    if (!ValidateNoReparseAncestors(dstPath) || !ValidateNoReparseAncestors(srcPath)) {
        CloseHandle(stagingLease);
        LocalFree(argv);
        return 4;
    }

    // Serialize all updaters for this destination, including Settings and the watcher.
    HANDLE lock = OpenValidatedPath(lockPath, GENERIC_WRITE, 0, CREATE_NEW,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_DELETE_ON_CLOSE, NULL, FALSE);
    if (lock == INVALID_HANDLE_VALUE) {
        CloseHandle(stagingLease);
        LocalFree(argv);
        return 4;
    }

    UpdateTransaction transaction = {0};
    char validCurrent[81], validTarget[81], validId[33];
    if (!ValidateTransactionMetadata(currentVersion, targetVersion, transactionId,
            validCurrent, validTarget, validId) ||
        !ReclaimPreviousTransaction(dstPath) ||
        !InitializeTransaction(&transaction, dstPath, currentVersion, targetVersion, sha256, transactionId, pid) ||
        !RecordTransaction(&transaction, "Verifying", "pending", "none")) {
        CloseHandle(lock);
        CloseHandle(stagingLease);
        LocalFree(argv);
        return 9;
    }

    int result = 3;
    BOOL staged = FALSE;
    BOOL dockClosed = FALSE;
    BOOL rolledBack = FALSE;
    HANDLE desktopToken = NULL;
    HANDLE source = OpenValidatedPath(srcPath, GENERIC_READ | DELETE, FILE_SHARE_READ, OPEN_EXISTING,
        0, L"payload.exe", FALSE);
    if (source == INVALID_HANDLE_VALUE || !IsSafeDiskFile(source)) {
        goto cleanup;
    }
    // Preserve any recovery backup left by a previous failed transaction.
    if (GetFileAttributesW(bakPath) != INVALID_FILE_ATTRIBUTES || GetLastError() != ERROR_FILE_NOT_FOUND) {
        result = 4;
        goto cleanup;
    }
    HANDLE output = OpenValidatedPath(newPath, GENERIC_WRITE, 0, CREATE_NEW,
        FILE_ATTRIBUTE_NORMAL, NULL, FALSE);
    if (output == INVALID_HANDLE_VALUE) {
        goto cleanup;
    }
    staged = TRUE;
    BOOL verified = StagePayload(source, output, expected);
    CloseHandle(output);
    if (!verified) {
        goto cleanup;
    }
    if (!PrepareRecoveryHelper(dstPath, &transaction)) {
        goto cleanup;
    }
    if (!MayLaunchDesktop()) {
        desktopToken = CaptureDesktopToken(dockPid ? dockPid : settingsPid, dstPath);
        if (!desktopToken) { result = 7; goto cleanup; }
    }

    // Close the dock first: its shutdown path also closes spawned Settings
    // windows. If Settings still refuses to exit afterwards, the dock has
    // already been closed, so cleanup must relaunch the installed binary.
    // A hung dock or PID mismatch aborts installation.
    if (!RecordTransaction(&transaction, "AwaitingShutdown", "pending", "none")) goto cleanup;
    if (!CloseAndWaitPid(dockPid, dstPath, TRUE)) {
        result = 7;
        goto cleanup;
    }
    dockClosed = dockPid != 0;
    if (!CloseAndWaitPid(settingsPid, dstPath, FALSE)) {
        result = 7;
        goto cleanup;
    }
    dockClosed = dockClosed || settingsPid != 0;

    result = 5;
    if (!RecordTransaction(&transaction, "Installing", "pending", "none")) goto cleanup;
    for (int attempt = 0; attempt < SWAP_RETRIES; attempt++) {
        if (!ValidateNoReparseAncestors(dstPath) ||
            GetFileAttributesW(bakPath) != INVALID_FILE_ATTRIBUTES ||
            GetLastError() != ERROR_FILE_NOT_FOUND) {
            result = 4;
            goto cleanup;
        }
        // REPLACEFILE_WRITE_THROUGH (0x1) is documented as unsupported on Windows;
        // staged durability is provided by FlushFileBuffers before swap.
        if (ValidateSameDirectoryPair(dstPath, newPath) &&
            ValidateSameDirectoryPair(dstPath, bakPath) &&
            ReplaceFileW(dstPath, newPath, bakPath, 0, NULL, NULL)) {
            staged = FALSE;
            if (!MatchesHash(dstPath, transaction.digest)) { result = 8; goto cleanup; }
            BOOL safeToRestore = FALSE;
            BOOL recorded = RecordTransaction(&transaction, "VerifyingStartup", "pending", "none");
            safeToRestore = TRUE;
            if (recorded && AwaitVerifiedStartup(dstPath, transaction.digest, desktopToken, &safeToRestore)) {
                if (!RecordTransaction(&transaction, "Completed", "success", "none")) {
                    result = 8; // The new process is running; retain the backup.
                    goto cleanup;
                }
                DeleteVerified(bakPath, transaction.previousDigest);
                WCHAR helperPath[UPDATER_PATH_CAP];
                if (RecoveryPath(helperPath, dstPath, transaction.id, L"update-recovery"))
                    DeleteVerified(helperPath, transaction.helperDigest);
                WCHAR failedPath[UPDATER_PATH_CAP];
                if (_snwprintf_s(failedPath, _countof(failedPath), _TRUNCATE,
                    L"%ls.update-failed", dstPath) >= 0) DeleteFileW(failedPath);
                result = 0;
                goto cleanup;
            }
            // The digest identifies the failed payload without storing paths or credentials.
            RecordStartupFailure(dstPath, sha256);
            if (!RecordTransaction(&transaction, "RollingBack", "pending", "startup_failed")) {
                result = 8;
                goto cleanup;
            }
            if (!safeToRestore) {
                // The new process may still own the image. Preserve the backup
                // for recovery rather than overwriting a running executable.
                result = 8;
                goto cleanup;
            }
            result = 6;
            WCHAR restore[UPDATER_PATH_CAP], displaced[UPDATER_PATH_CAP];
            if (!RecoveryPath(restore, dstPath, transaction.id, L"update-restore") ||
                !RecoveryPath(displaced, dstPath, transaction.id, L"update-displaced") ||
                !ValidateNoReparseAncestors(dstPath) ||
                GetFileAttributesW(displaced) != INVALID_FILE_ATTRIBUTES ||
                GetLastError() != ERROR_FILE_NOT_FOUND ||
                !CopyVerifiedImage(bakPath, restore, transaction.previousDigest) ||
                !ValidateSameDirectoryPair(dstPath, restore) ||
                !ValidateSameDirectoryPair(dstPath, displaced) ||
                // REPLACEFILE_WRITE_THROUGH (0x1) is documented as unsupported on Windows;
                // staged durability is provided by FlushFileBuffers before swap.
                !ReplaceFileW(dstPath, restore, displaced, 0, NULL, NULL) ||
                !MatchesHash(dstPath, transaction.previousDigest)) {
                result = 8;
                goto cleanup;
            }
            rolledBack = TRUE;
            if (!AwaitVerifiedStartup(dstPath, transaction.previousDigest, desktopToken, &safeToRestore)) {
                result = 8;
                goto cleanup;
            }
            break;
        }
        DWORD error = GetLastError();
        if (error == ERROR_UNABLE_TO_MOVE_REPLACEMENT_2) {
            // The destination may be missing. Preserve the backup and the
            // Installing record for the durable recovery entry point.
            result = 8;
            goto cleanup;
        }
        if (error != ERROR_SHARING_VIOLATION && error != ERROR_LOCK_VIOLATION &&
            error != ERROR_ACCESS_DENIED && error != ERROR_USER_MAPPED_FILE) {
            break;
        }
        Sleep(SWAP_SLEEP_MS);
    }

cleanup:
    // An uncertain swap retains the backup and the recovery entry point.
    if (result != 0 && result != 8 && !rolledBack && dockClosed && (desktopToken || MayLaunchDesktop())) {
        BOOL safe;
        if (!AwaitVerifiedStartup(dstPath, transaction.previousDigest, desktopToken, &safe)) result = 6;
    }
    if (result != 0 && result != 8) {
        BOOL recorded = RecordTransaction(&transaction, rolledBack ? "RolledBack" : "Failed", "failure",
            rolledBack ? "startup_failed" : result == 7 ? "shutdown_failed" : "installation_failed");
        if (recorded && rolledBack) {
            WCHAR displaced[UPDATER_PATH_CAP];
            DeleteVerified(bakPath, transaction.previousDigest);
            if (RecoveryPath(displaced, dstPath, transaction.id, L"update-displaced"))
                DeleteVerified(displaced, transaction.digest);
        }
    }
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
    if (desktopToken) CloseHandle(desktopToken);
    CloseHandle(lock);
    CloseHandle(stagingLease);
    LocalFree(argv);
    return result;
}
