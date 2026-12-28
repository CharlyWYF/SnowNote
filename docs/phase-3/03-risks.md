# Phase 3.0 · 数据与性能风险

## 数据保护

已有保护包括同目录临时文件、写入后 sync_all 和 persist 替换、新建与重命名禁止覆盖、索引解析失败时停止启动、普通退出先检查 flush。对应 src/storage/files.rs、storage.rs、app.rs。原子替换不能判断用户读取之后文件是否被其他程序修改。

| 编号 | 证据与风险 | 对应代码 |
|---|---|---|
| D1 | **存储层已复现**。旧编辑会覆盖外部更新。外部删除后自动保存还可能重新创建文件 | src/view/files.rs 的 save_current、src/storage.rs 的 Note::save_text、src/storage/files.rs 的 write |
| D2 | **路径与写入原语已复现**。打开时比较规范路径，另存为只比较 PathBuf。两个路径可能绕过便签占用检查。系统对话框是否保留别名尚未验证 | src/storage.rs 的 create_in、src/app.rs 的 Picked(Some(id), Some(path))、src/view/files.rs 的 export_to |
| D3 | **源码风险**。Command::Quit 会在写入失败时中止。macOS on_app_quit 使用 try_borrow_mut，借用失败可跳过整轮保存，成功借用也未处理 flush 的布尔结果。系统终止时可能丢失最后编辑 | src/app.rs 的 Quit 与 on_app_quit。普通退出自检没有覆盖系统终止 |
| D4 | **源码风险**。索引解析失败会保护原文件但阻止启动。正文、附件和索引分步落盘，跨目录另存中断可能留下孤立附件。重命名后索引写失败可能保留旧路径 | src/storage.rs 的 load_in、src/app.rs 的 persist、src/attachments.rs 的 copy_for_export |
| D5 | **待验证**。普通输入延时约 500 ms，持续输入按 3 秒上限调度。组合输入分支取消保存任务。进程意外终止时不能保证未提交内容已写盘 | src/view.rs 输入变更订阅。测试组合输入取消、提交、切窗和关闭 |

### 临时目录复现实验

本轮用一次性 Rust 集成测试调用仓库实际存储接口，未接触用户便签。以下记录当前危险行为，修复时应把断言改为验证数据受保护。

1. D1 新建 a.txt，写入 base。调用 Format::read，保存返回的格式和正文。以该路径构造 Note，其他字段默认。用 std::fs::write 写入 external，再调用 Note::save_text 写入读取内容加 -local。返回成功，实际读回 base-local，external 已消失。
2. D2 在同一临时目录创建 other 子目录。比较 a.txt 与 other/../a.txt，路径值不同，canonicalize 结果相同。对后一路径调用 storage::write 写入 other-note，原文件读回 other-note。此实验仅模拟路径比较和写入，未通过系统对话框。
3. D3 至 D5 的后续故障注入使用临时目录与可控失败的写入接口，禁止在真实数据目录破坏索引或强制终止日用实例。

## 性能风险与测量方案

以下是代码推断，尚无 CPU、内存或帧时间基准。

| 热点 | 机制 | 首次测量 |
|---|---|---|
| 空闲唤醒 | src/platform/macos/mod.rs 的 watch 在有受监视窗口时约每 40 ms 扫描一次，否则约 200 ms。拖动时另有 12 ms 定时器 | 正常运行模式对比仅菜单、普通窗口、贴边收起。记录平均 CPU、唤醒次数和悬停延迟 |
| 编辑卡顿 | src/view.rs 的定时任务回到视图执行同步写入。Changed 触发 sync 和 persist，后者还会重建 Mac 菜单、序列化整个索引并同步写盘 | 分开记录正文写入、索引写入、菜单更新耗时及次数，比较普通和大文件连续输入 |
| 图片峰值 | src/platform/macos/pasteboard.rs 中图片解码转 PNG，src/attachments.rs 在另存时解析正文并比较或复制附件 | 纯文本与多张大图分别记录峰值和关闭后驻留内存、主线程停顿 |

使用同机同屏幕刷新率的发布构建和隔离测试账户，记录系统版本、硬件、提交与编译配置。每组 1、10、30 张便签，预热 30 秒，采样 60 秒，重复 3 次。分别记录中位数及范围。冷启动单独测进程启动至首张可编辑窗口，动画采集帧时间 P95。Mac 用 Instruments，Windows 用 WPR/WPA。先建立基线再定预算，避免根据定时器间隔直接推算 CPU。
