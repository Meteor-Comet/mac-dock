use std::mem::size_of;

use windows::core::w;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    SetForegroundWindow, TrackPopupMenu, HICON, HMENU, ICONINFO, MF_CHECKED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TPM_TOPALIGN, WM_APP,
};

use crate::config::{AppConfig, ThemeMode};

pub const WM_APP_TRAY: u32 = WM_APP + 1;
const TRAY_ICON_ID: u32 = 1;

pub const CMD_TOGGLE_DRAWER: u32 = 1001;
pub const CMD_REFRESH: u32 = 1002;
pub const CMD_TOGGLE_HIDE_NATIVE: u32 = 1003;
pub const CMD_TOGGLE_TOP_MOST: u32 = 1004;
pub const CMD_TOGGLE_AUTOSTART: u32 = 1005;
pub const CMD_MAX_6: u32 = 1010;
pub const CMD_MAX_8: u32 = 1011;
pub const CMD_MAX_10: u32 = 1012;
pub const CMD_MAX_12: u32 = 1013;
pub const CMD_THEME_DARK: u32 = 1020;
pub const CMD_THEME_LIGHT: u32 = 1021;
pub const CMD_OPEN_CONFIG_DIR: u32 = 1030;
pub const CMD_EXIT: u32 = 1099;

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let hicon = create_dock_tray_icon();
        let mut tray = Self {
            hwnd,
            hicon,
            added: false,
        };
        tray.ensure_added();
        tray
    }

    pub fn ensure_added(&mut self) {
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = TRAY_ICON_ID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_APP_TRAY;
        nid.hIcon = self.hicon;

        let tip: Vec<u16> = "Mac Desktop Dock".encode_utf16().collect();
        let len = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..len].copy_from_slice(&tip[..len]);

        self.added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            let mut nid = NOTIFYICONDATAW::default();
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = TRAY_ICON_ID;
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.added = false;
        }
        if !self.hicon.is_invalid() {
            unsafe {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}

pub fn show_settings_menu(hwnd: HWND, cfg: &AppConfig) -> u32 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_TOGGLE_DRAWER as usize,
            w!("展开/收起「更多」面板"),
        );
        let _ = AppendMenuW(menu, MF_STRING, CMD_REFRESH as usize, w!("刷新桌面图标"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

        let _ = AppendMenuW(
            menu,
            MF_STRING | if cfg.hide_native_icons { MF_CHECKED } else { MF_UNCHECKED },
            CMD_TOGGLE_HIDE_NATIVE as usize,
            w!("隐藏系统原生桌面图标"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING | if cfg.always_on_top { MF_CHECKED } else { MF_UNCHECKED },
            CMD_TOGGLE_TOP_MOST as usize,
            w!("总是置顶 (Dock模式)"),
        );
        let autostart = crate::desktop::is_autostart_enabled();
        let _ = AppendMenuW(
            menu,
            MF_STRING | if autostart { MF_CHECKED } else { MF_UNCHECKED },
            CMD_TOGGLE_AUTOSTART as usize,
            w!("开机自动启动"),
        );

        if let Ok(sub_count) = CreatePopupMenu() {
            for (val, cmd, label) in [
                (6, CMD_MAX_6, w!("6 个")),
                (8, CMD_MAX_8, w!("8 个")),
                (10, CMD_MAX_10, w!("10 个")),
                (12, CMD_MAX_12, w!("12 个")),
            ] {
                let _ = AppendMenuW(
                    sub_count,
                    MF_STRING | if cfg.max_dock_items == val { MF_CHECKED } else { MF_UNCHECKED },
                    cmd as usize,
                    label,
                );
            }
            let _ = AppendMenuW(menu, MF_POPUP, sub_count.0 as usize, w!("常用栏显示数量"));
        }

        if let Ok(sub_theme) = CreatePopupMenu() {
            let _ = AppendMenuW(
                sub_theme,
                MF_STRING | if cfg.theme == ThemeMode::DarkGlass { MF_CHECKED } else { MF_UNCHECKED },
                CMD_THEME_DARK as usize,
                w!("深色磨砂"),
            );
            let _ = AppendMenuW(
                sub_theme,
                MF_STRING | if cfg.theme == ThemeMode::LightGlass { MF_CHECKED } else { MF_UNCHECKED },
                CMD_THEME_LIGHT as usize,
                w!("浅色磨砂"),
            );
            let _ = AppendMenuW(menu, MF_POPUP, sub_theme.0 as usize, w!("外观主题"));
        }

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_OPEN_CONFIG_DIR as usize,
            w!("打开配置目录"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_EXIT as usize,
            w!("退出 (恢复系统桌面图标)"),
        );

        let cmd = track_menu_at_cursor(hwnd, menu);
        let _ = DestroyMenu(menu);
        cmd
    }
}

pub unsafe fn track_menu_at_cursor(hwnd: HWND, menu: HMENU) -> u32 {
    track_menu_at_cursor_aligned(hwnd, menu, true)
}

pub unsafe fn track_menu_at_cursor_aligned(
    hwnd: HWND,
    menu: HMENU,
    bottom_align: bool,
) -> u32 {
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let v_align = if bottom_align {
        TPM_BOTTOMALIGN
    } else {
        TPM_TOPALIGN
    };
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_LEFTALIGN | v_align | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    );
    cmd.0 as u32
}

