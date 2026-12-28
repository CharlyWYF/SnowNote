# SnowNote

SnowNote 是一款使用 Rust 和 GPUI 开发的桌面便签。

## 跨平台开发分支

Windows 与 macOS 现在共用编辑器、Markdown 预览、图片附件、自动保存与多窗口管理。macOS 版处于本地开发测试阶段，下方 1.0 发布说明适用于 Windows。

[Phase 3.0 技术审计与任务清单](docs/phase-3/04-backlog.md)

### macOS 使用

- 从菜单栏的雪花图标新建便签、打开 TXT、显示全部便签、选择强调色或退出。关闭最后一张便签后，菜单栏仍可使用。
- 点击正文编辑，切换窗口后显示 Markdown 预览。停止输入约半秒后自动保存。将图片拖入正文，或使用编辑工具栏插入图片。
- 拖动标题区域贴靠屏幕左、右或上边缘。移入窄条展开，移出便签收起。双击标题可以重命名，拖动底部可调整大小。
- 应用获得焦点时可以使用 ⌘N、⌘O、⌘Q。关闭已保存的便签不会删除文件，可通过「打开 TXT…」重新打开。
- 新便签保存到 `~/Library/Application Support/SnowNote/`。**打开已有 TXT 会自动写回原文件，测试时建议使用副本。** 图片保存在 TXT 同级的 `SnowNote-images` 目录。

### macOS 开发

在 Apple Silicon Mac 上安装 Rust stable 和 Xcode Command Line Tools。在仓库根目录执行以下命令。GPUI 0.2.2 在 macOS 上使用运行时 Metal 着色器编译。

```sh
cargo run --locked
cargo run --locked -- --smoke
```

第一条命令启动应用。第二条命令在临时目录中运行双窗口自检，覆盖菜单新建、编辑、自动保存、预览、恢复、贴边尺寸、图片导出和退出前保存。出现 `SMOKE PASS` 后自行退出。自检需要已登录的图形桌面。

用以下命令构建和运行本地开发包。生成的应用使用本机临时签名，未经过 Developer ID 签名或公证。

```sh
./packaging/macos/bundle.sh
open target/SnowNote.app
```

手动回归时分别在便签有焦点和失焦时测试，鼠标经过旧窗口区域应保持折叠，移入窄条应直接显示完整内容。

### 代码边界与验证

- `src/lib.rs` 导出存储、附件、Markdown 格式操作和贴边判断。共享算法使用窗口到工作区边界的有符号距离，由各平台转换坐标。
- `src/platform/windows/` 封装 Win32 窗口、菜单、文件关联、剪贴板和提示。现有应用调度在 `src/app.rs`，便签 UI 在 `src/view.rs` 与 `src/view/`，两个平台共用。
- `src/platform/macos/` 管理 AppKit 窗口和菜单栏。调整窗口大小时应在 GPUI 更新回调释放后调用 AppKit，避免失焦时渲染尺寸滞后。`prototypes/macos/bundle.sh` 仍可构建本地原型包。
- 存储层沿用 Windows 的 `%LOCALAPPDATA%\Snownote` 和整数形式的贴边字段。macOS 数据目录为 `~/Library/Application Support/SnowNote`。两端重命名均禁止覆盖已有目标文件。配置中的路径仍为本机路径。

在两个平台运行 `cargo fmt --all -- --check`、`cargo clippy --locked --all-targets` 和 `cargo test --locked --all-targets`。测试使用临时目录。GitHub Actions 在 Windows 和 macOS 分别执行检查、测试和构建。图形交互仍需桌面回归。

## 发布

在 [GitHub Releases](https://github.com/CharlyWYF/SnowNote/releases/latest) 下载 `SnowNoteSetup.exe` 安装包或 `SnowNote.exe` 绿色版。安装包支持覆盖更新，绿色版可直接运行。便签和设置保存在当前用户的数据目录。

## 构建

需要 Rust 1.93 或更新的 MSVC 工具链、Visual Studio 2022 Build Tools 的「使用 C++ 的桌面开发」工作负载和 Windows 10/11 SDK。首次构建需要联网下载依赖。

在项目目录的 PowerShell 里执行 `.\build.ps1`，或在 x64 Native Tools 命令行中执行 `cargo build --release --locked`。生成文件位于 `target\release\SnowNote.exe`。请只运行一个实例。

使用 NSIS 3 打包时，将发布构建复制到 `dist\SnowNote.exe`，再运行 `.\installer\build.ps1`。也可以使用 `-Executable` 指定构建产物。生成的 `SnowNoteSetup.exe` 安装到当前用户的程序目录。再次运行安装包即可覆盖更新，便签与设置保存在独立的数据目录。

## 操作

- 第一次启动会创建空便签。鼠标移入时顶部显示新建、打开、另存为、底色、置顶和关闭按钮。拖动顶部留白可移动便签。
- 双击顶部文件名可重命名 TXT。输入框失焦后自动保存，也可按回车确认，按 Esc 取消。新建便签有内容后才保存，并默认用第一行命名。
- 拖动便签到屏幕顶部、左侧或右侧并松开，便签收成窄条。悬停展开，鼠标离开窗口后收起。把便签拖离屏幕边缘即可解除贴靠。
- 点击正文编辑，切换到其他窗口后查看排版。预览支持常用 Markdown 和 GFM 语法，包括标题、加粗、斜体、删除线、列表、引用、代码、链接、表格、脚注和分割线。点击预览中的任务复选框可切换完成状态。底部格式栏只在编辑时显示。加粗、斜体、删除线和行内代码优先作用于选中文字，其余格式按光标所在行处理。
- 用底部工具栏选择图片，也可以用 Ctrl+V、右键粘贴或把图片文件拖进便签。插入的图片保存在 TXT 旁的 `SnowNote-images` 文件夹，另存为时会一并复制。网络图片显示为可点击的链接。
- 左键单击托盘图标会展开并临时置顶所有已打开的便签，约四秒后恢复正常层级。右键打开托盘菜单。
- 托盘的「便签列表」只显示打开的便签，包括贴边收起的便签。关闭后可通过「打开 TXT…」重新打开保存的文件。退出应用请使用「退出 SnowNote」。
- 运行 SnowNote 后，可以在资源管理器右键单击 TXT，选择「打开方式」中的 SnowNote。要改为双击打开，在 Windows 的「打开方式」对话框中选择 SnowNote 并设为默认。

## 文件与风险

正文为 UTF-8 TXT。新建便签保存在 `%LOCALAPPDATA%\Snownote`，同目录的 `notes.json` 保存窗口信息及文件路径。另存为后关联新路径，保留原文件。

**打开已有文件后会自动写回，可能覆盖其他程序的修改。** 建议首次体验使用副本。停止输入约 500 毫秒后保存，连续输入约 3 秒保存一次。保存失败时保留窗口，请另存到可写位置。暂不支持 UTF-16 或 GBK。

## 图标

界面图标及应用图标中的便签与雪花图形来自 [Kubai Icons](https://icons.kubai.design/zh/)，采用 MIT 许可证。版权与许可见 [assets/kubai/LICENSE](assets/kubai/LICENSE)。
