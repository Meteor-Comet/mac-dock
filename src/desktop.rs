use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    BOOL, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT,
    WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::System::Threading::{WaitForMultipleObjects, INFINITE};
use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_PublicDesktop, SHGetFileInfoW, SHGetImageList, SHGetKnownFolderPath,
    ShellExecuteW, KF_FLAG_DEFAULT, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SYSICONINDEX,
    SHIL_EXTRALARGE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, EnumWindows, FindWindowExW, FindWindowW, GetIconInfo, IsWindowVisible,
    PostMessageW, ShowWindow, HICON, ICONINFO, SW_HIDE, SW_SHOWNORMAL, SW_SHOWNOACTIVATE, WM_APP,
};

pub const WM_APP_REFRESH_DESKTOP: u32 = WM_APP + 2;
pub const ICON_TARGET_SIZE: u32 = 64;
const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE_NAME: PCWSTR = w!("MacDesktopDock");

static NATIVE_ORIGINALLY_VISIBLE: AtomicBool = AtomicBool::new(false);
static NATIVE_CURRENTLY_HIDDEN: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemCategory {
    App,
    Folder,
    File,
}

#[derive(Debug, Clone)]
pub struct IconPixels {
    pub width: u32,
    pub height: u32,
    pub premul_bgra: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct DesktopItem {
    pub path: PathBuf,
    pub path_key: String,
    pub display_name: String,
    pub category: ItemCategory,
    pub modified_secs: u64,
    pub icon: Option<IconPixels>,
}

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn clean_display_name(file_name: &str, is_dir: bool) -> String {
    if is_dir {
        return file_name.to_string();
    }
    let lower = file_name.to_lowercase();
    for ext in [".lnk", ".url", ".appref-ms"] {
        if lower.ends_with(ext) && file_name.len() > ext.len() {
            return file_name[..file_name.len() - ext.len()].to_string();
        }
    }
    file_name.to_string()
}

pub fn categorize_item(path: &Path, is_dir: bool) -> ItemCategory {
    if is_dir {
        return ItemCategory::Folder;
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .as_deref()
    {
        Some("lnk" | "exe" | "url" | "bat" | "cmd" | "appref-ms" | "msi") => ItemCategory::App,
        _ => ItemCategory::File,
    }
}

pub fn premultiply_bgra(bgra: &mut [u8]) {
    for px in bgra.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
            px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
            px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
        }
    }
}

