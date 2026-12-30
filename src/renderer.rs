use std::collections::HashMap;
use std::mem::size_of;

use windows::core::{w, Result};
use windows::Win32::Foundation::{COLORREF, D2DERR_RECREATE_TARGET, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

use crate::config::ThemeMode;
use crate::desktop::IconPixels;

#[inline]
pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub glass_top: D2D1_COLOR_F,
    pub glass_bottom: D2D1_COLOR_F,
    pub glass_border: D2D1_COLOR_F,
    pub glass_inner_highlight: D2D1_COLOR_F,
    pub shadow_rgb: (u8, u8, u8),
    pub divider: D2D1_COLOR_F,
    pub hover_tile: D2D1_COLOR_F,
    pub active_pill: D2D1_COLOR_F,
    pub inactive_pill: D2D1_COLOR_F,
    pub search_bg: D2D1_COLOR_F,
    pub search_border: D2D1_COLOR_F,
    pub text_primary: D2D1_COLOR_F,
    pub text_secondary: D2D1_COLOR_F,
    pub text_on_accent: D2D1_COLOR_F,
    pub badge_bg: D2D1_COLOR_F,
    pub badge_text: D2D1_COLOR_F,
    pub tooltip_bg: D2D1_COLOR_F,
    pub tooltip_border: D2D1_COLOR_F,
    pub tooltip_text: D2D1_COLOR_F,
    pub scrollbar_thumb: D2D1_COLOR_F,
    pub scrollbar_track: D2D1_COLOR_F,
    pub more_icon_tile_bg: D2D1_COLOR_F,
}

impl ThemePalette {
    pub fn from_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::DarkGlass => Self {
                glass_top: rgba(34, 36, 44, 0.78),
                glass_bottom: rgba(20, 22, 28, 0.86),
                glass_border: rgba(255, 255, 255, 0.16),
                glass_inner_highlight: rgba(255, 255, 255, 0.18),
                shadow_rgb: (0, 0, 0),
                divider: rgba(255, 255, 255, 0.20),
                hover_tile: rgba(255, 255, 255, 0.13),
                active_pill: rgba(92, 168, 255, 0.30),
                inactive_pill: rgba(255, 255, 255, 0.08),
                search_bg: rgba(255, 255, 255, 0.10),
                search_border: rgba(255, 255, 255, 0.18),
                text_primary: rgba(246, 248, 252, 0.96),
                text_secondary: rgba(200, 206, 218, 0.74),
                text_on_accent: rgba(255, 255, 255, 0.98),
                badge_bg: rgba(74, 158, 255, 0.95),
                badge_text: rgba(255, 255, 255, 1.0),
                tooltip_bg: rgba(24, 26, 33, 0.92),
                tooltip_border: rgba(255, 255, 255, 0.16),
                tooltip_text: rgba(248, 250, 255, 0.96),
                scrollbar_thumb: rgba(255, 255, 255, 0.30),
                scrollbar_track: rgba(255, 255, 255, 0.05),
                more_icon_tile_bg: rgba(255, 255, 255, 0.12),
            },
            ThemeMode::LightGlass => Self {
                glass_top: rgba(248, 250, 255, 0.84),
                glass_bottom: rgba(228, 233, 242, 0.88),
                glass_border: rgba(255, 255, 255, 0.78),
                glass_inner_highlight: rgba(255, 255, 255, 0.92),
                shadow_rgb: (18, 24, 40),
                divider: rgba(20, 28, 46, 0.18),
                hover_tile: rgba(24, 34, 56, 0.09),
                active_pill: rgba(0, 122, 255, 0.18),
                inactive_pill: rgba(24, 34, 56, 0.06),
                search_bg: rgba(255, 255, 255, 0.72),
                search_border: rgba(24, 34, 56, 0.15),
                text_primary: rgba(20, 24, 34, 0.94),
                text_secondary: rgba(68, 76, 96, 0.76),
                text_on_accent: rgba(0, 92, 210, 0.98),
                badge_bg: rgba(0, 122, 255, 0.95),
                badge_text: rgba(255, 255, 255, 1.0),
                tooltip_bg: rgba(252, 253, 255, 0.94),
                tooltip_border: rgba(20, 28, 46, 0.14),
                tooltip_text: rgba(20, 24, 34, 0.95),
                scrollbar_thumb: rgba(20, 28, 46, 0.28),
                scrollbar_track: rgba(20, 28, 46, 0.06),
                more_icon_tile_bg: rgba(24, 34, 56, 0.08),
            },
        }
    }
}

