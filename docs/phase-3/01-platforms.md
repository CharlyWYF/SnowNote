# Phase 3.0 · 双平台功能差异

审计基线为 feature/macos-notes 的 262fc98 加工作区中的 macOS 缩放和菜单栏图标改动，包含未跟踪的 assets/status-macos.svg。以下路径均相对仓库根目录。两端共用实现只表示代码复用。Windows 本轮未运行，macOS 自检范围见[验证记录](02-architecture.md)。

| 场景 | Windows | macOS | 判断与依据 |
|---|---|---|---|
| 正文（所见即所得）、工具栏 | 共用 GPUI | 共用 GPUI，自动保存、失焦保持排版和工具栏通过自检 | src/view/rich.rs、view/editor_body.rs、view/toolbar.rs。候选词、快捷键及跨窗口切换待实测；真实中文输入法与鼠标仍未验证 |
| 图片 | Win32 剪贴板 | NSPasteboard，含 TIFF 转 PNG | 共用 src/attachments.rs。插入与另存通过 Mac 自检，系统截图粘贴、拖入多图需两端验证 |
| 置顶、透明度、颜色 | Win32 窗口层级 | AppKit 窗口层级 | src/view.rs、view/palette.rs 和各端窗口实现。需检查恢复及全屏覆盖 |
| 左右上贴边 | 将原贴边方向传入 snap | 传 None | src/docking.rs、platform/windows/mod.rs、platform/macos/dock.rs。同边再次拖至距边 7 个本机单位时，Windows 解除吸附，Mac 保持。阈值分别为 6 和 12 |
| 缩放 | 四边四角，排除吸附侧 | 左右、底边和两底角，未排除吸附侧 | Windows resize_edge_at 与 src/view.rs。Mac 顶部没有手柄。先核验贴边侧拖动是否回跳 |
| 位置恢复 | Win32 工作区 | 按最大重叠选择 visibleFrame 并限位 | 共用 Note.rect 和 edge，坐标单位及原点不同。拔屏、唤醒和缩放切换待测 |
| 常驻入口 | 托盘左键显示、右键菜单 | 模板图标和系统菜单 | platform/windows/tray.rs、platform/macos/menu.rs。保留各自交互 |
| 外部打开 TXT | 注册打开方式，运行中可转发 | 菜单和启动参数可用，第二实例遇目录锁退出 | windows/shell_files.rs、macos/menu.rs、packaging/macos/Info.plist。缺 Finder 文档声明及运行中打开事件接收 |
| 快捷键、登录启动 | 未发现系统级热键或登录项 | ⌘N/O/Q 为应用内绑定，未发现登录项 | 不计为移植回归。按产品需求排期 |
| 文件与迁移 | %LOCALAPPDATA%\\Snownote | ~/Library/Application Support/SnowNote | TXT 为 UTF-8，保留 BOM 和统一的 CRLF 或 LF。混合行尾会统一。复制 TXT 时保持同级 SnowNote-images 相对结构，notes.json 含本机路径和位置，不宜跨机覆盖 |
| 分发 | build.ps1 与 NSIS | bundle.sh 生成本地签名的调试包 | 已从 ICO 转 ICNS。没有验证正式签名、公证或 Intel 运行 |

## 双端桌面回归单

用临时文件和独立测试账户。每次记录构建、系统、显示缩放、操作与结果。下列项目目前均待真实桌面回归。

1. 打开两张便签，切换中文输入法，候选期间切窗再提交。检查正文、富文本排版和重开后的 TXT 一致，快捷键不截断组合输入。
2. 三侧分别收起，切到其他应用，经过原位置再移入窄条。仅窄条触发展开，正文立即显示，按钮有悬停反馈，点击可输入。两侧缩放后重启检查宽度。
3. 在不同缩放的副屏贴边、拔屏、睡眠唤醒、切全屏及 Spaces，切换 Dock 和菜单栏自动隐藏。窗口可找回，置顶和透明度符合保存值。
4. 浅色和深色菜单栏检查图标。关闭最后一张后从常驻菜单重开。检查系统截图、文件拖入及另存到空目录后离线检查图片显示。
5. 用新进程和已运行进程分别打开同一 TXT 两次。Windows 应定位已有便签。Mac 先测菜单路径，Finder 路径待实现。
