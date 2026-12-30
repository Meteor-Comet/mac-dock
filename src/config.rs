use crate::desktop::{DesktopItem, ItemCategory};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    DarkGlass,
    LightGlass,
}

impl Default for ThemeMode {
    fn default() -> Self {
        ThemeMode::DarkGlass
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub pinned_paths: Vec<String>,
    pub usage_counts: HashMap<String, u32>,
    pub max_dock_items: usize,
    pub hide_native_icons: bool,
    pub always_on_top: bool,
    pub theme: ThemeMode,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            pinned_paths: Vec::new(),
            usage_counts: HashMap::new(),
            max_dock_items: 8,
            hide_native_icons: true,
            always_on_top: true,
            theme: ThemeMode::DarkGlass,
        }
    }
}

pub fn config_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        PathBuf::from(appdata).join("MacDesktopDock")
    } else if let Some(home) = std::env::var_os("USERPROFILE") {
        PathBuf::from(home).join(".mac-desktop-dock")
    } else {
        PathBuf::from(".")
    }
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

impl AppConfig {
    pub fn load() -> Self {
        let path = config_path();
        if let Ok(text) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&text) {
                cfg.max_dock_items = cfg.max_dock_items.clamp(1, 20);
                // Normalize pinned path keys to lowercase
                cfg.pinned_paths = cfg
                    .pinned_paths
                    .into_iter()
                    .map(|p| p.to_lowercase())
                    .collect();
                let mut norm_counts = HashMap::new();
                for (k, v) in cfg.usage_counts {
                    let key = k.to_lowercase();
                    *norm_counts.entry(key).or_insert(0) += v;
                }
                cfg.usage_counts = norm_counts;
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let dir = config_dir();
        if fs::create_dir_all(&dir).is_ok() {
            if let Ok(json) = serde_json::to_string_pretty(self) {
                let _ = fs::write(config_path(), json);
            }
        }
    }

    pub fn is_pinned(&self, path_key: &str) -> bool {
        let lower = path_key.to_lowercase();
        self.pinned_paths.iter().any(|p| p == &lower)
    }

    pub fn pin_item(&mut self, path_key: &str) {
        let lower = path_key.to_lowercase();
        if !self.pinned_paths.iter().any(|p| p == &lower) {
            self.pinned_paths.push(lower);
        }
    }

    pub fn unpin_item(&mut self, path_key: &str) {
        let lower = path_key.to_lowercase();
        self.pinned_paths.retain(|p| p != &lower);
    }

    pub fn move_pinned(&mut self, path_key: &str, delta: isize) -> bool {
        let lower = path_key.to_lowercase();
        let Some(pos) = self.pinned_paths.iter().position(|p| p == &lower) else {
            return false;
        };
        let len = self.pinned_paths.len();
        if len <= 1 {
            return false;
        }
        let target = (pos as isize + delta).clamp(0, len as isize - 1) as usize;
        if target == pos {
            return false;
        }
        let item = self.pinned_paths.remove(pos);
        self.pinned_paths.insert(target, item);
        true
    }

    pub fn record_launch(&mut self, path_key: &str) {
        let lower = path_key.to_lowercase();
        *self.usage_counts.entry(lower).or_insert(0) += 1;
    }

    pub fn usage_of(&self, path_key: &str) -> u32 {
        self.usage_counts
            .get(&path_key.to_lowercase())
            .copied()
            .unwrap_or(0)
    }
}

fn category_rank(cat: ItemCategory) -> u8 {
    match cat {
        ItemCategory::App => 0,
        ItemCategory::Folder => 1,
        ItemCategory::File => 2,
    }
}

