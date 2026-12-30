use std::time::Instant;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{ID2D1RenderTarget, D2D1_ROUNDED_RECT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, KillTimer,
    RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, CS_HREDRAW,
    CS_VREDRAW, HWND_TOPMOST, MF_SEPARATOR, MF_STRING, SWP_SHOWWINDOW, SW_HIDE,
    WA_INACTIVE, WM_ACTIVATE, WM_CHAR, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};

use crate::config::AppConfig;
use crate::desktop::{launch_item, open_item_location, DesktopItem, ItemCategory};
use crate::dock::DockView;
use crate::renderer::{
    draw_bitmap_in_rect, draw_glass_panel, draw_soft_shadow_rounded_rect, draw_text_centered,
    draw_text_single_line, draw_text_wrapped_ellipsis, rgba, LayeredCanvas, RenderFactories,
    ThemePalette, WEIGHT_MEDIUM, WEIGHT_NORMAL, WEIGHT_SEMIBOLD,
};
use crate::tray::track_menu_at_cursor_aligned;

pub const DRAWER_CLASS_NAME: windows::core::PCWSTR = w!("MacDesktopDrawerClass");
const TIMER_DRAWER_ANIM: usize = 2;

const CMD_DRAWER_OPEN: u32 = 3001;
const CMD_DRAWER_PIN: u32 = 3002;
const CMD_DRAWER_REVEAL: u32 = 3003;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawerFilter {
    All,
    App,
    Folder,
    File,
}

impl DrawerFilter {
    pub fn label(self) -> &'static str {
        match self {
            DrawerFilter::All => "全部",
            DrawerFilter::App => "应用",
            DrawerFilter::Folder => "文件夹",
            DrawerFilter::File => "文件",
        }
    }

    pub fn all() -> [DrawerFilter; 4] {
        [
            DrawerFilter::All,
            DrawerFilter::App,
            DrawerFilter::Folder,
            DrawerFilter::File,
        ]
    }
}

pub struct DrawerMetrics {
    pub scale: f32,
    pub cols: usize,
    pub max_visible_rows: usize,
    pub cell_w: f32,
    pub cell_h: f32,
    pub icon_size: f32,
    pub pad_x: f32,
    pub pad_top: f32,
    pub pad_bottom: f32,
    pub header_h: f32,
    pub margin: f32,
    pub radius: f32,
}

impl DrawerMetrics {
    pub fn from_scale(s: f32) -> Self {
        Self {
            scale: s,
            cols: 6,
            max_visible_rows: 4,
            cell_w: 96.0 * s,
            cell_h: 96.0 * s,
            icon_size: 44.0 * s,
            pad_x: 18.0 * s,
            pad_top: 14.0 * s,
            pad_bottom: 14.0 * s,
            header_h: 46.0 * s,
            margin: 18.0 * s,
            radius: 20.0 * s,
        }
    }
}

pub struct DrawerView {
    pub hwnd: HWND,
    pub canvas: LayeredCanvas,
    pub visible: bool,
    pub is_closing: bool,
    pub anim_progress: f32, // 0.0 hidden -> 1.0 shown
    pub anim_start: Option<Instant>,
    pub anim_running: bool,
    pub last_hide_time: Option<Instant>,
    pub context_menu_open: bool,

    pub search_query: String,
    pub filter: DrawerFilter,
    pub scroll_offset: f32,
    pub hover_item_idx: Option<usize>, // index in filtered_indices
    pub hover_tab: Option<DrawerFilter>,
    pub hover_clear: bool,
    pub tracking_leave: bool,

    pub dragging_scrollbar: bool,
    pub drag_start_y: f32,
    pub drag_start_scroll: f32,

    pub filtered_indices: Vec<usize>, // indices into AppState.items
    pub win_x: i32,
    pub win_y: i32,
    pub win_w: i32,
    pub win_h: i32,
    pub panel_rect: D2D_RECT_F,
    pub grid_rect: D2D_RECT_F,
    pub search_rect: D2D_RECT_F,
    pub clear_rect: D2D_RECT_F,
    pub tab_rects: [(DrawerFilter, D2D_RECT_F); 4],
    pub scrollbar_track: D2D_RECT_F,
    pub scrollbar_thumb: D2D_RECT_F,
    pub metrics: DrawerMetrics,
}

