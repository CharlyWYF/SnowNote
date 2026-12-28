# Phase 3.0 · 架构与技术债

**建议保留单仓库、共享库与桌面二进制的现有边界。** 目前最需要统一的是文件身份、保存失败处理和回归验证。没有足够证据支持拆成多个 crate 或重写 GPUI 视图。

| 边界 | 现状 | 建议 |
|---|---|---|
| src/lib.rs、storage.rs、storage/files.rs | 共用正文、索引、格式与附件。按平台选择目录和禁止覆盖式移动 | 保留平台文件原语。集中管理文件身份与加载时版本，供打开、自动保存、重命名和另存使用 |
| src/app.rs | AppState::handle 同时处理对话框、窗口、保存、菜单和退出。普通退出与 Mac 系统退出有两套保存逻辑 | 先提取可测试的保存结果与恢复策略。系统退出不能假设允许取消 |
| src/view.rs、view/files.rs、view/motion.rs | Panel 管理输入、延时保存和绘制，另有 Book.notes 与 live 视图副本 | 测试写入失败时 dirty、路径和索引一致性，再缩小同步范围。保留已验证的动画和命中逻辑 |
| src/platform | AppKit 与 Win32 各自处理窗口生命周期、剪贴板、托盘、单实例 | 保留原生实现。将是否使用上一次吸附方向写成明确测试，避免扩大统一接口 |
| 构建与交付 | Cargo.toml 和 installer/SnowNote.nsi 为 1.0.0，Info.plist 为 1.1.0，脚本使用调试二进制和临时签名 | 发布前明确版本来源及构建号，校验安装包元数据。保留本地开发包流程 |

## 验证记录

基线见[功能表](01-platforms.md)。Apple Silicon，Rust 1.101.0。下表是本地结果。

| 命令 | 结果 |
|---|---|
| cargo fmt --all -- --check | 通过 |
| cargo test --locked --all-targets | 31 项共享测试、10 项 Mac 端测试通过 |
| cargo clippy --locked --offline --all-targets -- -D warnings | 通过。依赖仍报告 vendor/image 的未使用代码及 block 0.1.6、proc-macro-error2 2.0.1 的未来兼容警告 |
| packaging/macos/bundle.sh | 构建、plist 和本地签名校验通过 |
| target/SnowNote.app/Contents/MacOS/SnowNote --smoke | 隔离目录通过。覆盖双窗口保存、WYSIWYG 文本的保存与恢复、关闭恢复、三侧动画及尺寸、响应者和命中检查、附件另存、退出前保存 |
| cargo check --locked --offline --target x86_64-pc-windows-msvc --all-targets | 未完成。ring 0.17.14 的 C 编译找不到目标 assert.h，尚无法判定 Windows 应用编译结果 |

.github/workflows/ci.yml 已对 push 和 PR 运行 macos-latest 与 windows-latest 的格式、Clippy、测试和构建。本地工作区尚不等于远端提交，未核验该版本的远端结果。CI 未运行 GUI 自检。src/platform/macos/menu.rs 的 configure 在测试模式跳过 watch，src/app/smoke.rs 用 smoke_edit 直接设置编辑值，因此自检通过无法证明真实鼠标悬停、中文输入或空闲功耗正常。
