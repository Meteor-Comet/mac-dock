use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::time::Instant;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_F};
use windows::Win32::Graphics::Direct2D::{ID2D1RenderTarget, D2D1_ROUNDED_RECT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetWindow, GetWindowLongPtrW, IsIconic, IsWindowVisible, KillTimer, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, SystemParametersInfoW, CS_HREDRAW, CS_VREDRAW,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, GWLP_HWNDPARENT,
    GWL_EXSTYLE, GW_HWNDPREV, GW_OWNER, HWND_TOP, HWND_TOPMOST, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, SC_MINIMIZE, SPI_GETWORKAREA, SPI_SETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, WINDOWPOS,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WM_CLOSE, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ENDSESSION, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WM_SYSCOMMAND, WM_TIMER, WM_WINDOWPOSCHANGING, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::config::{AppConfig, ThemeMode};
use crate::desktop::{
    find_desktop_listview, launch_item, open_item_location, restore_native_desktop_icons_if_hidden,
    DesktopItem, WM_APP_REFRESH_DESKTOP,
};
use crate::renderer::{
    draw_bitmap_in_rect, draw_glass_panel, draw_more_icon, draw_soft_shadow_rounded_rect,
    draw_tooltip_pill, LayeredCanvas, RenderFactories, ThemePalette,
};
use crate::tray::{show_settings_menu, track_menu_at_cursor, WM_APP_TRAY};
use crate::AppState;

pub const DOCK_CLASS_NAME: windows::core::PCWSTR = w!("MacDesktopDockClass");
pub const WM_APP_TOGGLE_DRAWER: u32 = WM_APP + 3;
pub const WM_APP_SYNC_ZORDER: u32 = WM_APP + 4;
const TIMER_ANIM: usize = 1;
const TIMER_ZORDER_SETTLE: usize = 3;
static DOCK_ALWAYS_ON_TOP: AtomicBool = AtomicBool::new(true);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
static ALLOW_ZORDER_UPDATE: AtomicBool = AtomicBool::new(false);
static DOCK_HWND_RAW: AtomicIsize = AtomicIsize::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopZOrderAction {
    AlreadyInPlace,
    TopOfNormalBand,
    BelowPrev,
}

pub fn choose_desktop_insert_after(
    prev_is_dock: bool,
    prev_is_null_or_topmost: bool,
) -> DesktopZOrderAction {
    if prev_is_dock {
        DesktopZOrderAction::AlreadyInPlace
    } else if prev_is_null_or_topmost {
        DesktopZOrderAction::TopOfNormalBand
    } else {
        DesktopZOrderAction::BelowPrev
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    let raw = DOCK_HWND_RAW.load(Ordering::Relaxed);
    if raw != 0 {
        let _ = PostMessageW(HWND(raw as *mut _), WM_APP_SYNC_ZORDER, WPARAM(0), LPARAM(0));
    }
}

const CMD_ITEM_OPEN: u32 = 2001;
const CMD_ITEM_PIN_TOGGLE: u32 = 2002;
const CMD_ITEM_MOVE_LEFT: u32 = 2003;
const CMD_ITEM_MOVE_RIGHT: u32 = 2004;
const CMD_ITEM_REVEAL: u32 = 2005;

#[derive(Debug, Clone, Copy)]
pub struct DockMetrics {
    pub scale: f32,
    pub base_icon: f32,
    pub max_scale: f32,
    pub slot_pitch: f32,
    pub divider_w: f32,
    pub pad_x: f32,
    pub pad_y: f32,
    pub radius: f32,
    pub headroom_top: f32,
    pub margin_side: f32,
    pub margin_bottom: f32,
    pub bottom_gap: f32,
}

impl DockMetrics {
    pub fn for_dpi(dpi: u32) -> Self {
        let s = (dpi.max(96) as f32 / 96.0).clamp(1.0, 2.5);
        Self {
            scale: s,
            base_icon: 44.0 * s,
            max_scale: 1.40,
            slot_pitch: 56.0 * s,
            divider_w: 16.0 * s,
            pad_x: 12.0 * s,
            pad_y: 8.0 * s,
            radius: 20.0 * s,
            headroom_top: 56.0 * s,
            margin_side: 18.0 * s,
            margin_bottom: 14.0 * s,
            bottom_gap: 8.0 * s,
        }
    }
}

pub struct DockView {
    pub hwnd: HWND,
    pub canvas: LayeredCanvas,
    pub metrics: DockMetrics,
    pub win_x: i32,
    pub win_y: i32,
    pub win_w: i32,
    pub win_h: i32,
    pub pill_rect: D2D_RECT_F,
    pub slot_centers_x: Vec<f32>, // includes N dock items + 1 "More" button at end
    pub scales: Vec<f32>,
    pub target_scales: Vec<f32>,
    pub bounce_index: Option<usize>,
    pub bounce_start: Option<Instant>,
    pub hover_index: Option<usize>,
    pub cursor_x: Option<f32>,
    pub tracking_leave: bool,
    pub anim_running: bool,
    pub context_menu_open: bool,
    pub always_on_top: bool,
    win_event_hooks: [HWINEVENTHOOK; 2],
}

impl Drop for DockView {
    fn drop(&mut self) {
        self.unhook_win_events();
        DOCK_HWND_RAW.store(0, Ordering::SeqCst);
    }
}

impl DockView {
    pub fn new(factories: &RenderFactories, always_on_top: bool) -> windows::core::Result<Self> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(dock_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: DOCK_CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
            let tb_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
            TASKBAR_CREATED_MSG.store(tb_msg, Ordering::SeqCst);

            let mut ex_style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            if always_on_top {
                ex_style |= WS_EX_TOPMOST;
            }
            let hwnd = CreateWindowExW(
                ex_style,
                DOCK_CLASS_NAME,
                w!("Mac Desktop Dock"),
                WS_POPUP,
                0,
                0,
                100,
                100,
                None,
                None,
                hinst,
                None,
            )?;

            let dpi = GetDpiForWindow(hwnd);
            let metrics = DockMetrics::for_dpi(if dpi == 0 { 96 } else { dpi });
            let canvas = LayeredCanvas::new(factories)?;

            DOCK_HWND_RAW.store(hwnd.0 as isize, Ordering::SeqCst);
            let hook_flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            let hook_fg = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event_proc),
                0,
                0,
                hook_flags,
            );
            let hook_min = SetWinEventHook(
                EVENT_SYSTEM_MINIMIZESTART,
                EVENT_SYSTEM_MINIMIZEEND,
                None,
                Some(win_event_proc),
                0,
                0,
                hook_flags,
            );

            let mut view = Self {
                hwnd,
                canvas,
                metrics,
                win_x: 0,
                win_y: 0,
                win_w: 100,
                win_h: 100,
                pill_rect: D2D_RECT_F::default(),
                slot_centers_x: Vec::new(),
                scales: Vec::new(),
                target_scales: Vec::new(),
                bounce_index: None,
                bounce_start: None,
                hover_index: None,
                cursor_x: None,
                tracking_leave: false,
                anim_running: false,
                context_menu_open: false,
                always_on_top,
                win_event_hooks: [hook_fg, hook_min],
            };
            view.apply_window_mode(always_on_top);
            Ok(view)
        }
    }

    pub fn unhook_win_events(&mut self) {
        unsafe {
            for h in &mut self.win_event_hooks {
                if !h.is_invalid() {
                    let _ = UnhookWinEvent(*h);
                    *h = HWINEVENTHOOK::default();
                }
            }
        }
    }

    pub fn apply_window_mode(&mut self, always_on_top: bool) {
        self.always_on_top = always_on_top;
        DOCK_ALWAYS_ON_TOP.store(always_on_top, Ordering::SeqCst);
        unsafe {
            let mut ex_style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
            ALLOW_ZORDER_UPDATE.store(true, Ordering::SeqCst);
            if always_on_top {
                ex_style |= WS_EX_TOPMOST.0;
                let _ = SetWindowLongPtrW(self.hwnd, GWLP_HWNDPARENT, 0);
                let _ = SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex_style as isize);
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            } else {
                ex_style &= !WS_EX_TOPMOST.0;
                let _ = SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex_style as isize);
                if let Some((_, parent)) = find_desktop_listview() {
                    let _ = SetWindowLongPtrW(self.hwnd, GWLP_HWNDPARENT, parent.0 as isize);
                }
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
            ALLOW_ZORDER_UPDATE.store(false, Ordering::SeqCst);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.sync_zorder();
    }

    pub fn sync_zorder(&self) {
        if self.context_menu_open {
            return;
        }
        unsafe {
            if IsIconic(self.hwnd).as_bool() || !IsWindowVisible(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            ALLOW_ZORDER_UPDATE.store(true, Ordering::SeqCst);
            if self.always_on_top {
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            } else if let Some((_, defview_parent)) = find_desktop_listview() {
                if !defview_parent.is_invalid() {
                    let cur_owner = GetWindow(self.hwnd, GW_OWNER).unwrap_or_default();
                    if cur_owner != defview_parent {
                        let _ = SetWindowLongPtrW(
                            self.hwnd,
                            GWLP_HWNDPARENT,
                            defview_parent.0 as isize,
                        );
                    }
                    let prev = GetWindow(defview_parent, GW_HWNDPREV).unwrap_or_default();
                    let prev_is_dock = prev == self.hwnd;
                    let prev_is_null_or_topmost = prev.is_invalid()
                        || (GetWindowLongPtrW(prev, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
                    match choose_desktop_insert_after(prev_is_dock, prev_is_null_or_topmost) {
                        DesktopZOrderAction::AlreadyInPlace => {}
                        DesktopZOrderAction::TopOfNormalBand => {
                            let _ = SetWindowPos(
                                self.hwnd,
                                HWND_TOP,
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                            );
                        }
                        DesktopZOrderAction::BelowPrev => {
                            let _ = SetWindowPos(
                                self.hwnd,
                                prev,
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                            );
                        }
                    }
                }
            }
            ALLOW_ZORDER_UPDATE.store(false, Ordering::SeqCst);
        }
    }

    pub fn get_work_area() -> RECT {
        let mut wa = RECT::default();
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut wa as *mut _ as *mut _),
                windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
        }
        if wa.right <= wa.left || wa.bottom <= wa.top {
            wa = RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            };
        }
        wa
    }

    pub fn relayout(&mut self, dock_count: usize) {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        self.metrics = DockMetrics::for_dpi(if dpi == 0 { 96 } else { dpi });
        let m = self.metrics;

        let total_slots = dock_count + 1;
        let items_width = if dock_count > 0 {
            dock_count as f32 * m.slot_pitch + m.divider_w + m.slot_pitch
        } else {
            m.slot_pitch
        };
        let pill_w = m.pad_x * 2.0 + items_width;
        let pill_h = m.pad_y * 2.0 + m.base_icon;

        let wa = Self::get_work_area();
        let wa_w = (wa.right - wa.left) as f32;
        let win_w = (pill_w + m.margin_side * 2.0).ceil().min(wa_w) as i32;
        let win_h = (m.headroom_top + pill_h + m.margin_bottom).ceil() as i32;
        let win_x = wa.left + ((wa.right - wa.left - win_w) / 2);
        let win_y = wa.bottom - m.bottom_gap.round() as i32 - win_h + m.margin_bottom.round() as i32;

        self.win_x = win_x;
        self.win_y = win_y;
        self.win_w = win_w.max(1);
        self.win_h = win_h.max(1);

        let pill_left = (self.win_w as f32 - pill_w) * 0.5;
        let pill_top = m.headroom_top;
        self.pill_rect = D2D_RECT_F {
            left: pill_left,
            top: pill_top,
            right: pill_left + pill_w,
            bottom: pill_top + pill_h,
        };

        self.slot_centers_x.clear();
        let mut cx = pill_left + m.pad_x + m.slot_pitch * 0.5;
        for _ in 0..dock_count {
            self.slot_centers_x.push(cx);
            cx += m.slot_pitch;
        }
        if dock_count > 0 {
            cx += m.divider_w;
        }
        // "More" button center
        self.slot_centers_x.push(cx);

        if self.scales.len() != total_slots {
            self.scales = vec![1.0; total_slots];
            self.target_scales = vec![1.0; total_slots];
            self.hover_index = None;
            self.bounce_index = None;
            self.bounce_start = None;
        }
    }

    pub fn pill_screen_top(&self) -> i32 {
        self.win_y + self.pill_rect.top.round() as i32
    }

    pub fn pill_screen_center_x(&self) -> i32 {
        self.win_x + ((self.pill_rect.left + self.pill_rect.right) * 0.5).round() as i32
    }

    pub fn update_hover(&mut self, local_x: f32, local_y: f32) -> bool {
        let in_y = local_y >= self.pill_rect.top - 18.0 * self.metrics.scale
            && local_y <= self.pill_rect.bottom + 8.0 * self.metrics.scale;
        let in_x = local_x >= self.pill_rect.left - 8.0 * self.metrics.scale
            && local_x <= self.pill_rect.right + 8.0 * self.metrics.scale;
        if !(in_x && in_y) {
            return self.clear_hover();
        }
        self.cursor_x = Some(local_x);
        let radius = self.metrics.slot_pitch * 2.2;
        self.target_scales = compute_dock_scales(
            self.cursor_x,
            &self.slot_centers_x,
            self.metrics.max_scale,
            radius,
        );
        self.hover_index = hit_test_slot(local_x, &self.slot_centers_x, self.metrics.slot_pitch * 0.52);
        self.start_anim();
        true
    }

    pub fn clear_hover(&mut self) -> bool {
        let changed = self.hover_index.is_some()
            || self.cursor_x.is_some()
            || self.target_scales.iter().any(|&s| (s - 1.0).abs() > 0.001);
        self.cursor_x = None;
        self.hover_index = None;
        self.target_scales.fill(1.0);
        if changed {
            self.start_anim();
        }
        changed
    }

    pub fn trigger_bounce(&mut self, index: usize) {
        if index < self.scales.len() {
            self.bounce_index = Some(index);
            self.bounce_start = Some(Instant::now());
            self.start_anim();
        }
    }

    fn start_anim(&mut self) {
        if !self.anim_running {
            self.anim_running = true;
            unsafe {
                let _ = SetTimer(self.hwnd, TIMER_ANIM, 16, None);
            }
        }
    }

    fn stop_anim(&mut self) {
        if self.anim_running {
            self.anim_running = false;
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(self.hwnd, TIMER_ANIM);
            }
        }
    }

    pub fn step_animation(&mut self) -> bool {
        let mut active = step_scales(&mut self.scales, &self.target_scales, 0.24, 0.002);
        if let Some(start) = self.bounce_start {
            if start.elapsed().as_secs_f32() < 0.34 {
                active = true;
            } else {
                self.bounce_index = None;
                self.bounce_start = None;
            }
        }
        if !active {
            self.stop_anim();
        }
        active
    }

    fn bounce_offset_y(&self, idx: usize) -> f32 {
        if self.bounce_index != Some(idx) {
            return 0.0;
        }
        let Some(start) = self.bounce_start else {
            return 0.0;
        };
        let t = (start.elapsed().as_secs_f32() / 0.34).clamp(0.0, 1.0);
        -(t * std::f32::consts::PI).sin() * 14.0 * self.metrics.scale
    }

    pub fn render(
        &mut self,
        factories: &RenderFactories,
        items: &[DesktopItem],
        dock_indices: &[usize],
        drawer_count: usize,
        cfg: &AppConfig,
    ) {
        let palette = ThemePalette::from_mode(cfg.theme);
        let m = self.metrics;
        let Ok(rt_dc) = self.canvas.begin_frame(factories, self.win_w, self.win_h) else {
            return;
        };
        let rt: ID2D1RenderTarget = windows::core::Interface::cast(&rt_dc).unwrap();

        // Soft elevation shadow + glass pill background
        draw_soft_shadow_rounded_rect(
            &rt,
            self.pill_rect,
            m.radius,
            12.0 * m.scale,
            6.0 * m.scale,
            palette.shadow_rgb,
            0.55,
        );
        draw_glass_panel(&rt, self.pill_rect, m.radius, &palette);

        // Divider between Dock items and "More" button
        let dock_count = dock_indices.len();
        if dock_count > 0 && self.slot_centers_x.len() > dock_count {
            let last_item_right = self.slot_centers_x[dock_count - 1] + m.slot_pitch * 0.5;
            let div_x = last_item_right + m.divider_w * 0.5;
            unsafe {
                if let Ok(div_brush) = rt.CreateSolidColorBrush(&palette.divider, None) {
                    let y0 = self.pill_rect.top + m.pad_y + 4.0 * m.scale;
                    let y1 = self.pill_rect.bottom - m.pad_y - 4.0 * m.scale;
                    rt.DrawLine(
                        windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F { x: div_x, y: y0 },
                        windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F { x: div_x, y: y1 },
                        &div_brush,
                        1.0 * m.scale.min(1.5),
                        None,
                    );
                }
            }
        }

        let baseline_y = self.pill_rect.bottom - m.pad_y;

        // Draw Dock item icons
        for (slot, &item_idx) in dock_indices.iter().enumerate() {
            let Some(item) = items.get(item_idx) else {
                continue;
            };
            let cx = self.slot_centers_x[slot];
            let s = self.scales.get(slot).copied().unwrap_or(1.0);
            let icon_size = m.base_icon * s;
            let lift = (s - 1.0) * 18.0 * m.scale;
            let bounce = self.bounce_offset_y(slot);
            let bottom = baseline_y - lift + bounce;
            let rect = D2D_RECT_F {
                left: cx - icon_size * 0.5,
                top: bottom - icon_size,
                right: cx + icon_size * 0.5,
                bottom,
            };

            if let Some(ref px) = item.icon {
                if let Some(bmp) = self.canvas.get_or_upload_icon(&rt_dc, &item.path_key, px) {
                    draw_bitmap_in_rect(&rt, &bmp, rect, 1.0);
                }
            } else {
                draw_fallback_icon(&rt, rect, &palette);
            }

            // Subtle pinned indicator dot beneath pinned items
            if cfg.is_pinned(&item.path_key) {
                unsafe {
                    if let Ok(dot_b) = rt.CreateSolidColorBrush(&palette.text_secondary, None) {
                        let dr = 2.0 * m.scale;
                        let dot_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: cx - dr,
                                top: self.pill_rect.bottom - m.pad_y * 0.62 - dr,
                                right: cx + dr,
                                bottom: self.pill_rect.bottom - m.pad_y * 0.62 + dr,
                            },
                            radiusX: dr,
                            radiusY: dr,
                        };
                        rt.FillRoundedRectangle(&dot_rr, &dot_b);
                    }
                }
            }
        }

        // Draw "More" button at final slot
        let more_slot = dock_count;
        if let Some(&cx) = self.slot_centers_x.get(more_slot) {
            let s = self.scales.get(more_slot).copied().unwrap_or(1.0);
            let icon_size = m.base_icon * s;
            let lift = (s - 1.0) * 18.0 * m.scale;
            let bottom = baseline_y - lift;
            let rect = D2D_RECT_F {
                left: cx - icon_size * 0.5,
                top: bottom - icon_size,
                right: cx + icon_size * 0.5,
                bottom,
            };
            draw_more_icon(&rt, &factories.dwrite, rect, drawer_count, &palette, m.scale);
        }

        // Draw floating macOS tooltip pill above hovered slot
        if let Some(hi) = self.hover_index {
            if let Some(&cx) = self.slot_centers_x.get(hi) {
                let s = self.scales.get(hi).copied().unwrap_or(1.0);
                let icon_size = m.base_icon * s;
                let lift = (s - 1.0) * 18.0 * m.scale;
                let bounce = self.bounce_offset_y(hi);
                let icon_top = baseline_y - lift + bounce - icon_size;
                let tooltip_bottom = (icon_top - 8.0 * m.scale).max(26.0 * m.scale);
                let label = if hi < dock_count {
                    items
                        .get(dock_indices[hi])
                        .map(|i| i.display_name.clone())
                        .unwrap_or_default()
                } else if drawer_count > 0 {
                    format!("更多 ({})", drawer_count)
                } else {
                    "更多".to_string()
                };
                if !label.is_empty() {
                    let clamped_cx = cx.clamp(64.0 * m.scale, self.win_w as f32 - 64.0 * m.scale);
                    draw_tooltip_pill(
                        &rt,
                        &factories.dwrite,
                        clamped_cx,
                        tooltip_bottom,
                        &label,
                        &palette,
                        m.scale,
                        220.0 * m.scale,
                    );
                }
            }
        }

        let _ = D2D_SIZE_F::default();
        self.canvas
            .end_frame(self.hwnd, self.win_x, self.win_y, self.win_w, self.win_h, 255);
    }

    pub fn ensure_shown(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                self.win_x,
                self.win_y,
                self.win_w,
                self.win_h,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        self.sync_zorder();
    }
}