pub fn downscale_premul_bgra(src: &[u8], sw: u32, sh: u32, tw: u32, th: u32) -> Vec<u8> {
    if sw == tw && sh == th {
        return src.to_vec();
    }
    if sw == 0 || sh == 0 || tw == 0 || th == 0 {
        return Vec::new();
    }
    let mut dst = vec![0u8; (tw * th * 4) as usize];
    let sx_ratio = sw as f32 / tw as f32;
    let sy_ratio = sh as f32 / th as f32;

    for dy in 0..th {
        let y0 = dy as f32 * sy_ratio;
        let y1 = ((dy + 1) as f32 * sy_ratio).min(sh as f32);
        let iy0 = y0.floor() as u32;
        let iy1 = y1.ceil() as u32;
        for dx in 0..tw {
            let x0 = dx as f32 * sx_ratio;
            let x1 = ((dx + 1) as f32 * sx_ratio).min(sw as f32);
            let ix0 = x0.floor() as u32;
            let ix1 = x1.ceil() as u32;

            let mut acc = [0.0f32; 4];
            let mut weight_sum = 0.0f32;

            for sy in iy0..iy1.min(sh) {
                let wy = (y1.min((sy + 1) as f32) - y0.max(sy as f32)).max(0.0);
                if wy == 0.0 {
                    continue;
                }
                for sx in ix0..ix1.min(sw) {
                    let wx = (x1.min((sx + 1) as f32) - x0.max(sx as f32)).max(0.0);
                    let w = wx * wy;
                    if w == 0.0 {
                        continue;
                    }
                    let si = ((sy * sw + sx) * 4) as usize;
                    acc[0] += src[si] as f32 * w;
                    acc[1] += src[si + 1] as f32 * w;
                    acc[2] += src[si + 2] as f32 * w;
                    acc[3] += src[si + 3] as f32 * w;
                    weight_sum += w;
                }
            }

            let di = ((dy * tw + dx) * 4) as usize;
            if weight_sum > 0.0 {
                for c in 0..4 {
                    dst[di + c] = (acc[c] / weight_sum).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
    dst
}

fn known_folder_path(folder_id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let raw: PWSTR = SHGetKnownFolderPath(folder_id, KF_FLAG_DEFAULT, None).ok()?;
        let path_str = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        path_str.map(PathBuf::from)
    }
}

pub fn desktop_directories() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(user) = known_folder_path(&FOLDERID_Desktop) {
        if user.is_dir() {
            dirs.push(user);
        }
    }
    if let Some(public) = known_folder_path(&FOLDERID_PublicDesktop) {
        if public.is_dir() && !dirs.iter().any(|d| d.to_string_lossy().eq_ignore_ascii_case(&public.to_string_lossy())) {
            dirs.push(public);
        }
    }
    dirs
}

fn read_hicon_pixels(hicon: HICON) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut info = ICONINFO::default();
        if GetIconInfo(hicon, &mut info).is_err() {
            return None;
        }

        let res = (|| -> Option<(u32, u32, Vec<u8>)> {
            let hdc = CreateCompatibleDC(None);
            if hdc.is_invalid() {
                return None;
            }
            let out = (|| -> Option<(u32, u32, Vec<u8>)> {
                let target_bm = if !info.hbmColor.is_invalid() {
                    info.hbmColor
                } else {
                    info.hbmMask
                };
                if target_bm.is_invalid() {
                    return None;
                }

                let mut bmi = BITMAPINFO::default();
                bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                if GetDIBits(hdc, target_bm, 0, 0, None, &mut bmi, DIB_RGB_COLORS) == 0 {
                    return None;
                }

                let w = bmi.bmiHeader.biWidth.unsigned_abs();
                let mut h = bmi.bmiHeader.biHeight.unsigned_abs();
                if info.hbmColor.is_invalid() {
                    h /= 2;
                }
                if w == 0 || h == 0 || w > 512 || h > 512 {
                    return None;
                }

                bmi.bmiHeader.biWidth = w as i32;
                bmi.bmiHeader.biHeight = -(h as i32); // top-down
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB.0;
                bmi.bmiHeader.biSizeImage = w * h * 4;

                let mut pixels = vec![0u8; (w * h * 4) as usize];
                let lines = GetDIBits(
                    hdc,
                    target_bm,
                    0,
                    h,
                    Some(pixels.as_mut_ptr() as *mut _),
                    &mut bmi,
                    DIB_RGB_COLORS,
                );
                if lines == 0 {
                    return None;
                }

                if !info.hbmColor.is_invalid() {
                    let has_alpha = pixels.chunks_exact(4).any(|px| px[3] != 0);
                    if !has_alpha && !info.hbmMask.is_invalid() {
                        let mut mask_bmi = BITMAPINFO::default();
                        mask_bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                        mask_bmi.bmiHeader.biWidth = w as i32;
                        mask_bmi.bmiHeader.biHeight = -(h as i32);
                        mask_bmi.bmiHeader.biPlanes = 1;
                        mask_bmi.bmiHeader.biBitCount = 32;
                        mask_bmi.bmiHeader.biCompression = BI_RGB.0;
                        let mut mask_px = vec![0u8; (w * h * 4) as usize];
                        if GetDIBits(
                            hdc,
                            info.hbmMask,
                            0,
                            h,
                            Some(mask_px.as_mut_ptr() as *mut _),
                            &mut mask_bmi,
                            DIB_RGB_COLORS,
                        ) != 0
                        {
                            for (px, mp) in pixels.chunks_exact_mut(4).zip(mask_px.chunks_exact(4)) {
                                // White mask pixel = transparent, black = opaque
                                let is_transparent = mp[0] > 127 && mp[1] > 127 && mp[2] > 127;
                                px[3] = if is_transparent { 0 } else { 255 };
                            }
                        } else {
                            for px in pixels.chunks_exact_mut(4) {
                                px[3] = 255;
                            }
                        }
                    }
                } else {
                    // Monochrome fallback icon
                    for px in pixels.chunks_exact_mut(4) {
                        px[3] = if px[0] > 127 { 0 } else { 255 };
                    }
                }

                Some((w, h, pixels))
            })();
            let _ = DeleteDC(hdc);
            out
        })();

        if !info.hbmColor.is_invalid() {
            let _ = DeleteObject(info.hbmColor);
        }
        if !info.hbmMask.is_invalid() {
            let _ = DeleteObject(info.hbmMask);
        }
        res
    }
}

