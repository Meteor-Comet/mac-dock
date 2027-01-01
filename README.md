# mac-dock

一个使用 **Rust + 原生 Win32 + Direct2D / DirectWrite** 编写的超轻量 Windows 桌面图标 Dock 与「更多」展开面板工具，类似 macOS 底部居中布局。

## 特性
- **底部居中磨砂 Dock 栏**：默认展示 8 个最常用或已固定的桌面图标，支持平滑余弦曲线悬停放大、悬浮文字气泡与点击弹跳。
- **「更多」展开抽屉**：右侧 3×3 九宫格按钮带剩余数量角标，点击向上展开剩余全部桌面图标。
  - 实时中英文搜索（输入即搜、回车启动首项、Esc 清空/关闭）
  - 分类筛选：`全部` / `应用` / `文件夹` / `文件`
  - 滚轮与半透明滚动条、按需懒加载图标、关闭时自动释放离屏位图缓存
- **极致轻量**：无 Electron / WebView / Qt / 内置字体依赖，Release 单文件约 **409 KB**；空闲时动画定时器自动停止，CPU 占用 0%。
- **安全隐藏系统桌面图标**：运行期间自动隐藏原生 `SysListView32` 图标，正常退出、`WM_ENDSESSION` 及 panic 时均自动恢复；桌面模式下支持 `Win+D` 回到桌面保持 Dock 可见。
- **系统托盘与持久化配置**：配置保存于 `%APPDATA%\MacDesktopDock\config.json`，支持切换：
  - 隐藏/显示系统原生桌面图标
  - 总是置顶（Dock 模式）/ 桌面模式
  - 开机自动启动（写入 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，免管理员权限）
  - 常用栏显示数量（6 / 8 / 10 / 12）
  - 深色磨砂 / 浅色磨砂主题

## 项目结构
- `src/main.rs`：单实例互斥、DPI 感知、panic 恢复钩子、桌面变化监听与按需图标加载
- `src/dock.rs`：底部 Dock 窗口、悬停放大动画、点击与右键菜单
- `src/drawer.rs`：「更多」展开抽屉、实时搜索、分类筛选、滚动与固定菜单
- `src/desktop.rs`：用户桌面与公共桌面扫描、`SHIL_EXTRALARGE` 透明图标提取、原生图标显示控制
- `src/renderer.rs`：Direct2D / DirectWrite 分层窗口渲染与主题配色
- `src/config.rs`：配置读写、常用项排序与固定项管理
- `src/tray.rs`：动态生成系统托盘图标与右键设置菜单

## 构建与测试
```powershell
# 运行单元测试
cargo test

# 构建 Release 可执行文件（生成于 target\release\mac-dock.exe）
cargo build --release
```

## 使用提示
- **启动**：双击 `target\release\mac-dock.exe`；已运行时再次运行会直接切换「更多」面板。
- **固定与排序**：在 Dock 右键图标可固定/取消固定、左右调整顺序或打开文件位置；在「更多」面板右键图标可固定到下方常用栏。
- **开机自启**：右键托盘图标勾选「开机自动启动」即可（也支持启动参数 `--enable-autostart` / `--disable-autostart`）。

## 开源协议
本项目基于 [MIT License](LICENSE) 开源。
