# SnowNote

SnowNote 1.0 是一款使用 Rust、GPUI 和 Win32 的 Windows x64 桌面便签。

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