fn extract_from_imagelist(index: i32, list_id: i32) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let il: IImageList = SHGetImageList(list_id).ok()?;
        let hicon = il.GetIcon(index, ILD_TRANSPARENT.0).ok()?;
        if hicon.is_invalid() {
            return None;
        }
        let pixels = read_hicon_pixels(hicon);
        let _ = DestroyIcon(hicon);
        pixels
    }
}

pub fn extract_icon_pixels(path: &Path) -> Option<IconPixels> {
    let wide = to_wide(&path.to_string_lossy());
    let mut sfi = SHFILEINFOW::default();
    let res = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut sfi),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX,
        )
    };
    let mut chosen = if res != 0 {
        extract_from_imagelist(sfi.iIcon, SHIL_EXTRALARGE as i32)
    } else {
        None
    };

    if chosen.is_none() {
        let mut sfi_fallback = SHFILEINFOW::default();
        let fb = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut sfi_fallback),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            )
        };
        if fb != 0 && !sfi_fallback.hIcon.is_invalid() {
            chosen = read_hicon_pixels(sfi_fallback.hIcon);
            unsafe {
                let _ = DestroyIcon(sfi_fallback.hIcon);
            }
        }
    }

    let (w, h, mut bgra) = chosen?;
    premultiply_bgra(&mut bgra);
    let final_px = if w > ICON_TARGET_SIZE || h > ICON_TARGET_SIZE {
        downscale_premul_bgra(&bgra, w, h, ICON_TARGET_SIZE, ICON_TARGET_SIZE)
    } else {
        bgra
    };
    let (fw, fh) = if w > ICON_TARGET_SIZE || h > ICON_TARGET_SIZE {
        (ICON_TARGET_SIZE, ICON_TARGET_SIZE)
    } else {
        (w, h)
    };

    Some(IconPixels {
        width: fw,
        height: fh,
        premul_bgra: final_px,
    })
}

pub fn ensure_item_icon(
    item: &mut DesktopItem,
    cache: &mut HashMap<String, (u64, IconPixels)>,
) {
    if item.icon.is_some() {
        return;
    }
    if let Some((cached_mtime, cached_icon)) = cache.get(&item.path_key) {
        if *cached_mtime == item.modified_secs {
            item.icon = Some(cached_icon.clone());
            return;
        }
    }
    if let Some(px) = extract_icon_pixels(&item.path) {
        cache.insert(item.path_key.clone(), (item.modified_secs, px.clone()));
        item.icon = Some(px);
    }
}

pub fn scan_desktop_items(cache: &HashMap<String, (u64, IconPixels)>) -> Vec<DesktopItem> {
    let dirs = desktop_directories();
    let mut items = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut seen_user_lnks: HashSet<String> = HashSet::new();

    for (dir_idx, dir) in dirs.into_iter().enumerate() {
        let is_user_dir = dir_idx == 0;
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let file_name = entry.file_name().to_string_lossy().to_string();
            if file_name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                let attrs = meta.file_attributes();
                if (attrs & FILE_ATTRIBUTE_HIDDEN.0) != 0 || (attrs & FILE_ATTRIBUTE_SYSTEM.0) != 0
                {
                    continue;
                }
            }

            let path_key = path.to_string_lossy().to_lowercase();
            if !seen_paths.insert(path_key.clone()) {
                continue;
            }

            let is_dir = meta.is_dir();
            let display_name = clean_display_name(&file_name, is_dir);
            let category = categorize_item(&path, is_dir);
            if category == ItemCategory::App {
                let name_key = display_name.to_lowercase();
                if is_user_dir {
                    seen_user_lnks.insert(name_key);
                } else if seen_user_lnks.contains(&name_key) {
                    continue;
                }
            }

            let modified_secs = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);

            let icon = cache
                .get(&path_key)
                .filter(|(cached_mtime, _)| *cached_mtime == modified_secs)
                .map(|(_, cached_icon)| cached_icon.clone());

            items.push(DesktopItem {
                path,
                path_key,
                display_name,
                category,
                modified_secs,
                icon,
            });
        }
    }

    items.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    items
}

pub fn launch_item(path: &Path) {
    let path_w = to_wide(&path.to_string_lossy());
    let dir_w = path.parent().map(|p| to_wide(&p.to_string_lossy()));
    let dir_ptr = dir_w
        .as_ref()
        .map(|v| PCWSTR(v.as_ptr()))
        .unwrap_or(PCWSTR::null());
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            dir_ptr,
            SW_SHOWNORMAL,
        );
    }
}

