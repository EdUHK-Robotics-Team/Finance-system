// 完成页在安装事务结束后才显示。沿用已经安装好的开始菜单快捷方式，
// 保留它的工作目录和图标，只给当前用户创建桌面入口。
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <msi.h>
#include <shlobj.h>
#include <strsafe.h>

static BOOL link_path(int folder, wchar_t path[MAX_PATH]) {
    return SUCCEEDED(SHGetFolderPathW(NULL, folder, NULL, SHGFP_TYPE_CURRENT, path)) &&
           SUCCEEDED(StringCchCatW(path, MAX_PATH, L"\\EdUHK Robotics Finance.lnk"));
}

// 只清理和开始菜单完全相同的副本。用户换过目标、同名文件、链接和读取失败都保留。
static BOOL same_link(HANDLE menu, HANDLE desktop) {
    BY_HANDLE_FILE_INFORMATION info;
    if (!GetFileInformationByHandle(desktop, &info) ||
        (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)) return FALSE;
    BYTE a[4096], b[4096];
    DWORD na, nb;
    do {
        if (!ReadFile(menu, a, sizeof(a), &na, NULL) || !ReadFile(desktop, b, sizeof(b), &nb, NULL) ||
            na != nb || memcmp(a, b, na) != 0) return FALSE;
    } while (na != 0);
    return TRUE;
}

__declspec(dllexport) UINT WINAPI CreateDesktopLink(MSIHANDLE session) {
    (void)session;
    wchar_t menu[MAX_PATH], desktop[MAX_PATH];
    if (link_path(CSIDL_COMMON_PROGRAMS, menu) && link_path(CSIDL_DESKTOPDIRECTORY, desktop)) {
        if (CopyFileW(menu, desktop, TRUE)) return ERROR_SUCCESS;
        if (GetLastError() == ERROR_FILE_EXISTS) return ERROR_SUCCESS;
    }
    MessageBoxW(NULL, L"未能创建桌面快捷方式。仍可从“开始”菜单打开财务系统。",
                L"EdUHK Robotics Finance", MB_OK | MB_ICONWARNING | MB_SETFOREGROUND);
    return ERROR_SUCCESS;
}

__declspec(dllexport) UINT WINAPI RemoveDesktopLink(MSIHANDLE session) {
    (void)session;
    wchar_t menu[MAX_PATH], desktop[MAX_PATH];
    if (!link_path(CSIDL_COMMON_PROGRAMS, menu) || !link_path(CSIDL_DESKTOPDIRECTORY, desktop))
        return ERROR_SUCCESS;
    HANDLE source = CreateFileW(menu, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    if (source == INVALID_HANDLE_VALUE) return ERROR_SUCCESS;
    HANDLE copy = CreateFileW(desktop, GENERIC_READ | DELETE, FILE_SHARE_READ, NULL, OPEN_EXISTING,
                              FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    if (copy != INVALID_HANDLE_VALUE) {
        if (same_link(source, copy)) {
            FILE_DISPOSITION_INFO remove = { TRUE };
            SetFileInformationByHandle(copy, FileDispositionInfo, &remove, sizeof(remove));
        }
        CloseHandle(copy);
    }
    CloseHandle(source);
    return ERROR_SUCCESS;
}