pub struct RenderFactories {
    pub d2d: ID2D1Factory,
    pub dwrite: IDWriteFactory,
}

impl RenderFactories {
    pub fn new() -> Result<Self> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Self { d2d, dwrite })
        }
    }
}

pub struct LayeredCanvas {
    pub dc_rt: Option<ID2D1DCRenderTarget>,
    hdc: HDC,
    hbmp: HBITMAP,
    old_obj: HGDIOBJ,
    width: i32,
    height: i32,
    icon_cache: HashMap<String, ID2D1Bitmap>,
}

impl LayeredCanvas {
    pub fn new(factories: &RenderFactories) -> Result<Self> {
        let hdc = unsafe { CreateCompatibleDC(None) };
        let rt = create_dc_render_target(&factories.d2d)?;
        Ok(Self {
            dc_rt: Some(rt),
            hdc,
            hbmp: HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            width: 0,
            height: 0,
            icon_cache: HashMap::new(),
        })
    }

    pub fn clear_icon_cache(&mut self) {
        self.icon_cache.clear();
    }

    pub fn release_surface(&mut self) {
        self.icon_cache.clear();
        unsafe {
            if !self.old_obj.is_invalid() && !self.hdc.is_invalid() {
                SelectObject(self.hdc, self.old_obj);
                self.old_obj = HGDIOBJ::default();
            }
            if !self.hbmp.is_invalid() {
                let _ = DeleteObject(self.hbmp);
                self.hbmp = HBITMAP::default();
            }
        }
        self.width = 0;
        self.height = 0;
    }

    pub fn ensure_surface(&mut self, width: i32, height: i32) {
        let w = width.max(1);
        let h = height.max(1);
        if self.width == w && self.height == h && !self.hbmp.is_invalid() {
            return;
        }
        unsafe {
            if !self.old_obj.is_invalid() {
                SelectObject(self.hdc, self.old_obj);
                self.old_obj = HGDIOBJ::default();
            }
            if !self.hbmp.is_invalid() {
                let _ = DeleteObject(self.hbmp);
                self.hbmp = HBITMAP::default();
            }

            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h; // top-down
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0;

            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            if let Ok(hbmp) = CreateDIBSection(self.hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                self.old_obj = SelectObject(self.hdc, hbmp);
                self.hbmp = hbmp;
                self.width = w;
                self.height = h;
            }
        }
    }

    pub fn begin_frame(
        &mut self,
        factories: &RenderFactories,
        width: i32,
        height: i32,
    ) -> Result<ID2D1DCRenderTarget> {
        let w = width.max(1);
        let h = height.max(1);
        self.ensure_surface(w, h);
        if self.dc_rt.is_none() {
            self.dc_rt = Some(create_dc_render_target(&factories.d2d)?);
            self.icon_cache.clear();
        }
        let rt = self.dc_rt.as_ref().unwrap().clone();
        let rect = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        unsafe {
            rt.BindDC(self.hdc, &rect)?;
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
        Ok(rt)
    }

    pub fn end_frame(
        &mut self,
        hwnd: HWND,
        screen_x: i32,
        screen_y: i32,
        width: i32,
        height: i32,
        global_alpha: u8,
    ) {
        let Some(rt) = self.dc_rt.as_ref() else {
            return;
        };
        let end_res = unsafe { rt.EndDraw(None, None) };
        if let Err(err) = end_res {
            if err.code() == D2DERR_RECREATE_TARGET {
                self.dc_rt = None;
                self.icon_cache.clear();
            }
            return;
        }

        let dst_pt = POINT {
            x: screen_x,
            y: screen_y,
        };
        let size = SIZE {
            cx: width.max(1),
            cy: height.max(1),
        };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: global_alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst_pt),
                Some(&size),
                self.hdc,
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    pub fn get_or_upload_icon(
        &mut self,
        rt: &ID2D1DCRenderTarget,
        key: &str,
        pixels: &IconPixels,
    ) -> Option<ID2D1Bitmap> {
        if let Some(bmp) = self.icon_cache.get(key) {
            return Some(bmp.clone());
        }
        if pixels.width == 0 || pixels.height == 0 || pixels.premul_bgra.is_empty() {
            return None;
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let bmp = unsafe {
            rt.CreateBitmap(
                D2D_SIZE_U {
                    width: pixels.width,
                    height: pixels.height,
                },
                Some(pixels.premul_bgra.as_ptr() as *const _),
                pixels.width * 4,
                &props,
            )
            .ok()?
        };
        self.icon_cache.insert(key.to_string(), bmp.clone());
        Some(bmp)
    }
}

impl Drop for LayeredCanvas {
    fn drop(&mut self) {
        self.icon_cache.clear();
        self.dc_rt = None;
        unsafe {
            if !self.old_obj.is_invalid() && !self.hdc.is_invalid() {
                SelectObject(self.hdc, self.old_obj);
            }
            if !self.hbmp.is_invalid() {
                let _ = DeleteObject(self.hbmp);
            }
            if !self.hdc.is_invalid() {
                let _ = DeleteDC(self.hdc);
            }
        }
    }
}

fn create_dc_render_target(d2d: &ID2D1Factory) -> Result<ID2D1DCRenderTarget> {
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    };
    unsafe { d2d.CreateDCRenderTarget(&props) }
}

pub fn draw_soft_shadow_rounded_rect(
    rt: &ID2D1RenderTarget,
    rect: D2D_RECT_F,
    radius: f32,
    spread: f32,
    offset_y: f32,
    shadow_rgb: (u8, u8, u8),
    max_alpha: f32,
) {
    let passes = 6;
    for i in (1..=passes).rev() {
        let t = i as f32 / passes as f32;
        let pad = spread * t;
        let alpha = max_alpha * (1.0 - t * 0.78) * 0.34;
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rect.left - pad,
                top: rect.top - pad * 0.4 + offset_y * t,
                right: rect.right + pad,
                bottom: rect.bottom + pad + offset_y * t,
            },
            radiusX: radius + pad,
            radiusY: radius + pad,
        };
        unsafe {
            if let Ok(brush) = rt.CreateSolidColorBrush(&rgba(shadow_rgb.0, shadow_rgb.1, shadow_rgb.2, alpha), None) {
                rt.FillRoundedRectangle(&rr, &brush);
            }
        }
    }
}