fn draw_fallback_icon(rt: &ID2D1RenderTarget, rect: D2D_RECT_F, palette: &ThemePalette) {
    let r = (rect.right - rect.left) * 0.22;
    let rr = D2D1_ROUNDED_RECT {
        rect,
        radiusX: r,
        radiusY: r,
    };
    unsafe {
        if let Ok(b) = rt.CreateSolidColorBrush(&palette.hover_tile, None) {
            rt.FillRoundedRectangle(&rr, &b);
        }
        if let Ok(bd) = rt.CreateSolidColorBrush(&palette.glass_border, None) {
            rt.DrawRoundedRectangle(&rr, &bd, 1.0, None);
        }
    }
}

/// Smooth cosine-bell magnification curve for Dock icons.
pub fn compute_dock_scales(
    cursor_x: Option<f32>,
    centers: &[f32],
    max_scale: f32,
    radius: f32,
) -> Vec<f32> {
    let Some(cx) = cursor_x else {
        return vec![1.0; centers.len()];
    };
    let r = radius.max(1.0);
    centers
        .iter()
        .map(|&ix| {
            let d = (cx - ix).abs();
            if d >= r {
                1.0
            } else {
                let u = d / r;
                let bell = 0.5 * (1.0 + (std::f32::consts::PI * u).cos());
                1.0 + (max_scale - 1.0) * bell
            }
        })
        .collect()
}