impl DrawerView {
    pub fn new(factories: &RenderFactories, scale: f32) -> windows::core::Result<Self> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(drawer_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: DRAWER_CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                DRAWER_CLASS_NAME,
                w!("更多桌面图标"),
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

            let canvas = LayeredCanvas::new(factories)?;
            Ok(Self {
                hwnd,
                canvas,
                visible: false,
                is_closing: false,
                anim_progress: 0.0,
                anim_start: None,
                anim_running: false,
                last_hide_time: None,
                context_menu_open: false,
                search_query: String::new(),
                filter: DrawerFilter::All,
                scroll_offset: 0.0,
                hover_item_idx: None,
                hover_tab: None,
                hover_clear: false,
                tracking_leave: false,
                dragging_scrollbar: false,
                drag_start_y: 0.0,
                drag_start_scroll: 0.0,
                filtered_indices: Vec::new(),
                win_x: 0,
                win_y: 0,
                win_w: 100,
                win_h: 100,
                panel_rect: D2D_RECT_F::default(),
                grid_rect: D2D_RECT_F::default(),
                search_rect: D2D_RECT_F::default(),
                clear_rect: D2D_RECT_F::default(),
                tab_rects: [
                    (DrawerFilter::All, D2D_RECT_F::default()),
                    (DrawerFilter::App, D2D_RECT_F::default()),
                    (DrawerFilter::Folder, D2D_RECT_F::default()),
                    (DrawerFilter::File, D2D_RECT_F::default()),
                ],
                scrollbar_track: D2D_RECT_F::default(),
                scrollbar_thumb: D2D_RECT_F::default(),
                metrics: DrawerMetrics::from_scale(scale),
            })
        }
    }

    pub fn update_filtered(&mut self, items: &[DesktopItem], drawer_indices: &[usize]) {
        self.filtered_indices =
            filter_drawer_indices(items, drawer_indices, &self.search_query, self.filter);
        self.clamp_scroll();
    }

    pub fn total_rows(&self) -> usize {
        if self.filtered_indices.is_empty() {
            0
        } else {
            (self.filtered_indices.len() + self.metrics.cols - 1) / self.metrics.cols
        }
    }

    pub fn max_scroll(&self) -> f32 {
        let rows = self.total_rows();
        let grid_h = self.grid_rect.bottom - self.grid_rect.top;
        let content_h = rows as f32 * self.metrics.cell_h;
        (content_h - grid_h).max(0.0)
    }

    pub fn clamp_scroll(&mut self) {
        let grid_h = self.grid_rect.bottom - self.grid_rect.top;
        self.scroll_offset =
            clamp_scroll_offset(self.scroll_offset, self.total_rows(), grid_h, self.metrics.cell_h);
    }

    pub fn relayout(&mut self, dock: &DockView) {
        let s = dock.metrics.scale;
        self.metrics = DrawerMetrics::from_scale(s);
        let m = &self.metrics;

        let wa = DockView::get_work_area();
        let wa_w = (wa.right - wa.left) as f32;
        let wa_h = (wa.bottom - wa.top) as f32;

        let panel_w = (m.pad_x * 2.0 + m.cols as f32 * m.cell_w + 10.0 * s).min(wa_w - 24.0 * s);
        let gap = 12.0 * s;
        let avail_h = (dock.pill_screen_top() as f32 - gap - wa.top as f32 - 12.0 * s).max(200.0 * s);
        let rows_wanted = self.total_rows().clamp(2, m.max_visible_rows);
        let grid_h = (rows_wanted as f32 * m.cell_h).min((avail_h - m.pad_top - m.header_h - m.pad_bottom).max(m.cell_h));
        let panel_h = (m.pad_top + m.header_h + grid_h + m.pad_bottom).min(wa_h - 40.0 * s);

        let win_w = (panel_w + m.margin * 2.0).ceil() as i32;
        let win_h = (panel_h + m.margin * 2.0).ceil() as i32;
        let center_x = dock.pill_screen_center_x();
        let mut win_x = center_x - win_w / 2;
        win_x = win_x.clamp(wa.left + 4, (wa.right - win_w - 4).max(wa.left + 4));
        let panel_bottom_y = dock.pill_screen_top() - gap.round() as i32;
        let mut win_y = panel_bottom_y - (m.margin + panel_h).round() as i32;
        win_y = win_y.clamp(wa.top + 4, (wa.bottom - win_h - 4).max(wa.top + 4));

        self.win_x = win_x;
        self.win_y = win_y;
        self.win_w = win_w.max(1);
        self.win_h = win_h.max(1);

        self.panel_rect = D2D_RECT_F {
            left: m.margin,
            top: m.margin,
            right: m.margin + panel_w,
            bottom: m.margin + panel_h,
        };

        // Header layout: search box on left, 4 filter pills on right
        let header_top = self.panel_rect.top + m.pad_top;
        let bar_h = 32.0 * s;
        let tabs_total_w = (50.0 + 50.0 + 62.0 + 50.0) * s + 3.0 * 6.0 * s;
        let search_w = (panel_w - m.pad_x * 2.0 - tabs_total_w - 14.0 * s).max(120.0 * s);
        self.search_rect = D2D_RECT_F {
            left: self.panel_rect.left + m.pad_x,
            top: header_top,
            right: self.panel_rect.left + m.pad_x + search_w,
            bottom: header_top + bar_h,
        };
        let clear_sz = 22.0 * s;
        self.clear_rect = D2D_RECT_F {
            left: self.search_rect.right - clear_sz - 6.0 * s,
            top: header_top + (bar_h - clear_sz) * 0.5,
            right: self.search_rect.right - 6.0 * s,
            bottom: header_top + (bar_h + clear_sz) * 0.5,
        };

        let mut tx = self.panel_rect.right - m.pad_x - tabs_total_w;
        let tab_widths = [50.0 * s, 50.0 * s, 62.0 * s, 50.0 * s];
        for (i, filter) in DrawerFilter::all().into_iter().enumerate() {
            let tw = tab_widths[i];
            self.tab_rects[i] = (
                filter,
                D2D_RECT_F {
                    left: tx,
                    top: header_top + 2.0 * s,
                    right: tx + tw,
                    bottom: header_top + bar_h - 2.0 * s,
                },
            );
            tx += tw + 6.0 * s;
        }

        self.grid_rect = D2D_RECT_F {
            left: self.panel_rect.left + m.pad_x,
            top: self.panel_rect.top + m.pad_top + m.header_h,
            right: self.panel_rect.right - m.pad_x - 8.0 * s,
            bottom: self.panel_rect.bottom - m.pad_bottom,
        };

        self.scrollbar_track = D2D_RECT_F {
            left: self.panel_rect.right - 13.0 * s,
            top: self.grid_rect.top + 4.0 * s,
            right: self.panel_rect.right - 7.0 * s,
            bottom: self.grid_rect.bottom - 4.0 * s,
        };

        self.clamp_scroll();
        self.update_scrollbar_thumb();
    }

    fn update_scrollbar_thumb(&mut self) {
        let track_h = (self.scrollbar_track.bottom - self.scrollbar_track.top).max(1.0);
        let content_h = (self.total_rows() as f32 * self.metrics.cell_h).max(1.0);
        let view_h = (self.grid_rect.bottom - self.grid_rect.top).max(1.0);
        if content_h <= view_h {
            self.scrollbar_thumb = D2D_RECT_F::default();
            return;
        }
        let thumb_h = (track_h * (view_h / content_h)).max(28.0 * self.metrics.scale);
        let max_s = (content_h - view_h).max(1.0);
        let ratio = (self.scroll_offset / max_s).clamp(0.0, 1.0);
        let top = self.scrollbar_track.top + (track_h - thumb_h) * ratio;
        self.scrollbar_thumb = D2D_RECT_F {
            left: self.scrollbar_track.left,
            top,
            right: self.scrollbar_track.right,
            bottom: top + thumb_h,
        };
    }

    pub fn open(&mut self, dock: &DockView, items: &[DesktopItem], drawer_indices: &[usize]) {
        self.search_query.clear();
        self.filter = DrawerFilter::All;
        self.scroll_offset = 0.0;
        self.hover_item_idx = None;
        self.hover_tab = None;
        self.hover_clear = false;
        self.update_filtered(items, drawer_indices);
        self.relayout(dock);
        self.visible = true;
        self.is_closing = false;
        self.anim_start = Some(Instant::now());
        self.anim_progress = 0.02;
        self.start_anim();
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                self.win_x,
                self.win_y,
                self.win_w,
                self.win_h,
                SWP_SHOWWINDOW,
            );
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    pub fn start_close(&mut self) {
        if !self.visible {
            return;
        }
        self.last_hide_time = Some(Instant::now());
        self.hide_immediate();
    }

    pub fn hide_immediate(&mut self) {
        self.stop_anim();
        self.visible = false;
        self.is_closing = false;
        self.anim_progress = 0.0;
        self.dragging_scrollbar = false;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.canvas.release_surface();
    }

    fn start_anim(&mut self) {
        if !self.anim_running {
            self.anim_running = true;
            unsafe {
                let _ = SetTimer(self.hwnd, TIMER_DRAWER_ANIM, 16, None);
            }
        }
    }

    fn stop_anim(&mut self) {
        if self.anim_running {
            self.anim_running = false;
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_DRAWER_ANIM);
            }
        }
    }

    pub fn step_animation(&mut self) -> bool {
        let Some(start) = self.anim_start else {
            self.stop_anim();
            return false;
        };
        let dur = 0.14;
        let t = (start.elapsed().as_secs_f32() / dur).clamp(0.0, 1.0);
        // Smooth ease-out cubic
        let eased = 1.0 - (1.0 - t).powi(3);
        self.anim_progress = eased;
        if t >= 1.0 {
            self.anim_progress = 1.0;
            self.anim_start = None;
            self.stop_anim();
            return false;
        }
        true
    }

    fn cell_rect(&self, filtered_pos: usize) -> D2D_RECT_F {
        let col = filtered_pos % self.metrics.cols;
        let row = filtered_pos / self.metrics.cols;
        let left = self.grid_rect.left + col as f32 * self.metrics.cell_w;
        let top = self.grid_rect.top + row as f32 * self.metrics.cell_h - self.scroll_offset;
        D2D_RECT_F {
            left,
            top,
            right: left + self.metrics.cell_w,
            bottom: top + self.metrics.cell_h,
        }
    }

    pub fn hit_test_item(&self, x: f32, y: f32) -> Option<usize> {
        if !point_in_rect(x, y, self.grid_rect) {
            return None;
        }
        let col = ((x - self.grid_rect.left) / self.metrics.cell_w).floor() as isize;
        let row = ((y - self.grid_rect.top + self.scroll_offset) / self.metrics.cell_h).floor()
            as isize;
        if col < 0 || col >= self.metrics.cols as isize || row < 0 {
            return None;
        }
        let pos = row as usize * self.metrics.cols + col as usize;
        if pos < self.filtered_indices.len() {
            Some(pos)
        } else {
            None
        }
    }

    pub fn render(&mut self, factories: &RenderFactories, items: &[DesktopItem], cfg: &AppConfig) {
        if !self.visible {
            return;
        }
        self.update_scrollbar_thumb();
        let palette = ThemePalette::from_mode(cfg.theme);
        let s = self.metrics.scale;

        let slide_y = ((1.0 - self.anim_progress) * 14.0 * s).round() as i32;
        let global_alpha = (self.anim_progress * 255.0).round().clamp(1.0, 255.0) as u8;

        let Ok(rt_dc) = self.canvas.begin_frame(factories, self.win_w, self.win_h) else {
            return;
        };
        let rt: ID2D1RenderTarget = windows::core::Interface::cast(&rt_dc).unwrap();

        draw_soft_shadow_rounded_rect(
            &rt,
            self.panel_rect,
            self.metrics.radius,
            13.0 * s,
            5.0 * s,
            palette.shadow_rgb,
            0.55,
        );
        draw_glass_panel(&rt, self.panel_rect, self.metrics.radius, &palette);

        // Search box
        let s_radius = (self.search_rect.bottom - self.search_rect.top) * 0.5;
        let s_rr = D2D1_ROUNDED_RECT {
            rect: self.search_rect,
            radiusX: s_radius,
            radiusY: s_radius,
        };
        unsafe {
            if let Ok(b) = rt.CreateSolidColorBrush(&palette.search_bg, None) {
                rt.FillRoundedRectangle(&s_rr, &b);
            }
            if let Ok(bd) = rt.CreateSolidColorBrush(&palette.search_border, None) {
                rt.DrawRoundedRectangle(&s_rr, &bd, 1.0, None);
            }
        }
        let text_rect = D2D_RECT_F {
            left: self.search_rect.left + 14.0 * s,
            top: self.search_rect.top,
            right: if self.search_query.is_empty() {
                self.search_rect.right - 12.0 * s
            } else {
                self.clear_rect.left - 4.0 * s
            },
            bottom: self.search_rect.bottom,
        };
        if self.search_query.is_empty() {
            draw_text_single_line(
                &rt,
                &factories.dwrite,
                "搜索桌面图标…",
                text_rect,
                12.5 * s,
                WEIGHT_NORMAL,
                palette.text_secondary,
                false,
            );
        } else {
            let display = format!("{}|", self.search_query);
            draw_text_single_line(
                &rt,
                &factories.dwrite,
                &display,
                text_rect,
                12.5 * s,
                WEIGHT_NORMAL,
                palette.text_primary,
                false,
            );
            // Clear × button
            if self.hover_clear {
                let cr = D2D1_ROUNDED_RECT {
                    rect: self.clear_rect,
                    radiusX: 11.0 * s,
                    radiusY: 11.0 * s,
                };
                unsafe {
                    if let Ok(b) = rt.CreateSolidColorBrush(&palette.hover_tile, None) {
                        rt.FillRoundedRectangle(&cr, &b);
                    }
                }
            }
            draw_text_centered(
                &rt,
                &factories.dwrite,
                "×",
                self.clear_rect,
                14.0 * s,
                WEIGHT_MEDIUM,
                palette.text_secondary,
            );
        }

        // Category filter pills
        for (filter, rect) in self.tab_rects {
            let active = self.filter == filter;
            let hovered = self.hover_tab == Some(filter);
            let bg_color = if active {
                palette.active_pill
            } else if hovered {
                palette.hover_tile
            } else {
                palette.inactive_pill
            };
            let pr = (rect.bottom - rect.top) * 0.5;
            let rr = D2D1_ROUNDED_RECT {
                rect,
                radiusX: pr,
                radiusY: pr,
            };
            unsafe {
                if let Ok(b) = rt.CreateSolidColorBrush(&bg_color, None) {
                    rt.FillRoundedRectangle(&rr, &b);
                }
            }
            draw_text_centered(
                &rt,
                &factories.dwrite,
                filter.label(),
                rect,
                11.5 * s,
                if active { WEIGHT_SEMIBOLD } else { WEIGHT_NORMAL },
                if active {
                    palette.text_on_accent
                } else {
                    palette.text_secondary
                },
            );
        }

        // Subtle divider line beneath header
        unsafe {
            if let Ok(b) = rt.CreateSolidColorBrush(&palette.divider, None) {
                let y = self.grid_rect.top - 5.0 * s;
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: self.panel_rect.left + self.metrics.pad_x,
                        y,
                    },
                    D2D_POINT_2F {
                        x: self.panel_rect.right - self.metrics.pad_x,
                        y,
                    },
                    &b,
                    1.0,
                    None,
                );
            }
        }

        // Clipped scrollable icon grid
        unsafe {
            rt.PushAxisAlignedClip(
                &self.grid_rect,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }

        if self.filtered_indices.is_empty() {
            draw_text_centered(
                &rt,
                &factories.dwrite,
                "没有匹配的桌面图标",
                self.grid_rect,
                13.0 * s,
                WEIGHT_NORMAL,
                palette.text_secondary,
            );
        } else {
            for (pos, &item_idx) in self.filtered_indices.iter().enumerate() {
                let rect = self.cell_rect(pos);
                if rect.bottom < self.grid_rect.top || rect.top > self.grid_rect.bottom {
                    continue;
                }
                let Some(item) = items.get(item_idx) else {
                    continue;
                };

                if self.hover_item_idx == Some(pos) {
                    let hpad = 4.0 * s;
                    let hrect = D2D_RECT_F {
                        left: rect.left + hpad,
                        top: rect.top + hpad,
                        right: rect.right - hpad,
                        bottom: rect.bottom - hpad,
                    };
                    let hrr = D2D1_ROUNDED_RECT {
                        rect: hrect,
                        radiusX: 12.0 * s,
                        radiusY: 12.0 * s,
                    };
                    unsafe {
                        if let Ok(b) = rt.CreateSolidColorBrush(&palette.hover_tile, None) {
                            rt.FillRoundedRectangle(&hrr, &b);
                        }
                    }
                }

                let icon_left = (rect.left + rect.right - self.metrics.icon_size) * 0.5;
                let icon_top = rect.top + 10.0 * s;
                let icon_rect = D2D_RECT_F {
                    left: icon_left,
                    top: icon_top,
                    right: icon_left + self.metrics.icon_size,
                    bottom: icon_top + self.metrics.icon_size,
                };
                if let Some(ref px) = item.icon {
                    if let Some(bmp) = self.canvas.get_or_upload_icon(&rt_dc, &item.path_key, px) {
                        draw_bitmap_in_rect(&rt, &bmp, icon_rect, 1.0);
                    }
                } else {
                    unsafe {
                        if let Ok(b) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.14), None) {
                            let rr = D2D1_ROUNDED_RECT {
                                rect: icon_rect,
                                radiusX: 10.0 * s,
                                radiusY: 10.0 * s,
                            };
                            rt.FillRoundedRectangle(&rr, &b);
                        }
                    }
                }

                let label_rect = D2D_RECT_F {
                    left: rect.left + 4.0 * s,
                    top: icon_rect.bottom + 5.0 * s,
                    right: rect.right - 4.0 * s,
                    bottom: rect.bottom - 4.0 * s,
                };
                draw_text_wrapped_ellipsis(
                    &rt,
                    &factories.dwrite,
                    &item.display_name,
                    label_rect,
                    11.0 * s,
                    WEIGHT_NORMAL,
                    palette.text_primary,
                );
            }
        }

        unsafe {
            rt.PopAxisAlignedClip();
        }

        // Translucent overlay scrollbar
        if self.scrollbar_thumb.bottom > self.scrollbar_thumb.top {
            let tr = (self.scrollbar_track.right - self.scrollbar_track.left) * 0.5;
            let track_rr = D2D1_ROUNDED_RECT {
                rect: self.scrollbar_track,
                radiusX: tr,
                radiusY: tr,
            };
            let thumb_rr = D2D1_ROUNDED_RECT {
                rect: self.scrollbar_thumb,
                radiusX: tr,
                radiusY: tr,
            };
            unsafe {
                if let Ok(tb) = rt.CreateSolidColorBrush(&palette.scrollbar_track, None) {
                    rt.FillRoundedRectangle(&track_rr, &tb);
                }
                if let Ok(b) = rt.CreateSolidColorBrush(&palette.scrollbar_thumb, None) {
                    rt.FillRoundedRectangle(&thumb_rr, &b);
                }
            }
        }

        self.canvas.end_frame(
            self.hwnd,
            self.win_x,
            self.win_y + slide_y,
            self.win_w,
            self.win_h,
            global_alpha,
        );
    }
}