pub fn open_item_location(path: &Path) {
    let params = format!("/select,\"{}\"", path.to_string_lossy());
    let params_w = to_wide(&params);
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            w!("explorer.exe"),
            PCWSTR(params_w.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn open_folder(path: &Path) {
    let path_w = to_wide(&path.to_string_lossy());
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

struct EnumDefViewCtx {
    defview: HWND,
    parent: HWND,
}

unsafe extern "system" fn enum_workerw_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumDefViewCtx);
    if let Ok(defview) = FindWindowExW(hwnd, None, w!("SHELLDLL_DefView"), PCWSTR::null()) {
        if !defview.is_invalid() {
            ctx.defview = defview;
            ctx.parent = hwnd;
            return BOOL(0);
        }
    }
    BOOL(1)
}

/// Returns `(SysListView32, SHELLDLL_DefView_parent)`.
pub fn find_desktop_listview() -> Option<(HWND, HWND)> {
    unsafe {
        let mut defview = HWND::default();
        let mut parent = HWND::default();
        if let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null()) {
            if !progman.is_invalid() {
                if let Ok(dv) = FindWindowExW(progman, None, w!("SHELLDLL_DefView"), PCWSTR::null())
                {
                    if !dv.is_invalid() {
                        defview = dv;
                        parent = progman;
                    }
                }
            }
        }
        if defview.is_invalid() {
            let mut ctx = EnumDefViewCtx {
                defview: HWND::default(),
                parent: HWND::default(),
            };
            let _ = EnumWindows(Some(enum_workerw_proc), LPARAM(&mut ctx as *mut _ as isize));
            defview = ctx.defview;
            parent = ctx.parent;
        }
        if defview.is_invalid() {
            return None;
        }
        let list_view = FindWindowExW(defview, None, w!("SysListView32"), PCWSTR::null()).ok()?;
        if list_view.is_invalid() {
            return None;
        }
        Some((list_view, parent))
    }
}

pub struct NativeDesktopController;

impl NativeDesktopController {
    pub fn new() -> Self {
        if let Some((lv, _)) = find_desktop_listview() {
            let visible = unsafe { IsWindowVisible(lv).as_bool() };
            NATIVE_ORIGINALLY_VISIBLE.store(visible, Ordering::SeqCst);
        } else {
            NATIVE_ORIGINALLY_VISIBLE.store(false, Ordering::SeqCst);
        }
        NATIVE_CURRENTLY_HIDDEN.store(false, Ordering::SeqCst);
        Self
    }

    pub fn set_hidden(&self, hide: bool) {
        let Some((lv, _)) = find_desktop_listview() else {
            return;
        };
        if hide {
            if !NATIVE_CURRENTLY_HIDDEN.load(Ordering::SeqCst) {
                let visible = unsafe { IsWindowVisible(lv).as_bool() };
                NATIVE_ORIGINALLY_VISIBLE.store(visible, Ordering::SeqCst);
            }
            if NATIVE_ORIGINALLY_VISIBLE.load(Ordering::SeqCst) {
                unsafe {
                    let _ = ShowWindow(lv, SW_HIDE);
                }
                NATIVE_CURRENTLY_HIDDEN.store(true, Ordering::SeqCst);
            }
        } else {
            restore_native_desktop_icons_if_hidden();
        }
    }
}

impl Drop for NativeDesktopController {
    fn drop(&mut self) {
        restore_native_desktop_icons_if_hidden();
    }
}

pub fn restore_native_desktop_icons_if_hidden() {
    if NATIVE_CURRENTLY_HIDDEN.swap(false, Ordering::SeqCst)
        && NATIVE_ORIGINALLY_VISIBLE.load(Ordering::SeqCst)
    {
        if let Some((lv, _)) = find_desktop_listview() {
            unsafe {
                let _ = ShowWindow(lv, SW_SHOWNOACTIVATE);
            }
        }
    }
}

pub fn format_run_value(exe_path: &Path) -> String {
    format!("\"{}\"", exe_path.to_string_lossy())
}

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_QUERY_VALUE, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }
        let mut data_len: u32 = 0;
        let status = RegQueryValueExW(
            hkey,
            RUN_VALUE_NAME,
            None,
            None,
            None,
            Some(&mut data_len),
        );
        let _ = RegCloseKey(hkey);
        status == ERROR_SUCCESS && data_len > 2
    }
}