/// Exponentially interpolates `current` toward `target`. Returns `true` if any delta exceeds `eps`.
pub fn step_scales(current: &mut [f32], target: &[f32], factor: f32, eps: f32) -> bool {
    let mut active = false;
    for (c, &t) in current.iter_mut().zip(target.iter()) {
        let diff = t - *c;
        if diff.abs() > eps {
            *c += diff * factor;
            active = true;
        } else {
            *c = t;
        }
    }
    active
}

pub fn hit_test_slot(local_x: f32, centers: &[f32], half_hit_w: f32) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (i, &cx) in centers.iter().enumerate() {
        let d = (local_x - cx).abs();
        if d <= half_hit_w {
            if best.map_or(true, |(_, bd)| d < bd) {
                best = Some((i, d));
            }
        }
    }
    best.map(|(i, _)| i)
}

fn show_dock_item_menu(hwnd: HWND, is_pinned: bool, pin_pos: Option<usize>, pin_len: usize) -> u32 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        let _ = AppendMenuW(menu, MF_STRING, CMD_ITEM_OPEN as usize, w!("打开"));
        let pin_label = if is_pinned {
            w!("从常用栏取消固定")
        } else {
            w!("固定到常用栏")
        };
        let _ = AppendMenuW(menu, MF_STRING, CMD_ITEM_PIN_TOGGLE as usize, pin_label);

        if let Some(pos) = pin_pos {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let left_flags = MF_STRING | if pos == 0 { MF_GRAYED } else { windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(0) };
            let right_flags = MF_STRING
                | if pos + 1 >= pin_len {
                    MF_GRAYED
                } else {
                    windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(0)
                };
            let _ = AppendMenuW(menu, left_flags, CMD_ITEM_MOVE_LEFT as usize, w!("向左移"));
            let _ = AppendMenuW(menu, right_flags, CMD_ITEM_MOVE_RIGHT as usize, w!("向右移"));
        }

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_ITEM_REVEAL as usize, w!("打开文件所在位置"));
        let cmd = track_menu_at_cursor(hwnd, menu);
        let _ = DestroyMenu(menu);
        cmd
    }
}