pub fn filter_drawer_indices(
    items: &[DesktopItem],
    drawer_indices: &[usize],
    query: &str,
    filter: DrawerFilter,
) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    drawer_indices
        .iter()
        .copied()
        .filter(|&idx| {
            let Some(item) = items.get(idx) else {
                return false;
            };
            let cat_ok = match filter {
                DrawerFilter::All => true,
                DrawerFilter::App => item.category == ItemCategory::App,
                DrawerFilter::Folder => item.category == ItemCategory::Folder,
                DrawerFilter::File => item.category == ItemCategory::File,
            };
            if !cat_ok {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            item.display_name.to_lowercase().contains(&q)
        })
        .collect()
}

pub fn clamp_scroll_offset(
    offset: f32,
    total_rows: usize,
    visible_height: f32,
    cell_h: f32,
) -> f32 {
    let content_h = total_rows as f32 * cell_h;
    let max_s = (content_h - visible_height).max(0.0);
    offset.clamp(0.0, max_s)
}

fn point_in_rect(x: f32, y: f32, r: D2D_RECT_F) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

fn show_drawer_item_menu(hwnd: HWND) -> u32 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        let _ = AppendMenuW(menu, MF_STRING, CMD_DRAWER_OPEN as usize, w!("打开"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_DRAWER_PIN as usize, w!("固定到下方常用栏"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_DRAWER_REVEAL as usize, w!("打开文件所在位置"));
        let cmd = track_menu_at_cursor_aligned(hwnd, menu, false);
        let _ = DestroyMenu(menu);
        cmd
    }
}