pub fn draw_glass_panel(
    rt: &ID2D1RenderTarget,
    rect: D2D_RECT_F,
    radius: f32,
    palette: &ThemePalette,
) {
    unsafe {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: palette.glass_top,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: palette.glass_bottom,
            },
        ];
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius,
            radiusY: radius,
        };

        if let Ok(collection) =
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
        {
            let lg_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: D2D_POINT_2F {
                    x: rect.left,
                    y: rect.top,
                },
                endPoint: D2D_POINT_2F {
                    x: rect.left,
                    y: rect.bottom,
                },
            };
            if let Ok(brush) = rt.CreateLinearGradientBrush(&lg_props, None, &collection) {
                rt.FillRoundedRectangle(&rr, &brush);
            }
        }

        // Subtle inner top specular highlight
        let inner = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rect.left + 1.0,
                top: rect.top + 1.0,
                right: rect.right - 1.0,
                bottom: rect.bottom - 1.0,
            },
            radiusX: (radius - 1.0).max(1.0),
            radiusY: (radius - 1.0).max(1.0),
        };
        if let Ok(hl_brush) = rt.CreateSolidColorBrush(&palette.glass_inner_highlight, None) {
            rt.DrawRoundedRectangle(&inner, &hl_brush, 1.0, None);
        }

        // Crisp outer border
        if let Ok(border_brush) = rt.CreateSolidColorBrush(&palette.glass_border, None) {
            rt.DrawRoundedRectangle(&rr, &border_brush, 1.0, None);
        }
    }
}