pub fn set_autostart_enabled(enable: bool) -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_SET_VALUE, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }
        let ok = if enable {
            if let Ok(exe) = std::env::current_exe() {
                let wide = to_wide(&format_run_value(&exe));
                let bytes =
                    std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                RegSetValueExW(hkey, RUN_VALUE_NAME, 0, REG_SZ, Some(bytes)) == ERROR_SUCCESS
            } else {
                false
            }
        } else {
            let status = RegDeleteValueW(hkey, RUN_VALUE_NAME);
            status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND
        };
        let _ = RegCloseKey(hkey);
        ok
    }
}

pub fn spawn_desktop_watcher(target_hwnd: HWND) {
    let hwnd_raw = target_hwnd.0 as isize;
    let dirs = desktop_directories();
    if dirs.is_empty() {
        return;
    }

    thread::spawn(move || unsafe {
        let mut handles: Vec<HANDLE> = Vec::new();
        let flags = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_LAST_WRITE;
        for dir in &dirs {
            let wide = to_wide(&dir.to_string_lossy());
            if let Ok(h) = FindFirstChangeNotificationW(PCWSTR(wide.as_ptr()), BOOL(0), flags) {
                if !h.is_invalid() {
                    handles.push(h);
                }
            }
        }
        if handles.is_empty() {
            return;
        }

        loop {
            let wait = WaitForMultipleObjects(&handles, false, INFINITE);
            let base = WAIT_OBJECT_0.0;
            let count = handles.len() as u32;
            if wait.0 >= base && wait.0 < base + count {
                // Re-arm triggered handle
                let idx = (wait.0 - base) as usize;
                let _ = FindNextChangeNotification(handles[idx]);

                // Debounce rapid bursts for 350ms
                loop {
                    let next = WaitForMultipleObjects(&handles, false, 350);
                    if next.0 >= base && next.0 < base + count {
                        let nidx = (next.0 - base) as usize;
                        let _ = FindNextChangeNotification(handles[nidx]);
                    } else if next == WAIT_TIMEOUT {
                        break;
                    } else {
                        break;
                    }
                }

                let hwnd = HWND(hwnd_raw as *mut _);
                if PostMessageW(hwnd, WM_APP_REFRESH_DESKTOP, WPARAM(0), LPARAM(0)).is_err() {
                    break;
                }
            } else {
                thread::sleep(Duration::from_millis(500));
                break;
            }
        }

        for h in handles {
            let _ = FindCloseChangeNotification(h);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_display_name() {
        assert_eq!(clean_display_name("Chrome.lnk", false), "Chrome");
        assert_eq!(clean_display_name("Example.URL", false), "Example");
        assert_eq!(clean_display_name("Tool.appref-ms", false), "Tool");
        assert_eq!(clean_display_name("report.pdf", false), "report.pdf");
        assert_eq!(clean_display_name("MyFolder.lnk", true), "MyFolder.lnk");
        assert_eq!(clean_display_name(".lnk", false), ".lnk");
    }

    #[test]
    fn test_categorize_item() {
        assert_eq!(categorize_item(Path::new("a.lnk"), false), ItemCategory::App);
        assert_eq!(categorize_item(Path::new("a.EXE"), false), ItemCategory::App);
        assert_eq!(categorize_item(Path::new("a.url"), false), ItemCategory::App);
        assert_eq!(categorize_item(Path::new("folder"), true), ItemCategory::Folder);
        assert_eq!(categorize_item(Path::new("doc.docx"), false), ItemCategory::File);
    }

    #[test]
    fn test_premultiply_and_downscale() {
        let mut px = vec![
            200, 100, 50, 128, // ~50% alpha
            255, 255, 255, 0, // transparent
            100, 200, 50, 255, // opaque
            0, 0, 0, 255, // black opaque
        ];
        premultiply_bgra(&mut px);
        assert_eq!(px[3], 128);
        assert_eq!(px[0], 100);
        assert_eq!(px[1], 50);
        assert_eq!(px[2], 25);
        assert_eq!(&px[4..8], &[0, 0, 0, 0]);
        assert_eq!(&px[8..12], &[100, 200, 50, 255]);

        let down = downscale_premul_bgra(&px, 2, 2, 1, 1);
        assert_eq!(down.len(), 4);
        assert_eq!(down[0], 50); // (100+0+100+0)/4
        assert_eq!(down[1], 63); // (50+0+200+0)/4 = 62.5 -> 63
        assert_eq!(down[3], 160); // (128+0+255+255)/4 = 159.5 -> 160
    }

    #[test]
    fn test_format_run_value() {
        let p = Path::new(r"D:\文档\My Apps\mac-dock.exe");
        assert_eq!(format_run_value(p), r#""D:\文档\My Apps\mac-dock.exe""#);
    }
}