/// Partitions scanned desktop items into `(dock_indices, drawer_indices)`.
///
/// Dock receives existing pinned items in exact user order (up to `max_dock_items`),
/// then fills remaining slots up to `max_dock_items` sorted by:
/// `(usage_count DESC, is_app_shortcut DESC, display_name ASC)`.
///
/// Drawer receives all remaining items sorted by:
/// `(usage_count DESC, category_rank ASC, display_name ASC)`.
pub fn partition_items(items: &[DesktopItem], cfg: &AppConfig) -> (Vec<usize>, Vec<usize>) {
    let limit = cfg.max_dock_items.max(1);
    let mut index_by_key: HashMap<&str, usize> = HashMap::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        index_by_key.insert(item.path_key.as_str(), i);
    }

    let mut dock_indices: Vec<usize> = Vec::new();
    let mut used: HashSet<usize> = HashSet::new();

    for pinned in &cfg.pinned_paths {
        if dock_indices.len() >= limit {
            break;
        }
        let key = pinned.to_lowercase();
        if let Some(&idx) = index_by_key.get(key.as_str()) {
            if used.insert(idx) {
                dock_indices.push(idx);
            }
        }
    }

    let mut remaining: Vec<usize> = (0..items.len()).filter(|i| !used.contains(i)).collect();
    remaining.sort_by(|&a, &b| {
        let ia = &items[a];
        let ib = &items[b];
        let ua = cfg.usage_of(&ia.path_key);
        let ub = cfg.usage_of(&ib.path_key);
        ub.cmp(&ua)
            .then_with(|| (ib.category == ItemCategory::App).cmp(&(ia.category == ItemCategory::App)))
            .then_with(|| ia.display_name.to_lowercase().cmp(&ib.display_name.to_lowercase()))
    });

    let needed = limit.saturating_sub(dock_indices.len());
    let split_at = needed.min(remaining.len());
    for &idx in &remaining[..split_at] {
        dock_indices.push(idx);
    }
    let mut drawer_indices: Vec<usize> = remaining.split_off(split_at);

    drawer_indices.sort_by(|&a, &b| {
        let ia = &items[a];
        let ib = &items[b];
        let ua = cfg.usage_of(&ia.path_key);
        let ub = cfg.usage_of(&ib.path_key);
        ub.cmp(&ua)
            .then_with(|| category_rank(ia.category).cmp(&category_rank(ib.category)))
            .then_with(|| ia.display_name.to_lowercase().cmp(&ib.display_name.to_lowercase()))
    });

    (dock_indices, drawer_indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_item(name: &str, path: &str, category: ItemCategory) -> DesktopItem {
        DesktopItem {
            path: PathBuf::from(path),
            path_key: path.to_lowercase(),
            display_name: name.to_string(),
            category,
            modified_secs: 0,
            icon: None,
        }
    }

    #[test]
    fn test_partition_respects_pinned_order_and_limit() {
        let items = vec![
            make_item("Alpha", r"C:\Desktop\Alpha.lnk", ItemCategory::App),
            make_item("Beta", r"C:\Desktop\Beta.txt", ItemCategory::File),
            make_item("Gamma", r"C:\Desktop\Gamma", ItemCategory::Folder),
            make_item("Delta", r"C:\Desktop\Delta.lnk", ItemCategory::App),
            make_item("Epsilon", r"C:\Desktop\Epsilon.lnk", ItemCategory::App),
        ];

        let mut cfg = AppConfig::default();
        cfg.max_dock_items = 3;
        cfg.pin_item(r"C:\Desktop\Gamma");
        cfg.pin_item(r"C:\Desktop\Missing.lnk");
        cfg.pin_item(r"C:\Desktop\Beta.txt");
        cfg.record_launch(r"C:\Desktop\Epsilon.lnk");
        cfg.record_launch(r"C:\Desktop\Epsilon.lnk");

        let (dock, drawer) = partition_items(&items, &cfg);
        assert_eq!(dock, vec![2, 1, 4]); // Gamma, Beta (pinned order), then Epsilon (most used)
        assert_eq!(drawer, vec![0, 3]); // Alpha, Delta sorted alphabetically
    }

    #[test]
    fn test_partition_fills_by_usage_then_apps() {
        let items = vec![
            make_item("Notes", r"C:\Desktop\Notes.txt", ItemCategory::File),
            make_item("Docs", r"C:\Desktop\Docs", ItemCategory::Folder),
            make_item("ZApp", r"C:\Desktop\ZApp.lnk", ItemCategory::App),
            make_item("AApp", r"C:\Desktop\AApp.lnk", ItemCategory::App),
        ];

        let mut cfg = AppConfig::default();
        cfg.max_dock_items = 2;
        cfg.record_launch(r"C:\Desktop\Notes.txt");

        let (dock, drawer) = partition_items(&items, &cfg);
        assert_eq!(dock, vec![0, 3]); // Notes (usage 1), then AApp (App beats Folder/File)
        assert_eq!(drawer, vec![2, 1]); // ZApp (App), then Docs (Folder)
    }

    #[test]
    fn test_pin_unpin_and_move() {
        let mut cfg = AppConfig::default();
        cfg.pin_item("A");
        cfg.pin_item("B");
        cfg.pin_item("C");
        cfg.pin_item("a"); // duplicate ignored
        assert_eq!(cfg.pinned_paths, vec!["a", "b", "c"]);

        assert!(cfg.move_pinned("c", -1));
        assert_eq!(cfg.pinned_paths, vec!["a", "c", "b"]);
        assert!(!cfg.move_pinned("a", -1));
        assert!(cfg.move_pinned("a", 1));
        assert_eq!(cfg.pinned_paths, vec!["c", "a", "b"]);

        cfg.unpin_item("A");
        assert_eq!(cfg.pinned_paths, vec!["c", "b"]);
        assert!(!cfg.is_pinned("a"));
        assert!(cfg.is_pinned("B"));
    }

    #[test]
    fn test_config_json_roundtrip() {
        let mut cfg = AppConfig::default();
        cfg.max_dock_items = 10;
        cfg.hide_native_icons = false;
        cfg.always_on_top = false;
        cfg.theme = ThemeMode::LightGlass;
        cfg.pin_item(r"C:\Users\Test\Desktop\App.lnk");
        cfg.record_launch(r"C:\Users\Test\Desktop\App.lnk");

        let json = serde_json::to_string(&cfg).expect("serialize");
        let parsed: AppConfig = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed.max_dock_items, 10);
        assert!(!parsed.hide_native_icons);
        assert!(!parsed.always_on_top);
        assert_eq!(parsed.theme, ThemeMode::LightGlass);
        assert!(parsed.is_pinned(r"C:\Users\Test\Desktop\App.lnk"));
        assert_eq!(parsed.usage_of(r"C:\Users\Test\Desktop\App.lnk"), 1);
    }
}