/// Generates a crisp 32x32 dark rounded-square icon with macOS-like 3x3 colorful dots.
fn create_dock_tray_icon() -> HICON {
    let size = 32usize;
    let mut pixels = vec![0u8; size * size * 4]; // BGRA premultiplied

    let r_corner = 7.5f32;
    let cx_half = 15.5f32;
    let half_w = 14.5f32;

    // Rounded square dark background with subtle border
    for y in 0..size {
        for x in 0..size {
            let dx = ((x as f32 - cx_half).abs() - (half_w - r_corner)).max(0.0);
            let dy = ((y as f32 - cx_half).abs() - (half_w - r_corner)).max(0.0);
            let dist = (dx * dx + dy * dy).sqrt() - r_corner;
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                let idx = (y * size + x) * 4;
                let border = if dist > -1.3 { 1.0 } else { 0.0 };
                let grad = y as f32 / (size - 1) as f32;
                let base_r = 42.0 - grad * 16.0;
                let base_g = 46.0 - grad * 18.0;
                let base_b = 58.0 - grad * 18.0;
                let (r, g, b) = if border > 0.5 {
                    (base_r + 36.0, base_g + 38.0, base_b + 42.0)
                } else {
                    (base_r, base_g, base_b)
                };
                let a = (cov * 255.0).round() as u8;
                let af = a as f32 / 255.0;
                pixels[idx] = (b.clamp(0.0, 255.0) * af) as u8;
                pixels[idx + 1] = (g.clamp(0.0, 255.0) * af) as u8;
                pixels[idx + 2] = (r.clamp(0.0, 255.0) * af) as u8;
                pixels[idx + 3] = a;
            }
        }
    }

    // 3x3 colorful dots
    let colors: [(f32, f32, f32); 9] = [
        (255.0, 107.0, 107.0),
        (255.0, 184.0, 77.0),
        (92.0, 214.0, 141.0),
        (74.0, 168.0, 255.0),
        (130.0, 120.0, 255.0),
        (255.0, 118.0, 198.0),
        (64.0, 210.0, 215.0),
        (255.0, 152.0, 92.0),
        (180.0, 210.0, 255.0),
    ];
    let dot_r = 2.4f32;
    let centers = [9.5f32, 16.0f32, 22.5f32];
    for row in 0..3 {
        for col in 0..3 {
            let dc_x = centers[col];
            let dc_y = centers[row];
            let (cr, cg, cb) = colors[row * 3 + col];
            for y in 0..size {
                for x in 0..size {
                    let dx = x as f32 - dc_x;
                    let dy = y as f32 - dc_y;
                    let dist = (dx * dx + dy * dy).sqrt() - dot_r;
                    let cov = (0.6 - dist).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        let idx = (y * size + x) * 4;
                        let inv = 1.0 - cov;
                        pixels[idx] = (cb * cov + pixels[idx] as f32 * inv).clamp(0.0, 255.0) as u8;
                        pixels[idx + 1] =
                            (cg * cov + pixels[idx + 1] as f32 * inv).clamp(0.0, 255.0) as u8;
                        pixels[idx + 2] =
                            (cr * cov + pixels[idx + 2] as f32 * inv).clamp(0.0, 255.0) as u8;
                        pixels[idx + 3] = 255;
                    }
                }
            }
        }
    }

    unsafe {
        let hdc = CreateCompatibleDC(None);
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size as i32;
        bmi.bmiHeader.biHeight = -(size as i32);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let color_bm = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .unwrap_or(HBITMAP::default());
        if !color_bm.is_invalid() && !bits.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
        }
        let old = SelectObject(hdc, color_bm);
        let mask_bm = CreateBitmap(size as i32, size as i32, 1, 1, None);
        let info = ICONINFO {
            fIcon: windows::Win32::Foundation::TRUE,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bm,
            hbmColor: color_bm,
        };
        let hicon = CreateIconIndirect(&info).unwrap_or(HICON::default());
        SelectObject(hdc, old);
        let _ = DeleteObject(color_bm);
        let _ = DeleteObject(mask_bm);
        let _ = DeleteDC(hdc);
        hicon
    }
}