pub unsafe extern "system" fn drawer_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER => {
            if wparam.0 == TIMER_DRAWER_ANIM {
                crate::with_app(|state| {
                    state.drawer.step_animation();
                    state.render_drawer();
                });
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            crate::with_app(|state| {
                if state.drawer.context_menu_open {
                    return;
                }
                if !state.drawer.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if TrackMouseEvent(&mut tme).is_ok() {
                        state.drawer.tracking_leave = true;
                    }
                }

                if state.drawer.dragging_scrollbar {
                    let track_h = (state.drawer.scrollbar_track.bottom
                        - state.drawer.scrollbar_track.top)
                        .max(1.0);
                    let thumb_h = (state.drawer.scrollbar_thumb.bottom
                        - state.drawer.scrollbar_thumb.top)
                        .max(1.0);
                    let movable = (track_h - thumb_h).max(1.0);
                    let dy = y - state.drawer.drag_start_y;
                    let max_s = state.drawer.max_scroll();
                    state.drawer.scroll_offset =
                        (state.drawer.drag_start_scroll + (dy / movable) * max_s).clamp(0.0, max_s);
                    state.render_drawer();
                    return;
                }

                let prev_item = state.drawer.hover_item_idx;
                let prev_tab = state.drawer.hover_tab;
                let prev_clear = state.drawer.hover_clear;

                state.drawer.hover_item_idx = state.drawer.hit_test_item(x, y);
                state.drawer.hover_tab = state
                    .drawer
                    .tab_rects
                    .iter()
                    .find(|(_, r)| point_in_rect(x, y, *r))
                    .map(|(f, _)| *f);
                state.drawer.hover_clear = !state.drawer.search_query.is_empty()
                    && point_in_rect(x, y, state.drawer.clear_rect);

                if state.drawer.hover_item_idx != prev_item
                    || state.drawer.hover_tab != prev_tab
                    || state.drawer.hover_clear != prev_clear
                {
                    state.render_drawer();
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            crate::with_app(|state| {
                state.drawer.tracking_leave = false;
                if state.drawer.context_menu_open {
                    return;
                }
                if state.drawer.hover_item_idx.is_some()
                    || state.drawer.hover_tab.is_some()
                    || state.drawer.hover_clear
                {
                    state.drawer.hover_item_idx = None;
                    state.drawer.hover_tab = None;
                    state.drawer.hover_clear = false;
                    state.render_drawer();
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            crate::with_app(|state| {
                if state.drawer.scrollbar_thumb.bottom > state.drawer.scrollbar_thumb.top
                    && point_in_rect(x, y, state.drawer.scrollbar_thumb)
                {
                    state.drawer.dragging_scrollbar = true;
                    state.drawer.drag_start_y = y;
                    state.drawer.drag_start_scroll = state.drawer.scroll_offset;
                    let _ = SetCapture(hwnd);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let launch_path = crate::with_app(|state| {
                if state.drawer.dragging_scrollbar {
                    state.drawer.dragging_scrollbar = false;
                    let _ = ReleaseCapture();
                    return None;
                }

                // Clear search button
                if !state.drawer.search_query.is_empty()
                    && point_in_rect(x, y, state.drawer.clear_rect)
                {
                    state.drawer.search_query.clear();
                    state.drawer.scroll_offset = 0.0;
                    state
                        .drawer
                        .update_filtered(&state.items, &state.drawer_indices);
                    state.render_drawer();
                    return None;
                }

                // Category filter tabs
                if let Some((filter, _)) = state
                    .drawer
                    .tab_rects
                    .iter()
                    .find(|(_, r)| point_in_rect(x, y, *r))
                    .copied()
                {
                    if state.drawer.filter != filter {
                        state.drawer.filter = filter;
                        state.drawer.scroll_offset = 0.0;
                        state
                            .drawer
                            .update_filtered(&state.items, &state.drawer_indices);
                        state.render_drawer();
                    }
                    return None;
                }

                // Launch clicked item
                if let Some(pos) = state.drawer.hit_test_item(x, y) {
                    if let Some(&item_idx) = state.drawer.filtered_indices.get(pos) {
                        let pair = state
                            .items
                            .get(item_idx)
                            .map(|i| (i.path.clone(), i.path_key.clone()));
                        if let Some((path, path_key)) = pair {
                            state.config.record_launch(&path_key);
                            state.config.save();
                            state.drawer.start_close();
                            state.repartition_and_render();
                            return Some(path);
                        }
                    }
                }
                None
            })
            .flatten();

            if let Some(path) = launch_path {
                launch_item(&path);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let item_info = crate::with_app(|state| {
                let pos = state.drawer.hit_test_item(x, y)?;
                let item_idx = *state.drawer.filtered_indices.get(pos)?;
                let item = state.items.get(item_idx)?;
                state.drawer.context_menu_open = true;
                Some((item.path.clone(), item.path_key.clone()))
            })
            .flatten();

            if let Some((path, key)) = item_info {
                let cmd = show_drawer_item_menu(hwnd);
                crate::with_app(|state| {
                    state.drawer.context_menu_open = false;
                    if cmd == CMD_DRAWER_PIN {
                        state.config.pin_item(&key);
                        state.config.save();
                        state.repartition_and_render();
                    } else if cmd == CMD_DRAWER_OPEN {
                        state.config.record_launch(&key);
                        state.config.save();
                        state.drawer.start_close();
                        state.repartition_and_render();
                    }
                });
                if cmd == CMD_DRAWER_OPEN {
                    launch_item(&path);
                } else if cmd == CMD_DRAWER_REVEAL {
                    open_item_location(&path);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
            crate::with_app(|state| {
                let step = (delta / 120.0) * state.drawer.metrics.cell_h * 0.65;
                state.drawer.scroll_offset -= step;
                state.drawer.clamp_scroll();
                state.render_drawer();
            });
            LRESULT(0)
        }
        WM_CHAR => {
            let ch_code = wparam.0 as u16;
            let launch_path = crate::with_app(|state| match ch_code {
                0x08 => {
                    // Backspace
                    state.drawer.search_query.pop();
                    state.drawer.scroll_offset = 0.0;
                    state
                        .drawer
                        .update_filtered(&state.items, &state.drawer_indices);
                    state.render_drawer();
                    None
                }
                0x1B => {
                    // Escape
                    if !state.drawer.search_query.is_empty() {
                        state.drawer.search_query.clear();
                        state.drawer.scroll_offset = 0.0;
                        state
                            .drawer
                            .update_filtered(&state.items, &state.drawer_indices);
                        state.render_drawer();
                    } else {
                        state.drawer.start_close();
                    }
                    None
                }
                0x0D => {
                    // Enter: launch first match
                    let &item_idx = state.drawer.filtered_indices.first()?;
                    let (path, path_key) = {
                        let item = state.items.get(item_idx)?;
                        (item.path.clone(), item.path_key.clone())
                    };
                    state.config.record_launch(&path_key);
                    state.config.save();
                    state.drawer.start_close();
                    state.repartition_and_render();
                    Some(path)
                }
                c if c >= 0x20 => {
                    if let Some(ch) = char::from_u32(c as u32) {
                        state.drawer.search_query.push(ch);
                        state.drawer.scroll_offset = 0.0;
                        state
                            .drawer
                            .update_filtered(&state.items, &state.drawer_indices);
                        state.render_drawer();
                    }
                    None
                }
                _ => None,
            })
            .flatten();

            if let Some(path) = launch_path {
                launch_item(&path);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let active = (wparam.0 & 0xFFFF) as u32;
            if active == WA_INACTIVE {
                crate::with_app(|state| {
                    if !state.drawer.context_menu_open && state.drawer.visible {
                        state.drawer.start_close();
                    }
                });
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn mk(name: &str, cat: ItemCategory) -> DesktopItem {
        DesktopItem {
            path: PathBuf::from(format!(r"C:\Desktop\{}", name)),
            path_key: format!(r"c:\desktop\{}", name.to_lowercase()),
            display_name: name.to_string(),
            category: cat,
            modified_secs: 0,
            icon: None,
        }
    }

    #[test]
    fn test_filter_drawer_chinese_and_category() {
        let items = vec![
            mk("微信", ItemCategory::App),
            mk("Chrome", ItemCategory::App),
            mk("工作文档", ItemCategory::Folder),
            mk("笔记.txt", ItemCategory::File),
        ];
        let all_idx = vec![0, 1, 2, 3];

        assert_eq!(filter_drawer_indices(&items, &all_idx, "", DrawerFilter::All), vec![0, 1, 2, 3]);
        assert_eq!(filter_drawer_indices(&items, &all_idx, "", DrawerFilter::App), vec![0, 1]);
        assert_eq!(filter_drawer_indices(&items, &all_idx, "", DrawerFilter::Folder), vec![2]);
        assert_eq!(filter_drawer_indices(&items, &all_idx, "", DrawerFilter::File), vec![3]);
        assert_eq!(filter_drawer_indices(&items, &all_idx, "微信", DrawerFilter::All), vec![0]);
        assert_eq!(filter_drawer_indices(&items, &all_idx, "chr", DrawerFilter::App), vec![1]);
        assert_eq!(filter_drawer_indices(&items, &all_idx, "文档", DrawerFilter::App), Vec::<usize>::new());
    }

    #[test]
    fn test_clamp_scroll_offset() {
        assert_eq!(clamp_scroll_offset(-20.0, 6, 384.0, 96.0), 0.0);
        assert_eq!(clamp_scroll_offset(100.0, 6, 384.0, 96.0), 100.0);
        assert_eq!(clamp_scroll_offset(999.0, 6, 384.0, 96.0), 192.0);
        assert_eq!(clamp_scroll_offset(50.0, 2, 384.0, 96.0), 0.0);
    }
}