pub fn handle_settings_command(state: &mut AppState, cmd: u32) -> bool {
    use crate::tray::*;
    match cmd {
        CMD_TOGGLE_DRAWER => {
            state.toggle_drawer();
            true
        }
        CMD_REFRESH => {
            state.refresh_desktop_items();
            true
        }
        CMD_TOGGLE_HIDE_NATIVE => {
            state.config.hide_native_icons = !state.config.hide_native_icons;
            state.native_ctrl.set_hidden(state.config.hide_native_icons);
            state.config.save();
            true
        }
        CMD_TOGGLE_TOP_MOST => {
            state.config.always_on_top = !state.config.always_on_top;
            state.dock.apply_window_mode(state.config.always_on_top);
            state.config.save();
            true
        }
        CMD_TOGGLE_AUTOSTART => {
            let currently = crate::desktop::is_autostart_enabled();
            let _ = crate::desktop::set_autostart_enabled(!currently);
            true
        }
        CMD_MAX_6 | CMD_MAX_8 | CMD_MAX_10 | CMD_MAX_12 => {
            state.config.max_dock_items = match cmd {
                CMD_MAX_6 => 6,
                CMD_MAX_8 => 8,
                CMD_MAX_10 => 10,
                CMD_MAX_12 => 12,
                _ => 8,
            };
            state.config.save();
            state.repartition_and_render();
            true
        }
        CMD_THEME_DARK => {
            state.config.theme = ThemeMode::DarkGlass;
            state.config.save();
            state.render_all();
            true
        }
        CMD_THEME_LIGHT => {
            state.config.theme = ThemeMode::LightGlass;
            state.config.save();
            state.render_all();
            true
        }
        CMD_OPEN_CONFIG_DIR => {
            let dir = crate::config::config_dir();
            let _ = std::fs::create_dir_all(&dir);
            crate::desktop::open_folder(&dir);
            true
        }
        CMD_EXIT => {
            restore_native_desktop_icons_if_hidden();
            let hwnd = state.dock.hwnd;
            unsafe {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            true
        }
        _ => false,
    }
}

pub unsafe extern "system" fn dock_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            crate::with_app(|state| {
                if state.dock.context_menu_open {
                    return;
                }
                if !state.dock.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if TrackMouseEvent(&mut tme).is_ok() {
                        state.dock.tracking_leave = true;
                    }
                }
                state.dock.update_hover(x, y);
                state.render_dock();
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            crate::with_app(|state| {
                state.dock.tracking_leave = false;
                if state.dock.context_menu_open {
                    return;
                }
                if state.dock.clear_hover() {
                    state.render_dock();
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_ANIM {
                crate::with_app(|state| {
                    state.dock.step_animation();
                    state.render_dock();
                });
            } else if wparam.0 == TIMER_ZORDER_SETTLE {
                let _ = KillTimer(hwnd, TIMER_ZORDER_SETTLE);
                crate::with_app(|state| {
                    if !state.dock.context_menu_open && !state.drawer.context_menu_open {
                        state.dock.sync_zorder();
                    }
                });
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let action = crate::with_app(|state| {
                let slot = hit_test_slot(
                    x,
                    &state.dock.slot_centers_x,
                    state.dock.metrics.slot_pitch * 0.52,
                )?;
                let dock_count = state.dock_indices.len();
                if slot < dock_count {
                    let (path, path_key) = {
                        let item = state.items.get(state.dock_indices[slot])?;
                        (item.path.clone(), item.path_key.clone())
                    };
                    state.dock.trigger_bounce(slot);
                    state.config.record_launch(&path_key);
                    state.config.save();
                    state.repartition_and_render();
                    Some((false, Some(path)))
                } else {
                    Some((true, None))
                }
            })
            .flatten();

            if let Some((is_more, path_opt)) = action {
                if is_more {
                    crate::with_app(|state| {
                        state.toggle_drawer_from_dock_click();
                    });
                } else if let Some(path) = path_opt {
                    launch_item(&path);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let hit_info = crate::with_app(|state| {
                let slot = hit_test_slot(
                    x,
                    &state.dock.slot_centers_x,
                    state.dock.metrics.slot_pitch * 0.52,
                );
                if let Some(s) = slot {
                    if s < state.dock_indices.len() {
                        let item = state.items.get(state.dock_indices[s])?;
                        let is_pinned = state.config.is_pinned(&item.path_key);
                        let pin_pos = state
                            .config
                            .pinned_paths
                            .iter()
                            .position(|p| p == &item.path_key);
                        let pin_len = state.config.pinned_paths.len();
                        state.dock.context_menu_open = true;
                        return Some((
                            Some((item.path.clone(), item.path_key.clone(), is_pinned, pin_pos, pin_len)),
                            None,
                        ));
                    }
                }
                state.dock.context_menu_open = true;
                Some((None, Some(state.config.clone())))
            })
            .flatten();

            if let Some((item_opt, cfg_opt)) = hit_info {
                if let Some((path, key, is_pinned, pin_pos, pin_len)) = item_opt {
                    let cmd = show_dock_item_menu(hwnd, is_pinned, pin_pos, pin_len);
                    crate::with_app(|state| {
                        state.dock.context_menu_open = false;
                        match cmd {
                            CMD_ITEM_PIN_TOGGLE => {
                                if is_pinned {
                                    state.config.unpin_item(&key);
                                } else {
                                    state.config.pin_item(&key);
                                }
                                state.config.save();
                                state.repartition_and_render();
                            }
                            CMD_ITEM_MOVE_LEFT => {
                                if state.config.move_pinned(&key, -1) {
                                    state.config.save();
                                    state.repartition_and_render();
                                }
                            }
                            CMD_ITEM_MOVE_RIGHT => {
                                if state.config.move_pinned(&key, 1) {
                                    state.config.save();
                                    state.repartition_and_render();
                                }
                            }
                            _ => {}
                        }
                    });
                    if cmd == CMD_ITEM_OPEN {
                        launch_item(&path);
                    } else if cmd == CMD_ITEM_REVEAL {
                        open_item_location(&path);
                    }
                } else if let Some(cfg) = cfg_opt {
                    let cmd = show_settings_menu(hwnd, &cfg);
                    crate::with_app(|state| {
                        state.dock.context_menu_open = false;
                        handle_settings_command(state, cmd);
                    });
                }
            }
            LRESULT(0)
        }
        WM_APP_TRAY => {
            let event = lparam.0 as u32;
            match event {
                WM_LBUTTONUP => {
                    crate::with_app(|state| state.toggle_drawer());
                }
                WM_RBUTTONUP => {
                    let cfg_opt = crate::with_app(|state| state.config.clone());
                    if let Some(cfg) = cfg_opt {
                        let cmd = show_settings_menu(hwnd, &cfg);
                        crate::with_app(|state| {
                            handle_settings_command(state, cmd);
                        });
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_REFRESH_DESKTOP => {
            crate::with_app(|state| {
                state.refresh_desktop_items();
            });
            LRESULT(0)
        }
        WM_APP_TOGGLE_DRAWER => {
            crate::with_app(|state| {
                state.toggle_drawer();
            });
            LRESULT(0)
        }
        WM_APP_SYNC_ZORDER => {
            crate::with_app(|state| {
                if !state.dock.context_menu_open && !state.drawer.context_menu_open {
                    state.dock.sync_zorder();
                    let _ = SetTimer(hwnd, TIMER_ZORDER_SETTLE, 80, None);
                }
            });
            LRESULT(0)
        }
        WM_SYSCOMMAND => {
            if (wparam.0 as u32 & 0xFFF0) == SC_MINIMIZE {
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_WINDOWPOSCHANGING => {
            let always_on_top = DOCK_ALWAYS_ON_TOP.load(Ordering::Relaxed);
            if !always_on_top && !ALLOW_ZORDER_UPDATE.load(Ordering::Relaxed) && lparam.0 != 0 {
                let wp = &mut *(lparam.0 as *mut WINDOWPOS);
                wp.flags |= SWP_NOZORDER;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            crate::with_app(|state| {
                state.relayout_and_render_all();
            });
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if wparam.0 == SPI_SETWORKAREA.0 as usize {
                crate::with_app(|state| {
                    state.relayout_and_render_all();
                });
            }
            LRESULT(0)
        }
        WM_ENDSESSION => {
            restore_native_desktop_icons_if_hidden();
            LRESULT(0)
        }
        WM_CLOSE => {
            restore_native_desktop_icons_if_hidden();
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_ZORDER_SETTLE);
            restore_native_desktop_icons_if_hidden();
            crate::with_app(|state| {
                state.dock.stop_anim();
                state.dock.unhook_win_events();
                state.drawer.hide_immediate();
                state.tray = None;
            });
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => {
            let tb_msg = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
            if tb_msg != 0 && msg == tb_msg {
                crate::with_app(|state| {
                    if let Some(tray) = state.tray.as_mut() {
                        tray.ensure_added();
                    }
                    if state.config.hide_native_icons {
                        state.native_ctrl.set_hidden(true);
                    }
                    state.relayout_and_render_all();
                });
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compute_dock_scales_parabolic_peak_and_falloff() {
        let centers = [100.0, 156.0, 212.0, 268.0, 324.0];
        let scales = compute_dock_scales(Some(212.0), &centers, 1.4, 120.0);
        assert!((scales[2] - 1.4).abs() < 1e-4);
        assert!(scales[1] > 1.0 && scales[1] < 1.4);
        assert!((scales[1] - scales[3]).abs() < 1e-4);
        assert!(scales[0] > 1.0 && scales[0] < scales[1]);
        assert!((scales[0] - scales[4]).abs() < 1e-4);

        let far = compute_dock_scales(Some(1000.0), &centers, 1.4, 120.0);
        assert!(far.iter().all(|&s| (s - 1.0).abs() < 1e-6));

        let none = compute_dock_scales(None, &centers, 1.4, 120.0);
        assert!(none.iter().all(|&s| (s - 1.0).abs() < 1e-6));
    }

    #[test]
    fn test_step_scales_converges_to_idle() {
        let mut cur = vec![1.0, 1.0];
        let target = vec![1.4, 1.0];
        let mut steps = 0;
        while step_scales(&mut cur, &target, 0.24, 0.002) {
            steps += 1;
            assert!(steps < 100);
        }
        assert_eq!(cur, target);
    }

    #[test]
    fn test_hit_test_slot() {
        let centers = [50.0, 106.0, 162.0];
        assert_eq!(hit_test_slot(52.0, &centers, 28.0), Some(0));
        assert_eq!(hit_test_slot(100.0, &centers, 28.0), Some(1));
        assert_eq!(hit_test_slot(180.0, &centers, 28.0), Some(2));
        assert_eq!(hit_test_slot(220.0, &centers, 28.0), None);
    }

    #[test]
    fn test_choose_desktop_insert_after() {
        assert_eq!(
            choose_desktop_insert_after(true, false),
            DesktopZOrderAction::AlreadyInPlace
        );
        assert_eq!(
            choose_desktop_insert_after(true, true),
            DesktopZOrderAction::AlreadyInPlace
        );
        assert_eq!(
            choose_desktop_insert_after(false, true),
            DesktopZOrderAction::TopOfNormalBand
        );
        assert_eq!(
            choose_desktop_insert_after(false, false),
            DesktopZOrderAction::BelowPrev
        );
    }
}

#[allow(dead_code)]
fn _unused_pcwstr(_: PCWSTR) {}
#[allow(dead_code)]
fn _unused_point(_: POINT) {}