pub fn draw_bitmap_in_rect(rt: &ID2D1RenderTarget, bmp: &ID2D1Bitmap, rect: D2D_RECT_F, opacity: f32) {
    unsafe {
        rt.DrawBitmap(
            bmp,
            Some(&rect),
            opacity,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
    }
}

pub fn draw_more_icon(
    rt: &ID2D1RenderTarget,
    dwrite: &IDWriteFactory,
    rect: D2D_RECT_F,
    remaining_count: usize,
    palette: &ThemePalette,
    scale: f32,
) {
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    let bg_radius = w * 0.24;

    unsafe {
        // Rounded squircle tile background
        let bg = D2D1_ROUNDED_RECT {
            rect,
            radiusX: bg_radius,
            radiusY: bg_radius,
        };
        if let Ok(bg_brush) = rt.CreateSolidColorBrush(&palette.more_icon_tile_bg, None) {
            rt.FillRoundedRectangle(&bg, &bg_brush);
        }
        if let Ok(bd_brush) = rt.CreateSolidColorBrush(&palette.glass_border, None) {
            rt.DrawRoundedRectangle(&bg, &bd_brush, 1.0, None);
        }

        // macOS Launchpad-style 3x3 colorful mini tiles
        let grid_colors = [
            rgba(255, 107, 107, 0.96),
            rgba(255, 184, 77, 0.96),
            rgba(92, 214, 141, 0.96),
            rgba(74, 168, 255, 0.96),
            rgba(130, 120, 255, 0.96),
            rgba(255, 118, 198, 0.96),
            rgba(64, 210, 215, 0.96),
            rgba(255, 152, 92, 0.96),
            rgba(164, 198, 255, 0.96),
        ];

        let pad = w * 0.19;
        let gap = w * 0.08;
        let tile = (w - pad * 2.0 - gap * 2.0) / 3.0;
        let tr = (tile * 0.30).max(1.5);
        for row in 0..3 {
            for col in 0..3 {
                let x = rect.left + pad + col as f32 * (tile + gap);
                let y = rect.top + pad + row as f32 * (tile + gap);
                let c = grid_colors[row * 3 + col];
                if let Ok(b) = rt.CreateSolidColorBrush(&c, None) {
                    let trr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x,
                            top: y,
                            right: x + tile,
                            bottom: y + tile,
                        },
                        radiusX: tr,
                        radiusY: tr,
                    };
                    rt.FillRoundedRectangle(&trr, &b);
                }
            }
        }

        // Pill count badge at top-right if there are remaining items
        if remaining_count > 0 {
            let label = if remaining_count > 99 {
                "99+".to_string()
            } else {
                remaining_count.to_string()
            };
            let font_size = (10.0 * scale).clamp(9.0, 13.0);
            let badge_h = (16.0 * scale).max(14.0);
            let min_w = badge_h;
            let text_w = measure_text_width(dwrite, &label, font_size, DWRITE_FONT_WEIGHT_BOLD);
            let badge_w = (text_w + 9.0 * scale).max(min_w);
            let bx = rect.right - badge_w * 0.70;
            let by = rect.top - badge_h * 0.25;
            let br = badge_h * 0.5;
            let brect = D2D_RECT_F {
                left: bx,
                top: by,
                right: bx + badge_w,
                bottom: by + badge_h,
            };
            let brr = D2D1_ROUNDED_RECT {
                rect: brect,
                radiusX: br,
                radiusY: br,
            };
            if let Ok(b) = rt.CreateSolidColorBrush(&palette.badge_bg, None) {
                rt.FillRoundedRectangle(&brr, &b);
            }
            if let Ok(border) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.35), None) {
                rt.DrawRoundedRectangle(&brr, &border, 1.0, None);
            }
            draw_text_centered(
                rt,
                dwrite,
                &label,
                brect,
                font_size,
                DWRITE_FONT_WEIGHT_BOLD,
                palette.badge_text,
            );
        }
        let _ = h;
    }
}

pub fn draw_tooltip_pill(
    rt: &ID2D1RenderTarget,
    dwrite: &IDWriteFactory,
    center_x: f32,
    bottom_y: f32,
    text: &str,
    palette: &ThemePalette,
    scale: f32,
    max_width: f32,
) {
    let font_size = (12.0 * scale).clamp(11.0, 16.0);
    let pad_x = 10.0 * scale;
    let pill_h = 24.0 * scale;
    let raw_w = measure_text_width(dwrite, text, font_size, DWRITE_FONT_WEIGHT_MEDIUM);
    let pill_w = (raw_w + pad_x * 2.0).min(max_width.max(60.0));
    let rect = D2D_RECT_F {
        left: center_x - pill_w * 0.5,
        top: bottom_y - pill_h,
        right: center_x + pill_w * 0.5,
        bottom: bottom_y,
    };
    let rr = D2D1_ROUNDED_RECT {
        rect,
        radiusX: pill_h * 0.5,
        radiusY: pill_h * 0.5,
    };

    unsafe {
        if let Ok(shadow) = rt.CreateSolidColorBrush(&rgba(0, 0, 0, 0.22), None) {
            let sr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: rect.left,
                    top: rect.top + 2.0 * scale,
                    right: rect.right,
                    bottom: rect.bottom + 2.0 * scale,
                },
                radiusX: pill_h * 0.5,
                radiusY: pill_h * 0.5,
            };
            rt.FillRoundedRectangle(&sr, &shadow);
        }
        if let Ok(bg) = rt.CreateSolidColorBrush(&palette.tooltip_bg, None) {
            rt.FillRoundedRectangle(&rr, &bg);
        }
        if let Ok(bd) = rt.CreateSolidColorBrush(&palette.tooltip_border, None) {
            rt.DrawRoundedRectangle(&rr, &bd, 1.0, None);
        }
    }

    let inner = D2D_RECT_F {
        left: rect.left + pad_x * 0.5,
        top: rect.top,
        right: rect.right - pad_x * 0.5,
        bottom: rect.bottom,
    };
    draw_text_single_line(
        rt,
        dwrite,
        text,
        inner,
        font_size,
        DWRITE_FONT_WEIGHT_MEDIUM,
        palette.tooltip_text,
        true,
    );
}

