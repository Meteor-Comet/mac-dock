#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod desktop;
mod dock;
mod drawer;
mod renderer;
mod tray;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowW, GetMessageW, PostMessageW, TranslateMessage, MSG,
};

use config::{partition_items, AppConfig};
use desktop::{
    ensure_item_icon, restore_native_desktop_icons_if_hidden, scan_desktop_items,
    spawn_desktop_watcher, DesktopItem, IconPixels, NativeDesktopController,
};
use dock::{DockView, DOCK_CLASS_NAME, WM_APP_TOGGLE_DRAWER};
use drawer::DrawerView;
use renderer::RenderFactories;
use tray::TrayIcon;

pub struct AppState {
    pub factories: RenderFactories,
    pub config: AppConfig,
    pub native_ctrl: NativeDesktopController,
    pub items: Vec<DesktopItem>,
    pub icon_cache: HashMap<String, (u64, IconPixels)>,
    pub dock_indices: Vec<usize>,
    pub drawer_indices: Vec<usize>,
    pub dock: DockView,
    pub drawer: DrawerView,
    pub tray: Option<TrayIcon>,
}

impl AppState {
    pub fn refresh_desktop_items(&mut self) {
        self.items = scan_desktop_items(&self.icon_cache);
        let mut new_cache = HashMap::with_capacity(self.items.len());
        for item in &self.items {
            if let Some(ref px) = item.icon {
                new_cache.insert(item.path_key.clone(), (item.modified_secs, px.clone()));
            }
        }
        self.icon_cache = new_cache;
        self.dock.canvas.clear_icon_cache();
        self.drawer.canvas.clear_icon_cache();
        self.repartition_and_render();
    }

    pub fn repartition_and_render(&mut self) {
        let (dock_idx, drawer_idx) = partition_items(&self.items, &self.config);
        self.dock_indices = dock_idx;
        self.drawer_indices = drawer_idx;
        for &idx in &self.dock_indices {
            if let Some(item) = self.items.get_mut(idx) {
                ensure_item_icon(item, &mut self.icon_cache);
            }
        }
        self.dock.relayout(self.dock_indices.len());
        self.dock.ensure_shown();
        self.drawer
            .update_filtered(&self.items, &self.drawer_indices);
        self.drawer.relayout(&self.dock);
        self.render_all();
    }

    pub fn ensure_visible_drawer_icons(&mut self) {
        let cols = self.drawer.metrics.cols;
        let cell_h = self.drawer.metrics.cell_h.max(1.0);
        let grid_h = (self.drawer.grid_rect.bottom - self.drawer.grid_rect.top).max(cell_h);
        let first_row = (self.drawer.scroll_offset / cell_h).floor().max(0.0) as usize;
        let visible_rows = (grid_h / cell_h).ceil().max(1.0) as usize;
        let start = first_row * cols;
        // Prefetch 1 row ahead for smooth scrolling
        let end = ((first_row + visible_rows + 1) * cols).min(self.drawer.filtered_indices.len());
        if start >= end {
            return;
        }
        for pos in start..end {
            if let Some(&item_idx) = self.drawer.filtered_indices.get(pos) {
                if let Some(item) = self.items.get_mut(item_idx) {
                    ensure_item_icon(item, &mut self.icon_cache);
                }
            }
        }
    }

    pub fn relayout_and_render_all(&mut self) {
        self.dock.relayout(self.dock_indices.len());
        self.dock.ensure_shown();
        self.drawer.relayout(&self.dock);
        self.render_all();
    }

    pub fn render_dock(&mut self) {
        self.dock.render(
            &self.factories,
            &self.items,
            &self.dock_indices,
            self.drawer_indices.len(),
            &self.config,
        );
    }

    pub fn render_drawer(&mut self) {
        if self.drawer.visible {
            self.ensure_visible_drawer_icons();
            self.drawer
                .render(&self.factories, &self.items, &self.config);
        }
    }

    pub fn render_all(&mut self) {
        self.render_dock();
        self.render_drawer();
    }

    pub fn toggle_drawer(&mut self) {
        if self.drawer.visible {
            self.drawer.start_close();
        } else {
            self.drawer
                .open(&self.dock, &self.items, &self.drawer_indices);
            self.render_drawer();
        }
    }

    pub fn toggle_drawer_from_dock_click(&mut self) {
        if self.drawer.visible {
            self.drawer.start_close();
            return;
        }
        // Prevent reopen immediately after WA_INACTIVE closed it on the same click
        if let Some(last) = self.drawer.last_hide_time {
            if last.elapsed() < Duration::from_millis(200) {
                return;
            }
        }
        self.drawer
            .open(&self.dock, &self.items, &self.drawer_indices);
        self.render_drawer();
    }
}

thread_local! {
    static APP: RefCell<Option<Rc<RefCell<AppState>>>> = const { RefCell::new(None) };
}

pub fn with_app<R>(f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
    let rc = APP.with(|slot| slot.borrow().clone())?;
    let mut state = rc.try_borrow_mut().ok()?;
    Some(f(&mut state))
}

fn main() {
    for arg in std::env::args().skip(1) {
        if arg == "--enable-autostart" {
            let _ = desktop::set_autostart_enabled(true);
        } else if arg == "--disable-autostart" {
            let _ = desktop::set_autostart_enabled(false);
        }
    }

    // Always restore native desktop icons if a panic happens
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_native_desktop_icons_if_hidden();
        prev_hook(info);
    }));

    unsafe {
        // Single-instance mutex
        let mutex = CreateMutexW(None, false, w!("Local\\MacDesktopDockSingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(existing) = FindWindowW(DOCK_CLASS_NAME, PCWSTR::null()) {
                if !existing.is_invalid() {
                    let _ = PostMessageW(existing, WM_APP_TOGGLE_DRAWER, WPARAM(0), LPARAM(0));
                }
            }
            if let Ok(m) = mutex {
                let _ = CloseHandle(m);
            }
            return;
        }

        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let result = run_app();

        restore_native_desktop_icons_if_hidden();
        APP.with(|slot| {
            *slot.borrow_mut() = None;
        });
        CoUninitialize();
        if let Ok(m) = mutex {
            let _ = CloseHandle(m);
        }
        if let Err(err) = result {
            eprintln!("mac-dock error: {err}");
        }
    }
}

fn run_app() -> windows::core::Result<()> {
    let factories = RenderFactories::new()?;
    let config = AppConfig::load();
    let native_ctrl = NativeDesktopController::new();
    let dock = DockView::new(&factories, config.always_on_top)?;
    let drawer = DrawerView::new(&factories, dock.metrics.scale)?;
    let tray = TrayIcon::new(dock.hwnd);
    let dock_hwnd = dock.hwnd;

    let app_state = Rc::new(RefCell::new(AppState {
        factories,
        config,
        native_ctrl,
        items: Vec::new(),
        icon_cache: HashMap::new(),
        dock_indices: Vec::new(),
        drawer_indices: Vec::new(),
        dock,
        drawer,
        tray: Some(tray),
    }));

    APP.with(|slot| {
        *slot.borrow_mut() = Some(app_state.clone());
    });

    {
        let mut state = app_state.borrow_mut();
        if state.config.hide_native_icons {
            state.native_ctrl.set_hidden(true);
        }
        state.refresh_desktop_items();
    }

    spawn_desktop_watcher(dock_hwnd);

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