fn make_text_format(
    dwrite: &IDWriteFactory,
    font_size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> Result<IDWriteTextFormat> {
    unsafe {
        dwrite.CreateTextFormat(
            w!("Microsoft YaHei UI"),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            font_size,
            w!("zh-CN"),
        )
    }
}

pub fn measure_text_width(
    dwrite: &IDWriteFactory,
    text: &str,
    font_size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> f32 {
    let utf16: Vec<u16> = text.encode_utf16().collect();
    if utf16.is_empty() {
        return 0.0;
    }
    let Ok(fmt) = make_text_format(dwrite, font_size, weight) else {
        return 0.0;
    };
    unsafe {
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let Ok(layout) = dwrite.CreateTextLayout(&utf16, &fmt, 2000.0, 200.0) else {
            return 0.0;
        };
        let mut metrics = std::mem::zeroed();
        if layout.GetMetrics(&mut metrics).is_ok() {
            metrics.widthIncludingTrailingWhitespace
        } else {
            0.0
        }
    }
}

pub fn draw_text_centered(
    rt: &ID2D1RenderTarget,
    dwrite: &IDWriteFactory,
    text: &str,
    rect: D2D_RECT_F,
    font_size: f32,
    weight: DWRITE_FONT_WEIGHT,
    color: D2D1_COLOR_F,
) {
    draw_text_single_line(rt, dwrite, text, rect, font_size, weight, color, true);
}

pub fn draw_text_single_line(
    rt: &ID2D1RenderTarget,
    dwrite: &IDWriteFactory,
    text: &str,
    rect: D2D_RECT_F,
    font_size: f32,
    weight: DWRITE_FONT_WEIGHT,
    color: D2D1_COLOR_F,
    center: bool,
) {
    let utf16: Vec<u16> = text.encode_utf16().collect();
    if utf16.is_empty() {
        return;
    }
    let Ok(fmt) = make_text_format(dwrite, font_size, weight) else {
        return;
    };
    let max_w = (rect.right - rect.left).max(1.0);
    let max_h = (rect.bottom - rect.top).max(1.0);
    unsafe {
        let _ = fmt.SetTextAlignment(if center {
            DWRITE_TEXT_ALIGNMENT_CENTER
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        });
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let _ = fmt.SetTrimming(&trimming, &sign);
        }
        let Ok(layout): Result<IDWriteTextLayout> =
            dwrite.CreateTextLayout(&utf16, &fmt, max_w, max_h)
        else {
            return;
        };
        if let Ok(brush) = rt.CreateSolidColorBrush(&color, None) {
            rt.DrawTextLayout(
                D2D_POINT_2F {
                    x: rect.left,
                    y: rect.top,
                },
                &layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }
}

pub fn draw_text_wrapped_ellipsis(
    rt: &ID2D1RenderTarget,
    dwrite: &IDWriteFactory,
    text: &str,
    rect: D2D_RECT_F,
    font_size: f32,
    weight: DWRITE_FONT_WEIGHT,
    color: D2D1_COLOR_F,
) {
    let utf16: Vec<u16> = text.encode_utf16().collect();
    if utf16.is_empty() {
        return;
    }
    let Ok(fmt) = make_text_format(dwrite, font_size, weight) else {
        return;
    };
    let max_w = (rect.right - rect.left).max(1.0);
    let max_h = (rect.bottom - rect.top).max(1.0);
    unsafe {
        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let _ = fmt.SetTrimming(&trimming, &sign);
        }
        let Ok(layout) = dwrite.CreateTextLayout(&utf16, &fmt, max_w, max_h) else {
            return;
        };
        if let Ok(brush) = rt.CreateSolidColorBrush(&color, None) {
            rt.DrawTextLayout(
                D2D_POINT_2F {
                    x: rect.left,
                    y: rect.top,
                },
                &layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }
}

pub const WEIGHT_MEDIUM: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_MEDIUM;
pub const WEIGHT_NORMAL: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_NORMAL;
pub const WEIGHT_SEMIBOLD: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_SEMI_BOLD;
