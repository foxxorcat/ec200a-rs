# EC200A-CNHA 开发与调试工具链评估

本报告针对 BETA0002 包内的 BETA0905 OSLO。两份原厂 Dump 对应 `4721b65` 的 `net_demo`，刷后周期 PING 验收使用 `f77ecf0` 的 `periph_demo`。RNDIS 验收见 [网络 ABI](../net/net_abi.md) 和 [网络管理与防火墙](../net/net_firewall_abi.md)。主机统一使用 `ec200a-cli`，本报告中的真机验收均在 Windows 上完成。§1.4 记录全包下载和刷前刷后对照，§4.3.4 给出两次原厂 Dump 的实测数据，§3.5.2 核对 ThreadX 任务与源码回溯。

**[核]** 表示本机原始字节、反汇编、源码、手册或标明来源的日志与离线试验直接支持。**[推]** 表示由这些证据推导的工程判断和拟议方案。**[未]** 表示缺少器件资料、运行态数据或实机验证。固定地址均限本版，区间右端不含，Thumb 函数按指令地址列出。

| 要决定的事 | 结论 | 还缺的关键证据 |
|---|---|---|
| [命令行刷机](../../tools/ec200a-cli/src/flash.rs) | [核] 五包离线预检通过。`net_demo` 全包下载后独立核对联网、RNDIS 与 APP 测试槽。`periph_demo` 全包下载后 `f9142b8` 周期探测第 2 次发送后成功，见 §1.4 | [未] 各分区逐字节变化，以及其他主机和应用上的启动时间分布 |
| 只更新 APP | [核] 现有工具可替换整包内的 APP。BLF 另启用了地址 0 起的擦除区。[推] 当前缺少安全生成和下发 APP-only 刷写包的依据 | [未] 厂商单分区模式及主机与目标侧都只改 APP 的证据 |
| 用 J-Link 接开发板 | [核] 可定位 MFPR 和调试 UART。五根 JTAG 信号均无可据以接线的映射 | [未] 芯片 pad 复用表、模组走线、调试授权、TAP/DAP 拓扑 |
| [线程栈高水位](#stacks) | [核] 两份快照各 187 线程，184 个栈可估算峰值，配对 ELF 识别 3 个 APP 入口 | [未] 最坏栈深。2 个零前缀风险和 1 个未导出栈保留未知值 |
| [离线 GDB](../../tools/ec200a-cli/src/gdb.rs) | [核] Rust CLI 用本板样本列出 187 个 ThreadX 任务，186 个有寄存器上下文。`--ramdump` 和 `--elf` 自动载入七处已核验的 OSLO 调用帧信息后，三个 APP 线程可回溯到 Rust 源码 | [未] 通用 OSLO 展开信息及未导出的 `tcpip_th` 栈。仅配 APP ELF 时 `bt` 在 OSLO 停止 |
| [原厂 Dump](../../tools/ec200a-cli/src/ymodem.rs) | [核] Rust `serialport` 经 `2C7C:6000` 收齐 21 个文件，共 37,698,437 B。受控 ASSERT 后自动恢复 `2C7C:6005`、联网、PONG 和 `dumpcfg=1/1/0` | [未] 持久配置逐字节比对、冷启动和其他异常路径 |
| 能否删除 `crash.rs` | [推] **保留可选 `crash`**。默认自动复位不写 EE 文件，OSLO 在 `rust_main` 前已消费旧记录。人工开发台可优先使用原厂 Dump，详见 §4.3.6 | [未] 缺少与入口 ASSERT 等价且无人值守可回收的原厂记录 |
| 任务级断点、单步 | [核] 现有异常路径有 fatal 和自旋分支。[推] 先做 APP 协作式暂停点 | [未] Monitor Debug 的授权、调试事件分派和安全返回协议 |

## 1. 命令行刷机与 APP 增量边界

<a id="windows-主机工具-ec200a-cli"></a>

### 主机工具 ec200a-cli

[核] [独立 Cargo 包](../../tools/ec200a-cli/) 提供 `init`、`new`、`doctor`、`build`、`size`、`flash`、[`fota`](#fota-cli)、`monitor`、`ramdump`、`stacks` 和 `gdb` 子命令。`workspace.exclude` 将 CLI 与根工作区隔离。根工作区的三个固件库和五个示例使用 `armv7r-none-eabi`，`ec200a-macros` 由主机编译。主机包自带 `[workspace]`、锁文件和 `.cargo/config.toml`，在该目录执行 Cargo 会选 `host-tuple`。从根目录执行 `cargo ec200a` 会自动选用 `--target host-tuple`。直接传主机包清单给 Cargo 时需显式指定该目标。仓库内测试数据和主机缓存写入已忽略的 `tools/scratch/` 与 `tools/ec200a-cli/target/`。外部项目测试使用仓库外的临时目录。

<a id="sdk-mode"></a>

#### 安装版与仓内开发

**推荐安装版**。在 SDK 仓库外执行，无需手动克隆。首次安装和初始化通常需要联网。已有缓存时可按[离线准备](quickstart.md#离线准备)操作。

```text
cargo install --git https://github.com/foxxorcat/ec200a-rs.git --locked ec200a-cli
ec200a-cli init ./my-board --name my-board
cd my-board
ec200a-cli doctor
ec200a-cli build
ec200a-cli flash --dry-run
ec200a-cli size --call-graph
```

**仓内开发**。在 SDK 根目录使用 Cargo 别名，适合同时调整 HAL、模板和打包脚本。

```text
git clone https://github.com/foxxorcat/ec200a-rs.git
cd ec200a-rs
cargo ec200a init ../my-board --name my-board
cargo --offline ec200a doctor
cargo --offline ec200a flash --project ../my-board --build --dry-run
```

[核] [模式选择](../../tools/ec200a-cli/src/sdk.rs)优先检查全局 `--sdk-root DIR`，再从当前目录向上查找 SDK。兼容直接运行仓内 `tools/ec200a-cli/target/` 下的开发版，未指定 `EC200A_HOME` 时它也会查找自身所属仓库。仓内模式 `repo` 直接调用 `tools/build/`，复用 `vendor/` 和 `tools/.venv/`。内置示例 `--example` 只在此模式可用。

[核] 安装版在仓外使用 `standalone`。环境变量 `EC200A_HOME` 可覆盖下列默认值。建议使用持久、仅本人可写的绝对路径。

| 平台 | 默认数据目录 |
|---|---|
| Windows | `%LOCALAPPDATA%\ec200a-rs` |
| Linux | `$XDG_DATA_HOME/ec200a-rs`，未设或非绝对路径时用 `~/.local/share/ec200a-rs` |
| macOS | `~/Library/Application Support/ec200a-rs` |

[核] 目录内的 `vendor/` 保存校验后的本地原厂参考包，`venv/` 在需要时安装 Python 依赖，Windows 下载引擎位于 `tools/swdconsole/`。CLI 编译时内嵌全部模板及 [五份 Python 脚本](../../tools/build/)。独立模式在初始化或构建时按脚本文件名、长度和内容的合并 SHA-256 生成 `scripts/<hash>/`。同一文件系统内先写临时目录，再整体改名。复用前逐文件比对，出现多余文件或字节不符就停止。保留异常目录并将它移出缓存后可重新解包。安装包不携带任何原厂材料。

[核] 独立模式默认从 Git 解析两个 SDK crate，仓内默认使用本地路径。`--sdk-path` 与 `--sdk-url` 等选项只影响新工程的依赖。详见[版本锁定](quickstart.md#pin-sdk)。在应用根目录可省略 `--project`，`build`、`flash` 和 `size` 从当前清单识别唯一二进制目标。

[核] Windows 主机使用 Rust/Cargo 1.97.1 和 `x86_64-pc-windows-gnu`。以下版本取自[独立锁文件](../../tools/ec200a-cli/Cargo.lock)，在本机用已有的 crates.io 缓存和 `--offline --locked` 构建。`build` 和 `flash --build` 共用 [Rust 构建入口](../../tools/ec200a-cli/src/build.rs)，通过独立参数调用 Cargo、objcopy 和 Python，不依赖 PowerShell。实际下载调用本机 SWDConsole，交互回放调用 GNU ARM GDB。

| 直接依赖 | 主机端职责 |
|---|---|
| `clap` 4.6.10、`anyhow` 1.0.105 | derive 生成命令帮助，检查参数范围和互斥关系，保留 GDB 可重复的 `-ex` 写法和失败上下文 |
| `zip` 9.9.0、`crc32fast` 1.5.6、`sha2` 0.11.3 | Store 和 Deflate 读取，成员 CRC32 与包、引擎、镜像和 CFI 指纹的 SHA-256。`zip` 关闭默认功能，仅选 `deflate-flate2-zlib-rs` |
| `serde` 1.0.230、`serde_json` 1.0.154 | 由文件记录和校验结果序列化 `manifest.json`。保留成功与失败字段及 RTI 的 `expected: null` |
| `serialport` 4.10.1、`windows-sys` 0.52.0 | 串口及超时、[SetupAPI 与 Toolhelp](../../tools/ec200a-cli/src/windows.rs) 实例及进程筛选、[ConPTY](../../tools/ec200a-cli/src/flash/conpty.rs) 与子进程。使用支持伪控制台的 Windows 10 1809 或更新版本 |
| `libc` 0.2.192（Unix） | 复用锁文件已有包，用 `sigaction` 安装和恢复监控的 SIGINT 处理器。仅增加 CLI 的直接依赖关系 |
| `anstyle-parse` 1.0.1（Windows） | 跨块解析 VT 输出，过滤 CSI、OSC 等控制序列，按 CR、LF 和光标定位拆行 |
| `tempfile` 3.27.0 | 创建独占刷机暂存目录、GDB 临时命令文件与 CFI 所在目录以及测试目录 |

变更和旧工程迁移见[更新日志](../../CHANGELOG.md)。

<a id="cli-output"></a>

#### 代理与脚本的输出协议

[核] `build` 和 `flash --build` 默认汇总镜像与审计，保留 `BUILD PASS`、预检的 `DRY RUN PASS` 和全包擦除警告。`flash --dry-run` 单独运行时仍列出分区计划。`-v` / `--verbose` 实时显示子进程输出。构建调用 Cargo 时显式关闭颜色。

```text
cargo --offline ec200a build --example bringup --json
cargo --offline ec200a size --example bringup --call-graph --top 1 --json
cargo --offline ec200a flash --example bringup --build --dry-run --json
ec200a-cli init --offline --cache-dir ./cache --json
```

[核] `EC200A_OUTPUT` 接受 `compact`、`json` 或 `verbose`，未设置或留空时默认 `compact`。显式 `--json` 与 `-v` 互斥，任一均覆盖环境变量。未知值报错。AI 代理应分开捕获 stdout 和 stderr，stdout 整体解析为一个 JSON 文档，并独立检查退出码。仓内 `cargo ec200a` 的外层 Cargo 仍可能向 stderr 输出启动信息。

| 命令 | JSON 字段与判读 |
| --- | --- |
| `build` | `ok`、`target`、`app_bin_path`、`app_bin_bytes`、`app_bin_sha256`、`zip_path`、`elapsed_ms`。`checks` 下的 `check_image`、`verify_zip`、`roundtrip` 各含 `passed`、`total`、`failed`。`static_bytes` 与 `max_frame_bytes` 无法测量时为 `null` |
| `size` | `sections`、`static_bytes`、`remaining_bytes` 及 `max_frame_bytes`。`top_frames` 与兼容字段 `frames` 相同。`over_threshold` 包含所有严格超过 `--stack-warn` 的函数。`--call-graph` 增加 `call_graph.max_chain_bytes` 与 `max_chain_flags`，按指定入口或全局最深链统计，`--top 0` 仍保留这些汇总。`+indirect`、`+ffi` 提示存在未计入的间接调用或 OSLO 路径，链深只表示静态下界 |
| `flash` | `status`、`dry_run`、`target`、路径、`engine_checked`、请求参数和全包擦除警告。附加 `--build` 时 `build` 含完整构建结果。`--json` 不改变烧录行为，离线预检必须加 `--dry-run`。实际下载时 `--monitor` 不能与 JSON 同用 |
| `init` / `new` | `init` 报告 `sdk_root`、模式、离线与工具准备参数。创建项目时 `project` 含 `new` 的路径、名称和模板，`preflight` 含离线构建与预检结果。仅准备 SDK 时二者为 `null` |

[核] 失败返回非零。错误文档含 `ok=false`、`stage`、`error`、`failed_checks`、`stderr_tail` 和 `log_path`。构建子进程输出合并记录，失败项单列，尾部剔除通过项和终端控制序列后最多保留 40 行。确认输出目录归属后，构建失败将各阶段原始输出写入该目录的 `build.log`。参数错误、尚未取得安全输出目录或日志无法写入时 `log_path` 为 `null`。日志可能含本机路径，请勿提交。

[核] `doctor`、`stacks`、`fota diff` 和 `fota inspect` 的既有报告字段保留。`doctor` 遇到阻断项仍输出同一份报告并返回非零，按 `summary.fail` 判断。交互命令 `monitor`、`ramdump`、`gdb`、`fota serve`、`fota push` 保留原协议，忽略环境变量的 JSON 偏好，显式 `--json` 在执行前报错。

<a id="diagnostics"></a>

#### 离线诊断与内存分析

```text
cargo --offline ec200a doctor
cargo --offline ec200a doctor --json
cargo --offline ec200a size --example net_demo --call-graph --top 5
cargo --offline ec200a size --example net_demo --call-graph --entry net_demo::net_bg_worker --json
cargo --offline ec200a size --project ../my-board --build --stack-warn 1024 --json
cargo --offline ec200a size --elf dist/bringup/bringup.elf
```

[核] `doctor` 不安装软件、不联网、不枚举串口或启动下载引擎。检查 Rust 版本和宿主、ARM 目标的 `libcore`、objcopy、nm、实际构建用的 Python 与 Capstone / lzma，以及 BETA0002 本地参考包的 SHA-256。工具查找遵循构建命令的环境变量、PATH 和 Rust sysroot。objdump、size、GDB 和[可选差分工具](#fota-cli)缺失仅告警。Windows 另核下载引擎摘要，缺失或不匹配告警，Unix 跳过。只读检查临时目录与 `tools/scratch` 的访问权限，两个位置都不可用时阻断，权限检查不能保证磁盘空间。正常完成检查后，仅 `FAIL` 令退出码非零。首次运行不创建状态目录。JSON 包含 `mode`、`home`、`vendor`、`scripts`、`venv`、`checks` 和 `summary`，详情可能含本机路径，请先脱敏再分享。

[核] Windows 本机默认临时目录访问被拒，备用目录可用，得到 13 PASS、1 WARN、0 FAIL。仅对本轮进程指定可写临时目录后得到 14 PASS。缺少工具时按输出的 `fix` 处理，离线初始化见[准备缓存](quickstart.md#离线准备)。

[核] `size` 三个输入互斥。`--example` 和 `--project` 默认读取现有产物，附加 `--build` 会先完整重建并验证。外部自定义目录用 `--out-dir`。选用仓内示例时，`--json` 结果包含 `example` 名称。`app_bin_bytes` 始终表示相邻 `app.bin` 的文件大小。`--elf` 直接读小端 ARM ELF32，无需厂商包。按分配段地址计算从 `0x07330000` 到最高段末尾的跨度，包括间隙、BSS 和 8 字节对齐。`.keep` 若并入其他输出段只计一次。上限 `0x07470000`，共 1,310,720 B。剩余值只描述 APP 地址空间。相邻 `app.bin` 仅报文件长度，手动传 ELF 时请自行确认二者配套。

[核] [栈帧解码](../../tools/ec200a-cli/src/size/prologue.rs)使用有长度的函数符号，识别入口连续的 `push`、`stmdb sp!`、`vpush`、保存单寄存器及 `sub sp` 系列立即数，遇到未知指令或分支即停止。稳定版 Rust 即可，nm 只辅助显示符号名。无符号时告警。默认列前 20 项，`--top 0` 关闭排行榜，仍保留指定或自动识别的入口。`--stack-warn` 对**全部**已识别函数统计严格大于阈值的数量，默认 1,024 B。**这是单函数静态帧下界**，不含后段或动态分配。阈值只针对单帧。

[核] `--call-graph` 另列 `rust_main`、`spawn_task!` 生成的 `__ec200a_trampoline`、旧镜像的 `net_bg_worker` 和名称以 `_entry` 结尾的候选入口。异步主任务的 `poll` 通过函数指针调度，单列为入口，不虚构从 `rust_main` 出发的直接调用。全局榜以每个有长度的函数为起点，列出最深的 N 条链。可用 `--entry` 指定一个完整符号名或 `0x` 开头的函数地址。可用 ELF 中的原名，找到 `llvm-nm` 时也可用还原后的名称。找不到有长度的函数、名称有歧义时会报错。指定入口后不再列全局链榜。`--json` 在原有结果外增加 `call_graph.entries` 和 `call_graph.deepest`，每项含 `total_bytes`、`flags` 和 `path`。路径节点给出 `name/address/bytes`，除起点外还给出 `via` 和 `call_site`，可用 `llvm-objdump -dC` 复核。

[核] [分支解码器](../../tools/ec200a-cli/src/size/branch.rs)按 ARM ELF 映射符号区分 ARM、Thumb 和数据池。`BL` / 立即数 `BLX` 普通调用显示为 `->`，累加调用者帧与被调链。跨函数 `B` / `B.W` 按尾跳显示为 `=>`，取两者较大值，避免重复计入已释放的帧。[调用图](../../tools/ec200a-cli/src/size/graph.rs)对并列分支取最大值，递归回边截断。标记汇总该起点所有可达分支，包括未进入所示最长路径的分支。

| 标记 | [核] 停止追踪的原因 |
|---|---|
| `+indirect` | 寄存器调用、非返回的寄存器跳转或经表加载 PC，目标未知 |
| `+ffi` | 直接进入 BETA0905 代码区，或经已识别的 `movw/movt`、PC 相对加载跳板进入 OSLO |
| `+cycle` | 遇到递归环，不重复累加。环内截断位置可能随所选起点变化 |
| `+unresolved` | 目标没有匹配的函数入口，也无法按已知跳板解析 |

[推] 把这些数字当作**静态可观测下界**来排查大帧。它们只累计已识别的开销，不能证明分支组合实际可达，也不能为任务栈定上限。Embassy 通过函数指针调度，`rust_main` 可能看不到任务的 `poll`，应同时检查全局链榜。[未] 间接目标、OSLO 内部、递归次数、中断栈和运行时高水位都需另行评估。

[核] Windows Rust 1.97.1，Release LTO，外部模板包名 `board-demo`。九项的静态边界均与 `llvm-nm` 读出的 `__heap_start` 一致。[本地回归](../../tools/ec200a-cli/tests/diagnostics.rs)的 `release_stack_budgets` 用 `--stack-warn 1023` 检查五应用单帧均小于 1,024 B，并核对五个宏入口、三个异步主任务、两个宏线程及 FFI 标记。每项前五帧和最长链均与 `llvm-objdump -dC` 对照，45 个榜单帧和九条链的 56 处跳转一致。九个目标的最大单帧均小于 1,024 B。单位为 B，符号省略 crate 路径和泛型参数，同帧按入口地址升序排列。五应用摘要见[重建基线](../hal/hal_api.md#如何验证)。

| 目标 | 静态 RAM | 余量 | `app.bin` | 最深链及起点 | 最大五个自身栈帧 |
|---|---:|---:|---:|---|---|
| bringup | 3,376 | 1,307,344 | 1,738 | 184 rust_main | main 144、Console::check_context 24、port3::write_all 24、push_bytes 16、entry0 8 |
| embassy_demo | 16,856 | 1,293,864 | 8,355 | 296 heartbeat_task poll | heartbeat_task poll 144、dispatch 88、u64 Display 80、command_task poll 64、periph::Error Debug 64 |
| os_demo | 13,448 | 1,297,272 | 6,221 | 452 command_task poll | print_stats 256、command_task poll 72、periph::Error Debug 64、Formatter::pad_integral 64、i32 引用 Debug 64 |
| net_demo | 122,128 | 1,188,592 | 55,163 | 3,220 线程 trampoline | firewall 976、run_https 952、shell_task poll 936、nv_job 912、dispatch_line 闭包 856 |
| periph_demo | 69,872 | 1,240,848 | 30,298 | 3,036 command_task poll | dispatch 闭包 888、print_crash_record 864、command_task poll 552、crash::record 448、poll_active PWM 392 |
| sync | 2,504 | 1,308,216 | 1,274 | 152 rust_main | serve 104、Console::check_context 24、port3::write_all 24、Port3 Write::write_all 16、entry0 8 |
| embassy | 13,136 | 1,297,584 | 6,399 | 280 console poll | console poll 80、debug_tuple_field1_finish 72、pad_integral 64、u32 Display 64、i32 引用 Debug 64 |
| bringup-eth | 41,512 | 1,269,208 | 20,245 | 988 rust_main | main 768、set_address 136、read_config 96、PmSnapshot Debug 88、DeviceText::read 88 |
| industrial-node | 86,400 | 1,224,320 | 39,839 | 1,240 线程 trampoline | recover 584、journal 568、https 456、主任务 poll 456、net_reactor_entry 408 |

[核] 用同一分析器复测 `d38bc6b`。迁移后 `bringup` 最深链保持 184 B，`embassy_demo` 从 392 降至 296 B。`os_demo`、`net_demo`、`periph_demo` 分别从 444、3,212、3,028 B 增至 452、3,220、3,036 B。当前网络示例的最深可见链经过旧版双槽 NV 写入，含一次尾跳。

```text
__ec200a_trampoline (8 B) -> net_bg_worker (528 B) -> nv_job (912 B) -> save (672 B) -> scan (672 B)
  -> read (376 B) -> __aeabi_memcpy (8 B) => memcpy (52 B) = 3220 B +indirect +ffi
```

[核] 工业探针的 1,240 B 包含以下异常分支。13 个调用点中，`0x07339EE8` 的 `blne` 指向 `0x07339EF8` 的 `capture`。[未] 尚未在实板触发这一错误分支。

```text
__ec200a_trampoline (8) -> worker (152) -> journal (568) -> save (184) -> Fs::nv (136)
  -> copy_from_slice_impl (0) -> len_mismatch_fail (32) -> panic_fmt (32)
  -> rust_begin_unwind (8) -> capture (72) -> writer (16) -> pending (24)
  -> valid (0) -> checksum (8) = 1240 B +indirect +ffi +cycle
```

[核] 另用[校准样本](../hal/hal_api.md#如何验证)的寄存器数和立即数复算 NV v2 入口 232 B 与 UDP `discard` 168 B。单独链接的同步校准 ELF 中，`nv_frame` 包装器保存 9 个寄存器并减去 276 B，实测 312 B。`scan/read/fetch/decode` 为 88/64/32/40 B，`discard` 为 168 B。优化和包装器不同，勿将单个帧值当作固定 API 成本。

<a id="industrial"></a>

#### 工业节点集成探针

[核] 用 Python 3.11+ 在 SDK 根目录运行 `python -B tools/tests/test_industrial.py`。脚本在仓库外用 `embassy` 模板建项，复制[参考程序](../../tools/tests/industrial_node.rs)、[命令解析器](../../tools/tests/industrial_input.rs)和演示根证书，检查独立锁文件第三方包均来自 SDK。默认退出清理，也可用 `--project ../node-test` 保留新目录，供 `cargo --offline ec200a size --project ../node-test` 检查。`--host-only` 只测命令解析。CLI 仍有三种模板。

[核] 启动开启本次 Panic 捕获并只读检查待处理状态，创建独占控制台和工作线程。后台独占 5,248 B 静态工作区，含 NV v2 1 KiB、Panic 512 B 两档工作区和 TLS 会话空间。阻塞操作被 LTO 合并后，早期 `worker` 单帧为 1,304 B。分离各处理函数后降至 152 B，最终 185 个可分析函数中最大 584 B。自动化检查 `__heap_start`、压缩长度、单帧阈值、工作线程入口与 FFI 标记。镜像 28/28 含 IRQ1 与 SDK1，ZIP 23/23、原包回环 22/22、离线预检通过。

[核] 自动化另查必要符号。OSLO 跳板可能随整组汇编保留，符号存在本身不能证明有调用者。另在本次工业 ELF 上用 Capstone 核对 `b`、`bl` 和 `blx`，确认软下载、NV 写入、喂狗、SPI 初始化、PDP 停拨与重拨、UDP 收包和 TLS 握手均有直接分支。执行器唤醒路径从 `__pender` 分支到 `__ARMv7ABSLongThunk_ql_rtos_semaphore_release`，再由 `bx r12` 切到 Thumb 跳板。五个内置应用均未链接 Rust Panic 捕获函数，工业探针保留了它。`bringup`、`sync` 和 `bringup-eth` 未链接 Embassy 执行器。

[核] `PANIC CHECK` 只读，`PANIC SAVE` 才用 `persist_pending` 写专用双槽并在回读成功后确认。`CONFIG GET` 和 `CONFIG SET <1..3600>` 读写独立的 `node_period`。`ETH SNAP` 只读，`SPI ID` 要求外部 1.8 V 器件、脚 1 软片选和脚 37 悬空。`UDP` 在已有 CID 上做异步 DNS 查询，`TLS` 校验证书和主机名。`RECOVER DEFAULT` 和 `WDT START` 都需要另行确认，窗口 30 秒。前者可能更改共享配置并中断蜂窝，后者监督主任务与工作线程，监督期间禁用维护和软下载。仅在可信本地控制台使用。[未] 整体联调、实际用栈、外部器件响应、断电恢复与看门狗时序均待新板验证。

<a id="fota-cli"></a>

#### 同底座 FOTA 差分、分发与 Port3 验收

[核] [`fota`](../../tools/ec200a-cli/src/fota.rs) 可在仓内和安装版离线使用。仓内将以下 `ec200a-cli` 换成 `cargo --offline ec200a`。准备旧版和新版**完整单层 QFlash ZIP**，例如[探针 A、B 的构建产物](../../tools/tests/fota_ab_probe/README.md)。保留源和目标构建、检查报告与摘要。以下步骤不访问模组，最后一条会启动本机 HTTP 服务，可按 Ctrl+C 退出。

```text
ec200a-cli fota diff --old old.zip --new new.zip --out dist/dfota --tool <adiff.exe> --json
ec200a-cli fota inspect --pkg dist/dfota/package.bin --manifest dist/dfota/manifest.json --json
ec200a-cli fota push --pkg dist/dfota/package.bin --wait-secs 300 --dry-run
ec200a-cli fota serve --pkg dist/dfota/package.bin --bind 127.0.0.1:8080
```

[核] 只有 `diff` 需要外部工具。Windows 只接受 `.exe`，Unix 要求可执行权限。拒绝 `.bat` 和 `.cmd`。`--tool` 优先于 `EC200A_FOTA_TOOL`，两者都指向本机有权使用的官方 `adiff` 可执行文件。`doctor` 和 `doctor --json` 只检查环境变量指定的路径，不运行工具，缺失仅 `WARN`，不阻断构建。`init` 不安装差分工具。禁止提交或分发厂商程序、含底座的 ZIP 和差分产物。[推] 运行前独立核实来源和版本。本机核对过的 QPYcom 4.2.0 中 `adiff.exe` 5.8.9 的 SHA-256 为 `38476837a2485b2c508968dcba97d597d21df7e5f54488843feb9b338309c8ba`，其他工具版本的兼容性[未]验证。

[核] [差分入口](../../tools/ec200a-cli/src/fota/diff.rs)与 `flash` 共用 ZIP 路径、大小、CRC 和 FBF 重建检查，在没有 SDK 参考包的机器上也能比较。按[双包检查](../../tools/tests/test_fota_ab.py)核对成员名称、顺序及内容。仅允许 `app.bin` 和对应的 9,534,100 B FBF 变化。两份 FBF 均重算 `0x1966A0` 起的 `0x60000` B APP 窗口、`0xFF` 填充、`0x1A930` 的四字节对齐长度和 `0x1A948` 的 XOR32。新旧 APP 必须不同。OSLO、`updater.bin`、BLF 及其他成员逐字节相同。

[核] 为防止两个输入同时混入其他底座，另以固定的 BETA0002 参考包去掉内层 `<X>/<X>.bin` 后的 23 项为基准。按中央目录顺序，将成员名原始字节、零字节、单字节压缩方法和解压内容的 32 B SHA-256 串接求摘要。`app.bin` 跳过内容摘要，FBF 先把上述三个可变范围置零。基准值为 `5f5998bb45e56a41e092e00117296a78f311d5e4050441760d1f4fd9bc44f09e`。此项检查不能替代 `build` 的 ARM 镜像和 [ZIP 全量校验](../../tools/build/verify_zip.py)。

[核] 工具仅在 `--out` 下的独占临时目录工作，`old/`、`new/` 保留两个 ZIP 的内层目录及原始 BLF。根目录的差分专用 BLF 以原始副本为起点，将第 1、2、3、9、10、11、12、13、14 项的 `Image_Enable` 从 1 改为 0，保留 CRLF 并在末尾再加一个 CRLF。仅当原始和差分版 BLF 的 SHA-256 分别为 `10ee8858631dc9e9207001c7e32e233a3167a7311737300534ba292b12c8cf0c` 和 `f8d650899817f316df3739e9c8b9bd57693a58db187e26ba737ab01892c6309a` 时直接运行以下参数。不调用批处理，不覆盖现有输出。工具退出 0 仍需生成文件并通过包长和对齐检查。

```text
adiff.exe -f Falcon_EVB_QSPI_Nor_LWG_Only_Nontrusted_PM802_LPDDR2.blf -o old -n new -x dfota_file.bin
```

[核] 输出 `package.bin` 和 `manifest.json`。`len` 为包字节数，`sha256` 为包摘要，`old_app_sha256`、`new_app_sha256` 对应两个 ZIP 内的压缩 `app.bin`，`base_fw` 为 `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905`。`inspect`、`serve` 和 `push` 共用检查，长度与 [HAL Package](../../crates/ec200a-hal/src/fota.rs) 一致，须在 2,056…3,801,088 B 内且按 8 B 对齐。显式 `--manifest` 必须存在，否则自动查找包同目录的 `manifest.json`。清单存在时核对包长、SHA-256、底座、两份 APP 摘要的格式和差异。未提供也未找到清单时，仅报告实测 `len` 和 `sha256`，无法核对原发布值。单凭差分包无法重建 APP 身份，包和清单同时被替换也可能通过检查。**必须从独立可信渠道认证官方清单并核对授权分区、机型和实际运行版本。**

[核] [HTTP 服务](../../tools/ec200a-cli/src/fota/serve.rs)默认 `127.0.0.1:8080`，仅接受 `GET` 和 `HEAD`，固定路径为 `/package.bin` 与 `/manifest.json`，响应带 `Content-Length`。两个资源都取自启动时核对的内存快照。无目录浏览、上传、TLS 或身份认证。[推] `--bind 0.0.0.0:8080` 会暴露到所有 IPv4 接口，仅在隔离网络经授权使用，限制客户端来源，切勿将 HTTP 返回值自身当作信任依据。

[核] [`push`](../../tools/ec200a-cli/src/fota/push.rs) 仅针对[验收探针](../../tools/tests/fota_ab_probe/protocol.rs)的 `FOTA-TEST-A` → `FOTA-TEST-B`。`--dry-run` 使用相同的状态机和模拟应答，不枚举 USB、不开串口、不写设备。**去掉 `--dry-run` 会进入真实写入流程。** 仅在获得单独授权、独占物理 Port3、稳定供电、有备份和恢复途径、已排除待升级项的可恢复样机上执行。需唯一 `2C7C:6005 MI_20`，可加 `--port COMx` 指定必须匹配的端口。检测到 Dump 或多目标时停止。

| [核] 阶段 | 必须满足的条件 |
|---|---|
| 基线与暂存 | `PING`、`VER` 确认 A 和完整 BETA0905 版本。发 `FOTA RECV <len> <sha256>` 后等待设备提示，操作者按独立清单另行确认 `FOTA RECV CONFIRM <len> <sha256>`，才允许截断暂存文件 |
| 传输与校验 | 每个 `READY HEX` 只发一行 `HEX`，每块最多 128 B。末块等 `STAGED FOTA VERIFY` 才发 `FOTA VERIFY` |
| 持久化与复位 | 收到 `#104=0` 后请求 `FOTA COMMIT`，单独确认 `FOTA COMMIT CONFIRM`。收到 `#105=0` 后请求 `FOTA REBOOT`，排空 I/O 并另行确认 `FOTA REBOOT CONFIRM`。探针复位前无额外 ACK |
| 重新上线 | `--wait-secs` 默认 300 秒，覆盖 Port3 消失、原 USB 父设备的 Port3 重新出现、`PING` 和 `VER`。仅 `PING` 可周期重发。须看到 B 且完整底座版本相同 |

[核] 三次确认均要求本机交互终端。看到对应提示后，30 秒内输入当次六位提示码、一个空格和完整确认行。提示码只在本机核对，不发给模组。禁止管道、批量粘贴或远程转发。短写、应答错误、超时或拒绝确认均停止，不重发写入、提交和复位。**#105 可能已经改变介质，返回 0 也不能证明安装成功。** [推] 失败后维持供电，保存现场并按厂商流程只读核对。版本切换后仍需另查 NV、业务健康与冷启动。

[核] Windows 本机经新 CLI 和官方工具离线复现 [A → B 的 5,216 B](../abi/fota_abi.md#ab-board) 及 [bringup → os_demo 的 11,016 B](../abi/fota_abi.md#rust-dfota)，均与原样本逐字节相同。A → B 的 `push --dry-run` 共 41 块。默认测试用[合成 ZIP 与假工具](../../tools/ec200a-cli/src/fota/diff_tests.rs)、[Port3 逐步故障注入](../../tools/ec200a-cli/src/fota/push_tests.rs)和[真实回环 HTTP](../../tools/ec200a-cli/tests/fota.rs)，无需厂商材料。[未] 新 CLI 实机推送、分区擦写范围、断电恢复与回滚。旧板记录只覆盖当时的验收路径。

#### 主机平台与端口选择

| 命令 | Windows | Linux / macOS |
|---|---|---|
| `init`、`new`、`build` | 默认准备 Windows 下载工具，可用 `init --no-flash-tools` 跳过 | `init` 自动跳过 QPYcom 与 SWDConsole。调用 `python3` 和不带 `.exe` 后缀的 LLVM 或 GNU ARM 工具 |
| `flash --dry-run` | 默认同时校验引擎。加 `--no-flash-tools` 时只检查固件和擦除计划 | 自动跳过引擎。两种预检均保留参考包、FBF、BLF、APP、摘要、目录写入和清理检查 |
| 真实 `flash`、`--probe-console`、下载后直接交接 `--monitor` | [Windows 下载路径](../../tools/ec200a-cli/src/flash/windows.rs)使用 SWDConsole 和 ConPTY | 官方引擎仅支持 Windows。在构建、检查固件或访问设备之前拒绝真实下载 |
| [`fota`](#fota-cli) | [核] `diff` 已验证本机官方工具。真实 `push` 要求匹配唯一 Port3 | 纯主机检查、HTTP 和模拟推送使用相同代码。[未] 官方原生工具可用性。真实 `push` 要求系统能识别接口和父设备，`--port` 不能跳过检查 |
| `monitor`、`ramdump` | SetupAPI 选择 `COMx` | [Unix 端口发现](../../tools/ec200a-cli/src/unix.rs)只看系统已经提供的 USB 串口节点。需要相应的驱动和访问权限 |
| `gdb` | 只读 RSP、自动启动 GNU ARM GDB | 同一协议。需要启动外部调试器时可设 `EC200A_GDB` 指向支持 ARM 的 GDB，如 `gdb-multiarch`。独立 RSP 服务不依赖外部 GDB |

[核] [串口适配](../../tools/ec200a-cli/src/platform.rs)使用 `serialport` 4.10.1。Linux 关闭 `libudev`，从 `/sys/class/tty` 查找 USB 或 USB-serial 接口，读取十六进制 `bInterfaceNumber` 和 `busnum`、`devpath`。macOS 通过 IOKit 读取 `bInterfaceNumber`、`locationID` 等属性，自动枚举采用 `/dev/cu.*`，排除重复的 `/dev/tty.*`。系统可能报告数据接口号或缺省属性。自动监控只接受唯一的 `2C7C:6005`、接口号 `0x20` 和可识别的父设备。重连比对 USB 位置及可用的 USB 序列号，不打印该标识。

[核] 自动选口缺少依据时，可在核实端口归属后指定 `monitor --port /dev/ttyUSB3` 或 `monitor --port /dev/cu.usbmodem123`。示例路径需替换，显式选口固定使用该路径，不会跟踪改名。监控在检测到 `2C7C:6000` 时暂停连接，`ramdump --port` 也必须与枚举到的 `2C7C:6000` 匹配。若系统没有加载相应的串口驱动，工具无法识别仅有 USB 设备、没有串口节点的模组。SIGINT 处理器只设置原子退出标志，串口由监控循环释放。

[核] 本地 WSL Debian（x86_64）在临时 SDK 中通过 CLI 全目标检查、Clippy `-D warnings`、26 项单测和 3 项集成测试，包含 SIGINT 退出标志和标准输入输出上的 GDB 回放。另在含空格和中文的目录执行 `new`，以已有 Windows 构建的 `bringup` 验证 Linux 包预检。离线缓存缺少 `unescaper`。仅在临时副本中从 `serialport` 4.10.1 的清单移除这一依赖，其唯一使用点受已关闭的 `libudev` 限制。未修改其源码。此结果不覆盖 CLI 原锁文件的 Linux 构建，[公开 CI](../../.github/workflows/ci.yml) 使用仓库锁文件。

[核] 另用同一 Linux CLI 构建仓库外 `sample-demo`，Rust nightly 从本地源码生成 `armv7r-none-eabi` 的 `core` 与 `alloc`。Linux 上执行交叉编译、objcopy、压缩、打包和离线预检。因缺本机 Linux Capstone，镜像检查通过 `EC200A_PYTHON` 适配到 Windows Python、Capstone 和 LLVM nm。通过 28 项镜像检查、23 项 ZIP 检查、22 项原包回环和 `--dry-run`。[未] 尚未在完整原生 Linux 环境跑通从 `init` 到交付包的全流程。

[未] Linux 和 macOS 的 USB 枚举、真实串口收发、异常重连及 Dump 采集尚未实板验证。macOS 目前仅核对依赖源码和 API，未在该系统编译。后续验收应分别记录实际节点、接口号、自动选口、重连、Ctrl+C 退出后独占打开及 Dump 完整性。

**首次使用。** 安装版运行 `ec200a-cli init`，仓内运行 `cargo ec200a init`。可追加 `../my-board --name my-board` 创建并预检独立工程。详见[快速开始](quickstart.md)。离线初始化指定 `init --offline`，仓内另加 `cargo --offline`，可用 `--cache-dir` 提供[原始下载材料](../../vendor/README.md)。

**离线使用。** 以下第一条命令重建并预检内置示例，`--dry-run` 在设备枚举和启动厂商引擎之前退出。第二条仅在有匹配的私有快照与 ELF 时使用。

```text
cargo --offline ec200a flash --example net_demo --build --dry-run
cargo --offline ec200a gdb --ramdump tools/scratch/rust_ramdump_20261227 --elf dist/net_demo-4721b65/net_demo.elf
```

| 子命令 | [核] 实现范围 | 验收依据 |
|---|---|---|
| [init](../../tools/build/vendor_inputs.py) | 下载时检查长度及 SHA-256，保留内外 ZIP 的压缩流，重建本地参考包。Windows 默认从 QPYcom 只取指定引擎，按需安装本机 Capstone wheel | [离线测试](../../tools/tests/test_vendor_inputs.py)覆盖缺失、损坏、保留已有文件、转换失败和真实缓存复用 |
| [doctor](../../tools/ec200a-cli/src/doctor.rs) | 只读检查主机工具链、输入摘要和目录权限，输出修复建议 | [无厂商测试](../../tools/ec200a-cli/tests/diagnostics.rs)用不含固件的小型目录模拟缺失项 |
| [size](../../tools/ec200a-cli/src/size.rs) | 分析静态 RAM、压缩体积、ARM / Thumb-2 单帧和直接调用链 | [合成 ELF 和阈值测试](../../tools/ec200a-cli/tests/diagnostics.rs)，另见[九个目标的离线核对](#diagnostics) |
| [new / build](../../tools/ec200a-cli/src/project.rs) | [独立项目](quickstart.md)支持 Git 或本地路径依赖和独立锁文件，调用 SDK 打包工具 | [外部集成测试](../../tools/ec200a-cli/tests/project.rs)覆盖 `sync`、`embassy`、`bringup-eth` 模板、中文路径、同名工程隔离、默认和自定义输出及预检 |
| [flash](../../tools/ec200a-cli/src/flash.rs) | [计划解析](../../tools/ec200a-cli/src/flash/plan.rs) 核对原厂文件、APP 填充、13 项校验字与擦除区。实际下载只在 Windows 隔离运行 SWDConsole | §1.3–1.4，下载与应用存活分别判定 |
| [fota](../../tools/ec200a-cli/src/fota.rs) | 官方差分工具调用、验包、只读 HTTP 与 Port3 探针推送 | [同底座差分验收](#fota-cli)，新 CLI 的设备流程仅离线模拟 |
| [monitor](../../tools/ec200a-cli/src/monitor.rs) | 串口双向收发、接收时间戳和日志、重连与 Dump 提示 | [核] [实机自动选口、热复位重连、日志、Ctrl+C 和句柄释放](#accept-demo)。[未] `flash --monitor` 直接交接 |
| [ramdump](../../tools/ec200a-cli/src/ymodem.rs) | 单个 `2C7C:6000`，单 C 握手、CRC16、重复帧和特殊长度，空终帧 ACK 后回读文件并写 `manifest.json` | §4.3.4，Windows 实机接收与自动复位 |
| [stacks](../../tools/ec200a-cli/src/stacks.rs) | 只读分析 ThreadX 栈余量、峰值估计和零余量风险，按配对 ELF 标亮 APP 线程 | [填充与静态调用链对照](#stacks) |
| [gdb](../../tools/ec200a-cli/src/gdb.rs) | [只读 RSP](../../tools/ec200a-cli/src/rsp.rs)、[EE/ThreadX](../../tools/ec200a-cli/src/dump.rs) 与 [CFI](../../tools/ec200a-cli/src/cfi.rs) | §3.5.2，两份实机样本的离线回放 |

**交互监控。** 在线执行 `cargo --offline ec200a monitor --timestamps --log tools/scratch/repl.log --reconnect` 前先创建日志父目录。默认唯一 `2C7C:6005` 的 `MI_20`，115200、8N1、无流控。自动重连绑定最初的 USB 父实例，允许 COM 号变化。`--port COM19` 固定使用指定 COM 号，须自行核实接口，`--baud` 可改速率。遇到 `2C7C:6000` 暂停连接，提示用 `ec200a-cli ramdump --out <新目录>` 接收，不向 Dump 口写数据。

RX 实时输出，CR、LF、CRLF 统一显示为换行，时间戳为 UTC 时分秒和毫秒。日志追加相同的 RX 文本，连接状态发往 stderr。输入按行发送，行尾统一为 CRLF。断线期间丢弃输入，不跨连接重放。Ctrl+C 退出并释放串口。`flash --monitor` 在下载成功且可选的 `--ping` 通过后沿用重枚举的 REPL 句柄。`--dry-run` 始终在设备操作前退出。

**下载边界。** `flash --example <name> --dry-run` 只做离线预检。临时目录优先用系统 TEMP。本机创建目录返回 Win32 错误 5 时自动回退到 `tools/scratch/fw-*/`，五包预检和实刷均已清理暂存目录。创建 TEMP 失败与 §1.4.2 的厂商探针报错发生在不同步骤。

[核] 官网 BETA0002 下载 ZIP 为 16,432,105 B、4 项。`init` 生成同名的 32,336,134 B、24 项 SDK 参考包，BLF、FBF 和其他成员内容不变。两者完整摘要见[下载校验表](../../vendor/README.md#校验原包)。Rust 预检固定 `vendor/QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip` 的完整 SHA-256 为 `98e13a8feb52ff34896277ff57b6d9cafad404cd3b3561faa56a68645961b4a0`。仅接受当前布局的 ZIP32 Store/Deflate。压缩包上限 64 MiB、最多 64 项、单项解压上限 16 MiB、总解压上限 48 MiB。`validate_header_consistency` 检查本地头与中央目录及重叠。另核对连续偏移、路径、重复项（含大小写别名）、顺序、实际长度、CRC32 和成员内容。重新压缩的原厂参考包也会被拒绝。仅依据原厂成员名创建普通文件，原厂 BLF、FBF 和擦写参数不落地修改。

[核] 普通下载仅在两条就绪标志顺序正确、无失败提示、父设备和串口复核一致、引擎存活且未超过 `min(15, timeout)` 秒时尝试一次切换。短写不重试。引擎报告超时时保留原始错误行。即使退出码为 0，若未收到 `Download Completed successfully` 也判失败，并提示可能超时。两种情况都不自动重试。`--probe-console --timeout 3` 是另一个会**实际启动引擎**的诊断入口，其前提和限制见 §1.4。

#### 工程模板和副作用

[核] [`new` 与 `init`](quickstart.md#templates) 共享模板选择和写入逻辑。默认 `sync`。显式 `--template` 要求给出工程目录。`init` 只会接续构建和预检。模板都保留独立工作区、独立锁文件和软下载分支。为避免 Windows 长中文路径下过程宏链接命令过长，开发和发布配置对构建脚本、过程宏等主机依赖使用 `build-override.codegen-units = 1`。ARM 发布参数保持原样。

[核] [`bringup-eth`](../../tools/ec200a-cli/template/bringup-eth/main.rs) 启动只建立 Port3 会话。`ETH SNAP` 只读 RAM，`ETH CFG` 只读主备记录。`ETH PROBE` 是有界 MDIO 读。`ETH STATUS` 可能读清锁存事件或阻塞。网卡启动配置、注册、默认出口与测流分别要求 30 秒内确认，授权绑定原请求参数。`ETH DHCP` 和 `ETH STATIC` 立即改变当前网络。见[新板六步检查](quickstart.md#bringup-eth)。

[核] [主机模拟](../../tools/ec200a-cli/tests/bringup.rs)直接编译模板的命令解析和睡眠流程，覆盖超长行、确认超时、tick 回绕、拔线条件和失败后恢复。测流只释放本任务的临时票。独立 VBAT 供电时，收到提示后 10 秒内拔除 USB，约 60 秒静默窗口结束后恢复禁睡，重新连接再查 `PM` 的 `last_sleep_d2_delta`。[未] EMAC 等其他阻塞位仍可能阻止 D2。须用仪表测量，不能只看计数。

**公开回归。** [GitHub Actions](../../.github/workflows/ci.yml) 覆盖 `main` 推送、目标为 `main` 的 PR、`v*` 标签和手动触发。分支或 PR 的重复运行会取消前次任务，标签运行独立保留。工作流只读仓库。

- 分支推送比较推送前后两个提交，PR 比较共同祖先与 PR 头。仅改动 `*.md` 或 `docs/` 下的 PNG、JPG、SVG 和 TXT 文件时，只在 Ubuntu 上运行 `check_docs.py`，并逐行比对中英文 README 与同步模板的代码预览。改名同时检查旧路径和新路径。
- 代码、工作流、锁文件、ABI 测试数据（如 `docs/abi/oslo_exports.csv`）及混合改动、无法确定差异或空差异、标签与手动触发均走以下全量检查。Ubuntu 和 Windows 按主机与两份锁文件分开缓存 Cargo 索引和压缩包。

- 两平台使用稳定版 Rust、`armv7r-none-eabi`、`llvm-tools`、Clippy、rustfmt 和 x64 Python 3.12。根工作区检查格式、锁定依赖、所有目标的 check 与 Clippy（`-D warnings`）以及工作区测试。两种 SDK 配置另跑 HAL、RT、Macros 的 Clippy 和单路 `rustdoc --no-deps`，均拒绝警告。
- 运行 ARM 契约与 HAL 主机模拟、工业命令解析（`--host-only`）、合成厂商输入与文档链接检查。预先 `cargo fetch --locked` 供脚本内部离线调用。
- CLI 使用 `rustc --print host-tuple` 输出的具体目标，检查格式、所有目标的 Clippy 和默认测试。覆盖独立模式、缓存完整性、三套模板、双语预览、合成 ELF 调用图、ThreadX 栈高水位、YModem 和 RSP 进程。无需 Capstone、厂商 ZIP、`dist/`、外部 GDB、串口或私有 Dump。完整固件构建和实物输入留在本地。

**扩展离线回归。** `--include-ignored` 还会启用固件、外部工程和私有样本测试。先按[独立项目指南](quickstart.md)准备环境，Windows 默认需要 SWDConsole。先完成五应用构建再运行扩展测试，避免 GDB 占用待更新的 ELF。备齐五个 `dist/<Example>` 和本地参考包，PATH 需要 `arm-none-eabi-gdb` 与 `arm-none-eabi-readelf`。缺少私有 Dump 时可用 `-- --include-ignored --skip real_net_demo --skip stacks_paired_net_demo`。`real_net_demo` 和 `stacks_paired_net_demo` 只在有本机样本时执行。可设置 `EC200A_TEST_RAMDUMP` 与 `EC200A_TEST_ELF`，分别指定私有快照目录和配对 ELF 的绝对路径。未指定时从本机归档查找 ELF，最后尝试当前 `dist/net_demo/net_demo.elf`。所有路径都要通过原有 DDR 字节比对。重建前请把配对 ELF 另存到不同的 `dist/` 子目录。示例见 §3.5.2。

在 `tools/ec200a-cli/` 目录执行以下命令。

```text
cargo fmt --check
cargo clippy --all-targets --offline --locked -- -D warnings
cargo test --offline --locked
cargo test --offline --locked -- --include-ignored
```

[核] 复现内置示例的发布镜像请使用 `cargo --offline ec200a build --example <name>`。Cargo 将工作区相对路径计入包标识，目录改名会改变符号名和 LTO 排序。Rust 1.97.1 下直接用 `cargo build --release -p <name>` 构建 `embassy_demo` 和 `periph_demo` 时观察到函数重排。CLI 对五个示例统一使用 `cargo rustc`，仅向最终二进制传 `-Cmetadata=ec200a:release`，保留调试信息。外部工程仍用 `cargo build`。更换工具链后需重新比对镜像。

[核] 用 `ec200a-cli build` 重建五个示例并由 `five_dry_runs` 分别离线预检。按 `bringup / embassy_demo / os_demo / net_demo / periph_demo` 顺序，镜像断言通过数为 `34 / 43 / 37 / 46 / 42`，各含 `IRQ1` 和启动路径检查 `S4`。`periph_demo` 另通过 `IRQ2`，核对工作线程的关中断边界。每包 23 项 ZIP 检查、22 项原包回环通过。根工作区 `cargo check --workspace --all-targets --offline --locked` 通过。相对 `b0b1f7e`，五个示例的原始镜像与压缩后的 `app.bin` 均逐字节一致。两份锁文件均未变。[五个镜像的体积和 SHA-256](../hal/hal_api.md#如何验证)按同一工具链实测。MinGW 链接部分构建脚本和集成测试时报告 `corrupt .drectve at end of def file` 警告，链接及产物执行均正常。使用 LLVM LLD 在隔离目录复测 CLI 的 Clippy 和默认测试，均无警告。

[核] 另在内存副本中依次移除五个镜像各自的主入口调用、破坏三个异步主任务的 `poll` 地址、断开两个 ThreadX 线程跳板到工作函数的分支。十个反例分别被 [S4、O2 或 N2](../../tools/build/check_image.py) 拒绝。另在 `periph_demo` 启动任务中逐个篡改三个捕获地址、重放字面量池基址及两个预期字值，六例均被 P11 拒绝。原始产物未改动。

[核] [独立项目测试](../../tools/ec200a-cli/tests/project.rs)在仓库外以带空格和中文的路径生成 `board-demo`。逐一比对原样模板和生成源码，核对构建前后独立锁文件，另用两种语言的 README 对照默认模板的 18 行代码。三套模板分别通过 28 项镜像检查（含 IRQ1、SDK1 零分配与无 WFE/WFI）、23 项 ZIP 检查、22 项原包回环和离线预检。另用 Windows Release CLI 的 `new` 和 `size --build` 对三套模板独立构建并预检。模板用途不同，不能用镜像差值估算单项 API 的体积。

| [核] 原样模板 | Raw (B) | `app.bin` (B) | [未] 实板待验 |
|---|---:|---:|---|
| [sync](../../tools/ec200a-cli/template/main.rs) | 2,488 | 1,274 | 当前模板实际冷启动与重新枚举 |
| [embassy](../../tools/ec200a-cli/template/embassy.rs) | 12,256 | 6,399 | 异步回调、定时回退和 `WORK` 计数 |
| [bringup-eth](../../tools/ec200a-cli/template/bringup-eth/main.rs) | 41,484 | 20,245 | MDIO、注册与路由、拔线测流和 USB 恢复 |

[核] Windows 主机回归包含 63 个单元测试和 24 个集成测试（含私有样本和外部工程）。默认执行其中 61 个单元测试、5 个诊断测试、3 个新板模板模拟、3 个 FOTA 进程测试、中英文模板预览和 3 个合成快照进程测试（含 2 个栈分析测试）。测试覆盖监控分行、日志和重连、独立项目全链路、临时目录不可用时的回退与清理、超时与断线的区别、14 组设备清单和额外 ID、真实 Toolhelp 枚举、ConPTY 替身、跨片 VT 和回车、双就绪顺序、厂商超时退出 0、延迟 PONG 及断开、探针冲突、坏摘要与 ZIP/FBF 篡改、完整 33,587,976 B 合成接收、清单逐字段核对、第 646 帧重传、两条旧 ASSERT、损坏的 EE/TCB、稀疏栈、CFI 局部失配及回退。真实 GDB 逐线程断言见 §3.5.2。

[核] Windows 在隔离目录用 `cargo install --git file:///… --locked --offline ec200a-cli` 实测，Cargo 可发现被根工作区排除的主机包并读取它的独立锁文件。首次检出前需预热 Cargo Git 缓存，即使源是本地文件。独立数据目录初始化前 `doctor` 如实报告缺少固件与 Capstone，使用本地缓存初始化后 14 项通过。三套模板均用 Git 提交锁定两个 SDK 依赖。在应用目录不传 `--project`，构建、预检、调用图均通过，镜像 28/28 含 IRQ1 与 SDK1，ZIP 23/23、原包回环 22/22。脚本缓存复用时内容和修改时间不变。[未] 尚未验证公网安装或通过安装版实刷。

[核] 在不含 `.ps1` 或厂商文件的 SDK 副本中，`init --offline --cache-dir` 从缓存准备参考包、引擎和 Python 环境，一次生成并预检通过 `sdk-check`。再次初始化复用已校验的输入。同步模板同时使用 `embedded_io::Write::write_all` 和下载路径里的原始 `port3::write_all`，检查器依照 `enter_download` 直接调用的目标进行 D2、D3、W1 核对。当 LTO 将常量移入被调函数，检查提示串原始字节、指针加偏移、`33 - offset`、端口 3 及 UART 写入桩。IRQ1 与五应用共用，SDK1 复用零分配与无 WFE/WFI 断言。[未] 未将该最小镜像直接刷入实板。下文实测使用从模板扩展的 `accept-demo`。

### 1.1 本机引擎和实际参数

[原厂工具下载清单](../../vendor/README.md#主机工具)列出移远产品页上的 QPYcom 与 QFlash。[核] Windows 版 QPYcom 4.2.0 的远端 ZIP 与所提取引擎均已核对摘要。[未] 其余主机工具仅列本地样本或厂商链接。

| 位置 | [核] 本机证据 | [推] 适用性 |
|---|---|---|
| `QPYcom_V4.2.0/exes/blf_tools/SWDConsole.exe` | x86，7,515,648 B，SHA-256 前 16 位 `13fc957a9d93305a`。有 BLF、FBF 两种用法及 WTPTP 设备、传输、烧录、成功、失败字符串 | 第一候选。此处 SWDConsole 做 USB 下载，名称不能用于判断 ARM SWD 调试支持 |
| `QFlash_V8.2_CN/QFlash_V8.2/` | `IFL_SWD.dll` 提供 `ReadBLF`。`WtptpDownLoad.dll` 为 x86 5.0.0.2，导出 `InitializeBL`、`SetUSBPhyAddrEnable`、`SetWtptpLogPath`、`TerminateBL`。另有 `aboot.dll` 和 `ASR/1/adownload1.exe`。本机另见 6.1、7.4 版工具 | GUI 全包恢复基线。7.4、8.2 的调用和部分参数见 §1.4.3。完整结构体、回调生存期和版本兼容性仍 [未]，不从 PowerShell 猜 ABI 调用 |
| `aboot-tools-2021.04.06-win-x64/` | `aboot.exe`、`adownload.exe`、`aboot.dll`、`platform/aboot/include/aboot.h` 和 AbootUG。QPYcom 的 `exes/aboot/` 也有 adownload | 适用于另一类发行包。头文件不能直接解释 WTPTP 接口 |
| `Quectel/Quectel_Windows_USB_Driver(A)_Customer/DriverInstaller/windows10/WTPTP_WinUSB.inf` | INF 列出多组设备 ID | 只能证明存在驱动文件。[未] 针对当前 USB 实例的实装和绑定状态 |

[核] 静态读取 `QPYcom.exe` 内 Python 3.6 模块 `wxglade_out` 的常量和字节码。`qpyTools.blfFwDownload` 使用 `mkdtemp`、`copyfile`、`copytree`，复制工具及固件父目录，保留目录结构。`fw_download` 字节码偏移 320–356 比较 `platform.upper() == "ASR1803S"`，构造 `[download_name, "-f", fw_name]`，用 `Add an WTPTP device: Device 1` 标识接入，偏移 1018–1026 交给 `runCommand`。该分支未附加 COM 号、速率、`-n` 或 `-t`。这比单看 EXE 名称更能确认机型适配。

[核] 验证使用 QPYcom 原文件 `SWDConsole.exe`，版本 `4.9.1.3`（2021-09-07），7,515,648 B，SHA-256 为 `13fc957a9d93305a51badafebbc52f7e414ba8997ddd67fc3c7b1545fa1388e3`。公开源码版不分发厂商程序。`init` 按[固定来源和校验值](../../vendor/README.md#主机工具)准备本地文件，置于 `tools/swdconsole/SWDConsole.exe`。CLI 使用隔离副本，原路径下的 `temp/` 已忽略。

[核] PE 普通导入表的 19 个模块均为 Windows 系统组件，未见延迟导入。清单为 `SETUPAPI`、`WINUSB`、`KERNEL32`、`USER32`、`GDI32`、`MSIMG32`、`COMDLG32`、`WINSPOOL.DRV`、`ADVAPI32`、`SHELL32`、`COMCTL32`、`SHLWAPI`、`ole32`、`OLEAUT32`、`VERSION`、`OLEACC`、`gdiplus`、`IMM32` 和 `WINMM`。BLF 路线没有发现必需的 QPYcom 私有 DLL 或配置文件。系统驱动另装，未随仓库提供。

[核] 隔离测试只复制该 EXE 至空目录，以该处为工作目录，PATH 仅含 Windows System32，另保留系统目录及临时目录变量。执行 `SWDConsole.exe -h` 输出版本、`Invalid parameters` 和以下用法，退出码 `0xFFFFFFFF`（-1）。`0x00401C2E` 检查 argc 小于 3，走 `0x00401C74` 的参数错误返回，未到 `InitializeBL`。这证明独立启动及帮助路径。实际传输中可能动态加载的依赖仍待验证。以下两种模式都有真实写入能力。

```text
SWDConsole -f BLF_filename [-n multidownload device numbers] [-t timeout(seconds)]
SWDConsole -d FbfPackage   [-n multidownload device numbers] [-t timeout(seconds)]
```

- [核] `-f` 接 BLF 文件。`-n` 表示下载设备数，`-t` 单位为秒。`0x00401DCF` 先等待 1 s，输出插入提示后由 `0x00401DF0` 取系统时间，约每 500 ms 检查，超过阈值才走超时。§1.4.4 实测空设备超时也返回 0。[未] 缺省值、参数范围、写入中超时行为。即使 `-n 1` 有效，仍可能选中错误的首台设备。
- [核] `-d` 是 MakeDownloadPackage 的压缩包入口，详见 §1.4.3。它不接受当前裸 `*_fbf.bin`。本项目 ZIP 缺少必需的 `cfg.ini` 和 `BinFile.bin`，SDK 本地引擎目录也没有同级 `7z.exe`。QPYcom 的 `7z.exe` 位于单独的 `exes/7z/`。
- [核] AbootUG 的示例为 `adownload.exe -q -u -a -s 115200 aboot.zip`，`-p` 指定串口，`-u` 限 USB，`-a` 自动使能，`-s` 设速率，`-q` 完成一台即退出，`-r` 重启，`-m` 量产，`-f` 为 AT fallback。`adownload1.exe` 有缺 `partition.bin` 和 `download.json` 的错误文本。当前 ZIP 两者皆无。QPYcom 对 ASR1601/1606 与 ASR1803S 走不同分支。
- [核] QFlash 用户指导 V4.6 的 EC200A 行列出 `.zip`、`460800`，顺序为选包、Start、给模块上电、自动识别 Quectel USB Download Port。成功后先退出工具，避免再上电重复下载。该速率不应传给 `SWDConsole -f`。当前 [port3](../../crates/ec200a-hal/src/port3.rs) 是虚拟串口，使用 `115200`，OSLO 忽略其速率参数。

### 1.2 三套地址与刷写集合

[核] [打包脚本](../../tools/build/pack_zip.py)、[校验脚本](../../tools/build/verify_zip.py) 与 [内存地图 §2](../abi/memory_map.md) 对照现有 `dist/net_demo/*_net_demo.zip`。BETA0001 只提供 ZIP 布局，镜像取自 BETA0002。FBF 为 9,534,100 B，`FALCON_CP_MIFI_TX_lzma.bin` 为 6,111,232 B。应排除 BETA0606 底座和 `*_orig_roundtrip.zip`。本次样本 ZIP、FBF、独立 `app.bin` 的 SHA-256 前 16 位依次为 `1ac586b37551fb0c`、`9b7040d85b038795`、`5fd1915f2020ba5b`。

| 层次 | [核] 布局与核对结果 |
|---|---|
| 解压后的 APP | `0x07330000` 装载，APP RAM 上限 `0x07470000`。本次 `net_demo.raw.bin` 为 112,044 B |
| APP 压缩数据 | `app.bin` 为 55,163 B，13 B LZMA 头，按 [压缩脚本](../../tools/build/lzma_alone.py) 的 RAW LZMA1 参数解码。对五套现有产物均核对了 ELF 可装载各节、raw、解压结果、ZIP 内 APP 和 FBF APP 内容 |
| FBF 文件 | 描述表 `0x1A814`，13 项，步长 `0x34`。第 5 项按 0 起算，地址 `0x1A918`，ID `0x41505000`，类型 `0x73`。块 `0x17C` 到下一块 `0x1DC`，文件偏移 `0x1966A0`，容量 `0x60000`。`0x1A930` 存补 `FF` 到 4 字节对齐后的大小，`0x1A948` 存小端 XOR32。本样本分别为 `0xD77C` 和 `0xB5164A76`，原版大小 `0x5F814` |
| SPI NOR | APP 在 `[0x00E70000,0x00F00000)`，描述符擦除跨度 `0x90000`。紧随的 `[0x00F00000,0x00F10000)` 是擦除记录区，之后是 UPTE。前方 `0x8F0000..0xE6FFFF` 也有底座数据 |
| TIM | FBF 块 `0x8E3` 的 TIMH 与同包 `ntim_ddr.bin` 逐字节相同。五包 TIM 文件 SHA-256 前 16 位均为 `785aa92cdf215953`。`+0x2D8` 的 rec7 前五字依次为 APP、UPTE、`0x00E70000`、`0x07330000`、`0x90000`。`+0x27C` 也能搜到 APP 字样，那里是上一项的 next ID。见 [启动 ABI](../abi/boot_abi.md) |

[核] 同包 `Falcon_EVB_QSPI_Nor_LWG_Only_Nontrusted_PM802_LPDDR2.blf` 为 V3.0.0，SPI-NOR，块 `0x10000`、FBF sector 4096，`ProductionMode=0`、`AB_System=0`、`Trusted=0`、`Erase_All_Flash=0`。全局开关之外还存在以下独立配置。

| 检查项 | BLF 文件 | 打包后的 FBF |
|---|---|---|
| 地址 0 | `Total_Eraseonly_Areas=1`，区域 1 的 `Enable=1`、分区 0、起点 0、长 `0x30000`。#1 TIMH 位于 0，#10 OBMI 位于 `0x6000` | TIMH 条目存在，13 项表中没有独立 OBMI 描述符 |
| APP | 14 项中的 #8，`Image_Enable=1`、`Tim_Included=1`、`app.bin`、LZMA、`Erase_Size=0x90000` | 索引 5 启用。索引 4–12 的 enable 字均为 1，含 OSLO、基带、引导等 |
| FS_U、FS_B、WIFI、CALW | #11–14 的 `Image_Enable` 均为 1 | 索引 3、2、1、0 各自 `entry+4` 均为 0 |
| 辅助材料 | 有 `./FLCN/hotfix.bin`、DDR 初始化和 TRFU 配置 | ZIP 同时携带散件、完整 FBF 及 2048 B 全 `FF` 的 `fbferase.bin`，文件名无法证明最终擦写动作 |

**[推] 当前不能把“只替换 APP 数据”当作“设备只写 APP”。** 直接传原 BLF 有引导区和文件系统、校准数据被改写的风险。仅删除其余文件、关闭若干 `Image_Enable`、裁短 FBF 或把 `0x90000` 当成可装包容量均缺依据。`SWDConsole` 还有缺 OBMI、生成 TIM 和启用项缺文件的报错。[核] §1.4.4 的隔离副本另行生成 FBF，打印了擦除项及 13 个镜像头。[未] 设备实际执行的擦写步骤、是否另行维护擦除记录仍需验证。

[推] 固定的 rec7 和独立 APP 压缩流给单分区下载提供了布局条件。开放前应拿到厂商支持的分区选择模式或可核验的下载计划，逐项核对隐式擦除、TIM 重建、校准、文件系统及重启行为。只允许 APP 范围内的擦写，任何额外持久写入都要重新界定承诺。在有独立恢复途径的测试板验证前后分区摘要、APP 读回、断电恢复。无自动回滚保证，当前不产出小型 FBF/BLF。

### 1.3 一键刷机的实施条件

[核] 五个 app 都识别 `BOOT`。`bringup` 扫描历史缓冲中的四字节子串，其余四个有命令解析和 `PING`。见 [下载入口](../../crates/ec200a-hal/src/download.rs)、[启动 ABI §5](../abi/boot_abi.md)。它写 `[0x07C7F048]=0x444B4E4F`，执行屏障和缓存维护，经 `ql_power_reset` 约 1 s 后复位。OBM `0x07805848` 检查标记，`0x07805F40` 清除，`0x07806A18 → 0x07806788` 等 USB 枚举。无主机时约 0.88–0.95 s 超时。此时间只对应 OBM 的枚举等待，不能作为整个 Windows 下载协议的超时值。

[核] 本机 `QFlash_V7.4_CN/QFlash_V7.4/log/Debug_Log_File.log` 中 2026-12-26 的一个成功样本经过以下阶段。22:41:03.942 出现 `SetUEReset:BlfFilename`，22:41:05.989 开始 `Downloading Data`，22:41:07.321 到 100% 并开始 `Burning Flash`，22:42:12.076 首见烧录 100%，22:42:13.926 才到 `Passed Successfully` 和 `FW upgrade success`。约 70 s 的单次 GUI 样本可以指导超时设计，不能证明这次使用的具体包、CLI 的耗时或参数兼容性。

[核] 在仓库根按 §1 初始化后，`--example` 仅选择 `bringup`、`embassy_demo`、`os_demo`、`net_demo`、`periph_demo` 之一。以下两条命令均离线。加 `--build` 需要[构建环境](quickstart.md)。

```text
cargo --offline ec200a flash --example net_demo --dry-run
cargo --offline ec200a flash --example periph_demo --build --dry-run --timeout 180
```

**实刷需要单独授权。** 全包涉及引导区、文件系统及校准数据。确认目标型号、备份、独立恢复途径和供电，断开其余 ASR 设备，关闭串口和 GUI 下载工具。不得在下载会话中热插其它目标。

| 阶段 | [核] 实现与边界 |
|---|---|
| 引擎和选包 | `--build` 先调用唯一构建入口。`--swd-console <path>` 优先，其次为 `init` 生成的本地 EXE，再查环境变量 `EC200A_SWDCONSOLE`。SDK 路径内的 EXE 及其隔离副本均强制匹配固定 SHA-256。外部覆盖路径只展示摘要，保留其原安装位置和依赖，也可能留下同级临时文件 |
| 共用预检 | 重算 `dist/<Example>/SHA256SUMS.txt` 中 ZIP、FBF、`app.bin` 三项，检查三份 PASS 报告。核对 BETA0905 源 FBF、期望重建结果、ZIP 文件名和逐文件内容，拒绝原厂回环 APP。按原目录树解压到独占临时目录，比对 BLF 固定摘要以及 13 项 FBF 校验字，展示 BLF 的 14 项、EraseOnly、两表差异与风险。对 BLF 目录做独占建删探针，再暂存SDK 本地引擎。打印 `"<实际引擎>" -f "<临时目录中的 BLF>" -n 1 -t <秒>`。不改原厂参数。`--dry-run` 到此清理返回，无设备枚举、串口和引擎调用 |
| 单机准备 | Windows PnP 仅取 Present，普通模式要求恰好一个 `2C7C:6005` 物理父设备、一个 `MI_20` REPL 且没有下载或 Dump 候选。`--repl-port COMx` 只能匹配唯一 REPL，省略则自动识别。`--skip-boot` 与指定串口互斥，要求只有一个与本机 INF 匹配的 Quectel USB Download Port，且无运行中目标。已知其它 WTPTP、OBM 和 `2C7C:6000` Dump 口均阻止下载。VID/PID 和名称不能证明板型，`-n 1` 也没有绑定物理端口 |
| 启动和切换 | 普通模式先独占打开 port3，再启动一次引擎。ConPTY 读线程保留原始 `tools/scratch/swd-*.vt`，主线程解析清洗后的输出。依次见 `InitializeBL successfully` 和 `please plug in USB device` 后复核目标、进程及安全窗，才写一次 `BOOT\r\n` 并释放串口。`--skip-boot` 直接由引擎接入已处于下载模式的单机，无法用扣住 BOOT 的方式保护设备 |
| 传输和退出 | 逐行显示进度和退出码。`--timeout` 默认 180 秒传给引擎，超时再过 10 秒告警并标为未确认，继续等待进程退出，防止强杀中断擦写。`0x00401E78` 的超时报错与失败计数退出逻辑说明单看退出码有歧义。要求无失败提示、有 `Download Completed successfully` 且退出码 0，普通模式还须确实发送过切换命令。引擎退出后关闭输入写端和伪控制台，读到 EOF 并回收线程。无下载重试。进程卡死时等待可能超过时限，勿直接断电 |
| 重新枚举 | 引擎退出后清理暂存目录，成功后最多等 60 秒识别唯一 REPL，允许 COM 号变化。`--ping` 另开 30 秒应用就绪窗口。`bringup` 不支持 PING。PONG 只能验证存活 |

### 1.4 真机下载与刷后对照

**[核] ConPTY 隔离时序。** `f28b225` 用匿名管道时，厂商提示集中在退出时到达，15 秒门槛阻止了 BOOT。`eed247b` 在 Win10 用伪控制台并显式设置 `STARTF_USESTDHANDLES`，本机替身确认子进程输出未重定向。2026-12-27 16:21（UTC+8）确认无下载或 Dump 设备后执行一次探针，按当前参数写作 `flash --example net_demo --probe-console --timeout 3`。此模式仅用SDK 本地引擎，不开串口，禁止与 `--build`、`--dry-run`、`--skip-boot`、`--repl-port`、`--ping`、`--monitor` 和外部引擎合用。它会真实启动 `-f <BLF> -n 1 -t 3`，**全程不得接入下载目标**。

[核] `+196 ms` 完成准备，`+1204 ms` 按序收到两个标志，`+5292 ms` 才出现超时，`+5331 ms` 读到 EOF 并回收线程。厂商退出 0，`completed=false`，CLI 拒绝成功并退出 1。隔离目录自动删除，USB 始终为正常模式。两条提示比超时早 4.088 秒到达。

**[核] 真实全包下载。** 使用 `eed247b` release 执行一次全包下载，按当前参数写作 `ec200a-cli.exe flash --example net_demo --repl-port COM19 --ping`，SDK 本地引擎 4.9.1.3，镜像摘要见 §1.2。单一 `2C7C:6005`，COM15、COM19 均独占检查后释放。下表来自主机日志与独立 USB 采样，时间为同日 UTC+8，设备出现时刻受轮询和驱动调度影响。

| 主机时间 | 观测 |
|---|---|
| 16:23:54.930–55.535 | CLI 启动。TEMP 报错 5，回退 `tools/scratch/fw-6Jn2RQ`。探针、摘要和进程冲突检查通过，启动 ConPTY |
| 16:23:56.742 / .846 | 两个标志按序到达（`+1201 ms`），复核后记录唯一一次 BOOT |
| 16:23:59.095 / .907 / 16:24:00.154 | 正常设备消失，厂商报告 WTPTP Device 1，主机采样见 `2ECC:3001` |
| 16:24:04.319–16:25:06.947 | 下载数据 100%。16:24:05.326 首见擦写 2%，16:25:06.947 首见 100% |
| 16:25:07.986–08.330 | `Download Completed successfully`，引擎 `+72785 ms` 退出 0，`completed=true`，读线程结束，暂存目录删除 |
| 16:25:11.121–.243 | 复位途中短暂再次枚举 `2ECC:3001`，无第二次下载 |
| 16:25:18.888 / .994 | CLI 识别 COM19，独立 USB 采样见 `2C7C:6005` 和原有 MI_00/02/03/04/20 |
| 16:25:24.033 | 单次 PING 在 5 秒内未获 PONG，CLI 退出 1，总耗时 89.109 秒。未重刷 |
| 16:34:55.787–58.593 | 同一次启动，COM19 被动监听 3 秒见 #575–577，`reactor=57438 → 57638`。16:34:58.211 单次 PING，.273 收到 PONG，读完四项后关口 |

| 同一模组 | 刷前 | 刷后只读复核 |
|---|---|---|
| SIM、注册、PDP | `sim=1 reg=1 online=1` | 三项均为 1，WAN 地址变化，IMEI、ICCID、IMSI 分别相同（不列原值） |
| CSQ / RSRP / RSRQ / SINR 原值 | 13 / −112 dBm / −7 dB / 7 | 13 / −115 dBm / −8 dB / 5 |
| USBNET | `worktype=3 status=0` | 同值，RNDIS 模式保留，status 表示 CID/PDP 绑定 |
| `NV READ` | `slot=B seq=2 crc32=0x818AE393 payload=2` | 整行相同，APP 测试槽未归空 |

[核] 本次注册和数据业务恢复，测试槽可读。[未] 未逐字节比对射频校准区、整个 FS_U 或其它分区，单次结果不能保证其他包或设备也保留。首个 5 秒窗口未留原始 RX。[推] USB 枚举可能早于应用开始消费串口命令，无法据此确定首个 PING 丢失的具体环节。

[核] 上述 `net_demo` 基线和时间线位于本机 `tools/scratch/rust_accept_20261227/` 的 `before.json`、`conpty_probe/`、`conpty/`，含敏感信息，不提交。

**[核] `f9142b8` 周期 PING 已通过真实下载后的启动验收。** [wait_repl / ping_repl](../../tools/ec200a-cli/src/flash/windows.rs) 清一次输入缓冲，保持同一句柄，立即发送 PING，此后间隔至少 1 秒，最长 30 秒。只认可完整 `PONG` 或 `PING: PONG` 行。成功报告次数与耗时，超时附最近 512 B 的转义摘要，断线或短写立即报错。禁止重试下载和 BOOT。模拟延迟、分片、伪前缀、断开和超时的测试也通过。

[核] 2026-12-27（UTC+8）在 `f77ecf0` 确认 `f9142b8` 为祖先，按 §1 离线锁定构建 Windows release。ec200a-cli.exe 的 SHA-256 为 `58174f2ea639bd7174bdcb569717c9e9a43d2d7ba9730713549be4ab659ab04c`。只执行一次下载，按当前参数写作 `ec200a-cli.exe flash --example periph_demo --repl-port COM19 --ping`。ZIP 为 `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_periph_demo.zip`，15,704,451 B，SHA-256 为 `7cdf667b46119c0e9ffc264f9df3ae80a3fd4f36c67c3f9b34560b887abd7e93`。ZIP、FBF、20,787 B 的 `app.bin`、SDK 本地引擎和 13 项 FBF 描述均通过检查，沿用原厂 BLF 和擦写计划。

| 主机本地时间 | 观察到的事件 |
|---|---|
| 21:11:07.716 | 唯一 `2C7C:6005`，COM15、COM19 独占打开并立即关闭，启动 CLI |
| 21:11:07.774–08.351 | TEMP 错误 5，按设计回退至 `tools/scratch/fw-IRBw3z`。BLF 写探针、进程冲突检查和单目标复核通过 |
| 21:11:09.601 / .648 | 引擎 +1,235 ms 依次出现 `InitializeBL successfully` 和 `please plug in USB device`。随后只发一次 BOOT |
| 21:11:12.961 / 17.617 | WTPTP 识别 Device 1，随后数据传输 100% |
| 21:12:20.447 / 21.476 | 实际写入首次 100%（引擎 +72,080 ms），随后收到 `Download Completed successfully`（+73,109 ms） |
| 21:12:21.902 | ConPTY EOF、读线程回收，`SWDConsole exit=Some(0), completed=true`，暂存目录已清理 |
| 21:12:32.917 | `REPL enumerated: COM19`，记录器单调钟 +85,213.002 ms |
| 21:12:34.128 / .353 | `PING PASS attempts=2 elapsed=1193 ms`，记录器单调钟 +86,417.630 ms。CLI 退出 0，进程启动至退出约 86.635 s |

[核] 主机从收到枚举日志到收到探测成功日志共 **1,204.628 ms**。CLI 的 **1,193 ms** 从打开串口并清空输入后起算。计时起点和管道调度不同，采用单调钟计算间隔。成功时已发送 **2 次 PING**，未重启下载。CLI 不回显成功应答的原始字节，协议也没有请求序号，无法判定应答对应哪次发送，也无法确认第一条请求是否丢失。刷后复查 USB 父设备和五个接口与刷前一致。随后 [13 条 COM19 只读诊断](../hal/power_and_onchip_periph.md) 首尾均直接收到 `PING: PONG`，`STATUS` 确认为 `periph_demo`。

[核] 忽略目录 `tools/scratch/accept_f77ecf0/` 保留 `flash.log`（墙钟和单调钟）、`cli.raw`（合并输出原始字节）、`usb-at-flash.json`、`usb-after.json` 及诊断记录。ConPTY 原始输出为 `tools/scratch/swd-Xejx4o.vt`。这些文件均不入库。

<a id="accept-demo"></a>

**外部工程 `accept-demo` 与独立 `monitor` 实测（2026-12-28）**

[核] BETA0905 EVB，SDK `fc476f8`，以下开关名仅指该次实测版本。仓库外用 `new` 创建独立工程，开启 HAL 的 `periph`、`net` 和运行时的 `panic-record`，未开启两项控制 feature。`build --project` 通过镜像 28 项（含 IRQ1、SDK1、P1）、ZIP 23 项、原包回环 22 项，`flash --project … --dry-run` 通过。

| 验收对象 | SHA-256 |
|---|---|
| Release `ec200a-cli.exe` | `4ae78de8c8233f49806d025da7f743914443b7579f873ea0484b34775d220d55` |
| `app.bin`，16,848 B | `d813d885a08f16bc9f37aabfe7ad33ab3261ba5ee0347157b3df3ebd0e70e155` |
| 外部工程 ZIP | `7f5e322941438be3c00d9496e773aa594f887ad615da8c6458c1a2ff14a7dc7e` |

[核] 首段只执行一次 `flash --project ../ec200a-accept-p2p3 --repl-port COM19 --ping`。引擎 +1,262 ms 双标志就绪后发送一次 BOOT，+73.260 s 首次写入 100%，+73.275 s 收到成功提示，+73.592 s ConPTY EOF，引擎退出 0。主机从收到 COM19 枚举日志到收到 PING 成功日志为 1,015.863 ms，CLI 报 `attempts=2 elapsed=1008 ms`，整条命令 86.553 s。

[核] 两段均独立启动 `ec200a-cli.exe monitor --timestamps --reconnect --log <文件>`，未指定 `--port`，自动选择唯一 `2C7C:6005` 的 MI_20 / COM19，115200 8N1。首段收到 `PONG`，通过 [SYS](../hal/hal_api.md#只读系统诊断) 和 [NV2 双槽读写](../hal/hal_api.md#nv-v2-和显式-panic-转存)。`NET` 已注册但无 IPv4，返回 `WouldBlock` 后停止，Ctrl+C 退出 0。

[核] 续测沿用原镜像，未再次下载或发送 BOOT。COM15 首查无活动项，只激活一次现有 CID 1，回查已有 IPv4。只读逐项核对 `dumpcfg=1/1/0` 后关闭 COM15。[NET 与 UDP](../net/net_abi.md#qiact-cid1) 通过后，`PANIC CHECK` 确认无待转存记录。收到 `PANIC TRIGGER` 的确认提示后，在 30 秒内发送一次 `PANIC TRIGGER CONFIRM`。以下均为同一个 monitor 进程，按主机单调钟相对**发送确认行**计时。固件在输出确认后还会等待约 200 ms，不能将时间零点当作异常指令执行时刻。

| 相对时间 | 观测 |
|---:|---|
| +0.120 / +0.181 s | 复位前末条心跳 `n=1051 ticks=212107`，随后收到 `PANIC TRIGGER confirmed` |
| +0.556 / +0.632 s | USB 首次未见 `2C7C:6005`，随后 monitor 报 COM19 断开，进入等待 |
| +14.272 / +14.681 s | USB 再枚举为 `2C7C:6005`，同一进程自动接回 COM19 |
| +15.640 / +15.848 s | 收到新心跳 `n=0 ticks=416`，发送 PING 后收到 PONG |
| +16.127 s | `SYS` 读回上电 2、关机 0，与首段相同。堆余量 1,919,648 B |
| +16.340 / +16.485 s | `PAN1 generation=1 slot=A seq=1 readback=ok consumed=1`，再查 `pending=none` |

[核] USB 轮询的两次观测点相隔 13.716 s，断开与恢复前的相邻采样间隔约 155 / 64 ms。340 次采样均未见 `2C7C:6000`。Ctrl+C 后 96.014 ms 退出 0，退出约 76 ms 后已完成 COM19 独占打开和关闭，未发数据。两段 RX 日志各 27 行，全部带 UTC 毫秒时间戳，逐行与会话记录一致，续测日志另与 stdout 逐字节相同。主机收发、USB 与日志保存在本机忽略目录 `tools/scratch/accept_p2p3/`，不入库。

[未] 本次未走 `flash --monitor` 的同句柄交接，未验证跨 COM 号重连、进入 Dump 时的实机提示或断电后的记录保留。

#### 1.4.1 原始布局核对

[核] 只读比较原厂 BETA0002 来源 ZIP 与 `net_demo` ZIP，BLF（16,168 B）、`ntim_ddr.bin`（99,992 B）、OBMI（75,416 B）分别逐字节相同。BLF 中两项同属分区 0，均启用、`Tim_Included=1`，擦除长度留空。按源文件长度展开可见如下关系。

| BLF 项 | 起点 | 文件长度 | 按文件长度计算的区间 |
|---|---:|---:|---|
| #1 TIMH | `0` | `0x18698` | `[0,0x18698)` |
| #10 OBMI | `0x6000` | `0x12698` | `[0x6000,0x18698)` |

[核] `ntim_ddr.bin[0x6000:]` 与独立 OBMI 完全相同，覆盖其全部 75,416 B。原厂 FBF 与本次 FBF 的偏移 `0x8FD6A0` 都已含完整 `ntim_ddr.bin`，13 项的 FBF 表没有单列 OBMI。TIMH 自身 `+0x48/+0x4C` 的两个长度字则均为 `0x1414`。引擎遗留的 `BinFile.bin` 在文件偏移 `0x8004` 含完整 OBMI，末尾 `0x1414` B 与上述 TIM 前 `0x1414` B 仅 `[0x54,0x74)` 的 32 B 不同。文件内偏移不能直接作 Flash 地址。

[核] 上述布局在原厂散件中已经存在。§1.4.2 核实了厂商重新取文件长度的时点和清单来源。离线校验能证明输入包完整，不能证明引擎能从散件生成正确的下载计划。

[核] 另一次本地 BLF 准备失败的诊断样本位于本机 `tools/scratch/flash_accept_20261227/`。出现 `Dircetory have not written permission` 后，虽然 `GenerateTim` 报告成功，`ReadBLF` 仍因 `Images TIMH and OBMI overlap in flash` 退出，未到发送 BOOT 的门槛。厂商进程退出后解压目录已清理，EXE 同级 `temp/` 内生成的 `BinFile.bin` 副本与以下摘要相符。

| 本机文件 | SHA-256 |
|---|---|
| `flash.log` | `eee19906c93cb556ecdf1bdc2a9ddf671e4e412f9ca98ae3bcbf2dd2791f8104` |
| `BinFile.bin`（113,328 B） | `5ef9e738fa44690bf5e4b403a2da1ded4d3b23669ee66d82e06ebde698b9ffb2` |

#### 1.4.2 为什么先报目录权限，再报重叠

[核] 以下地址是 §1.1 本地 EXE **副本**的 x86 PE 首选虚拟地址，基址 `0x00400000`。静态分析未修改厂商文件。SWDConsole 工作副本的运行结果见 §1.4.4。`-f` 由 `wmain` 的 `0x00401D18 → 0x0040C5B0 → 0x0042C1E0` 处理。`0x0042C4E9` 先调 `0x00426600` 准备镜像，`0x0042C588` 再调 `0x004268B0` 检查和组包。终端的 `Read blf file failed` 是这个大步骤的统一失败出口，前面早已读完 BLF。

**[核] “Dircetory have not written permission” 是一次文件操作失败。** `0x0042EF10 → 0x00435560` 进入 GenerateTim。以第一组 TIMH 为例，`0x0044CBF0` 复制镜像对象 `+0x160` 的路径，`0x00406390` 截到最后一个反斜杠前，`0x004356D3` 调 `0x00406400(dir,1)`。同一函数的其余两组目录调用点为 `0x00435A96/0x00435E59`。探针逻辑如下。

| 指令位置 | 实际判据 |
|---|---|
| `0x0040647C..9D` | 宽字符串追加 `\marvellswd_testfile`，对该文件执行 `_waccess(path,0)` 检查存在性。没有在这里查询目录 ACL、编码、空格或 TIMH 属性 |
| `0x004064B6` | 已存在时直接 `DeleteFileW`，删除失败报无写权限。这个分支会删同名文件，成功也没有验证能新建 |
| `0x004064E5` | 不存在或存在性检查失败时尝试 `_wfopen(path,L"w+")`，返回 NULL 即报错。打开成功后关闭，`0x00406505 → 0x004057F0` 尝试恢复普通属性并删除，清理结果没有决定返回值 |
| `0x0043573E` | 失败打印上述原文并改用 EXE 同级 `temp`。只有探针成功才在另一分支检查 TIMH 本身的只读属性，必要时处理临时解压副本 |

[核] 失败日志中的目录与 BLF 父目录逐字相同。目录、探针、BLF 完整路径分别为 145、165、202 个字符，均为 ASCII，无空格。该次解压 在空目录独占创建普通文件，不恢复 ZIP 只读属性，包内也无该探针。另在相同用户 Temp 下用新 GUID 和相同包目录名重建 3 次，以本机 UCRT 独立调用 `_waccess` 和 `_wfopen(w+)`，均为不存在、创建成功、关闭及清理成功。没有复用或改动失败目录。

**[核] 探针路径没有按 128 或 160 字符截断。** 对照同一 EXE 副本，从命令行到打开文件依次有三层缓冲处理。下列长度按 UTF-16 码元计，不含末尾 NUL。

| 位置 | 缓冲和拼接方式 | 对本次路径的影响 |
|---|---|---|
| `-f` 入口 `0x0040C5FE..614`、`0x0040C621..63B` | 局部路径先清 `0x800` B，再按原长乘 2 拷贝 | 可容纳 1024 个宽字符。本次 BLF 202 字符占 404 B，末尾有零。未证明任意长参数都安全 |
| `0x00435692`、`0x004356A1/6BA/6D3` | 栈上 `0x1C` B 用于传字符串对象。取镜像 `+0x160`，`0x00406390 → 0x00409EE0` 从末尾查找 `0x0071CC08` 的反斜杠，`0x00407AD0` 取分隔符之前的子串 | 只认反斜杠，找不到返回 `-1`。现场全为反斜杠，截出的 145 字符目录末尾无分隔符，和日志吻合 |
| `0x00406400` | `[EBP-0x2C]` 为动态宽字符串，`+0x10/+0x14` 为长度和容量。至多 7 字符内联，容量 ≥8 时用堆。`0x00406460..74 → 0x0040AF30` 计长并复制，`0x0040647C..86 → 0x00402AD0` 追加 `0x0071CC64` 的 `\marvellswd_testfile` | 追加 20 字符，完整探针长 165，含 NUL 共 332 B。`0x00402BB0..C5` 复制 40 B 并补 NUL，只有一个路径分隔符 |

[核] `0x00402B47` 检查字符串长度上界 `0x7FFFFFFE`。`0x0040AFA6/0x00402B64 → 0x004022D0` 按 `n OR 7` 和旧容量加一半扩容，`0x0040233D..52` 分配 `(cap+1)×2` B。按正常分配路径，145 的初始容量为 151，追加时取 `max(167,151+75)=226`，即 454 B。**这组长度和斜杠格式不会触发上述缓冲截断或父目录解析错误。**

[推] 按全新目录和包清单，较可能是当次创建失败。**[未] 原进程未打印 errno 或 Windows 错误码，无法从旧日志确定哪一次系统调用为何失败。** 同用户 UCRT 的新进程不能重建厂商静态 CRT 当时的句柄及共享状态。没有证据支持把临时目录改短，当前 CLI 保留原始 BLF/FBF。

**[核] 回退只更新生成用的镜像副本。**

1. `0x00425B00` 从 `[0x00AF6AF4]` 主清单取对象，经 `0x0044BC30` 复制 0x220 B 对象中的字段，包括独立的路径字符串。普通 TIM 组从 `0x00B2439C` 经 `0x00426533 → 0x00454350` 再拷入生成器。第二次复制点 `0x00454400`，目标 `0x00B09274+0x4140 = 0x00B0D3B4`。
2. `0x00435560` 遍历生成器的清单，探针失败后拼出 `<EXE目录>\temp\ntim_ddr.bin`。`0x004358E1..EC` 给当前副本 `+0x160` 赋新路径并置 `+0x218`。另外两组有同类赋值。未把这个路径同步回主清单。日志中 `Tim file name is ...` 和 `GenerateTim Successfully` 只说明生成步骤走完。
3. `0x00426EAB` 重新遍历 `[0x00AF6AF4]`，检查启用字节 `+0x219`。`0x00426EEF → 0x0044CBF0` 重新取路径，`0x00426F00 → 0x004058A0` 调 `CreateFileW(OPEN_EXISTING)` 和 `GetFileSize`（`0x004058BC/8EE`）。ID 为 TIMH 时 `0x00426F64` 把文件字节数低 32 位写到 `+0x1B4`。这里没有取 TIMH 头内 `0x1414`。
4. `0x004271EF → 0x00454AE0` 先拒绝非零且小于文件长度的擦除跨度。比较同一分区（`+0x1BC`）内的两项时，长度优先用非零 `+0x1C0` 擦除跨度，否则本包两项 RAW 均取 `+0x1B4`，见 `0x00454C76/0x00454D2D`。SPARSE、YAFFS 有另行处理。由 `+0xF0` 的地址串得到 64 位起点，按先起项的终点严格大于后起项的起点判重叠，等于允许相邻。错误串位于 `0x007267E8`。

**[推] 首次失败时，回退后复查的很可能是解压目录里原来的 99,992 B 文件。** 与 §1.4.1 对照，`0 + 0x18698 > 0x6000`，会报 TIMH/OBMI 重叠。原目录已由脚本清理，缺少失败时逐文件 I/O 跟踪。§1.4.4 的成功路径对同一文件先生成、再取长、后追加，最终大小无法反推重叠检查瞬间的长度。

#### 1.4.3 两种命令行包和两套 GUI 的下载路径

| 入口 | [核] 实际代码与输入 |
|---|---|
| `SWDConsole -d` | `0x00401D64 → 0x0040BFD0`，先检查文件存在，再用 `wcsstr` 查小写 `.zip` 或 `.rar` 子串。`0x00405260` 用 `GetModuleFileNameW` 取 EXE 目录，`0x00405390` 调同级 `7z.exe e "<包>" -o"<EXE目录>\TmpDownloadPackage" -y`，按文件名解包。`0x0040C206/224` 组装 `cfg.ini` 和 `BinFile.bin`，两者都必须存在。`0x0040C41C` 检查 `[DownloadPackageCfg]` 的 `CfgVersion` 含 `V1.3`，还读取 `FbfSetNum`、`DDRVendorTypeNum`、`FlashTypeNum`、平台等配置并解析二进制。成功后与 `-f` 汇合到 `0x00488EE0`，不经过上述 BLF GenerateTim 和重叠检查 |
| QPYcom 4.2.0 | §1.1 的 ASR1803S 字节码调用临时复制的 `SWDConsole.exe -f <blf>`。本机 `exes/blf_tools/` 只有这个 EXE。`-n 1 -t 180` 是Rust CLI 默认另加的参数。未见本机该包由 QPYcom 成功刷写的可对应日志 |
| QFlash 7.4 | EXE 摘要前 16 位 `f543c576c9fd37b8`。`0x004A09A9` 加载 `IFL_SWD.dll`，`0x004A09E3` 调 `MallocInstanceParams()`。`0x004B0B34` 另载 `WtptpDownLoad.dll`。`0x004B0BA4 → 0x004AF070` 启动同级 `7z.exe x "<ZIP>" -o"<解压目录>" -y` 保留目录，`0x004B0BB4 → 0x004AFCE0` 查唯一 `.blf`，多份报错。`0x004B0550` 检索并按 GUI 选项重写解压副本的 `UE_Boot_Option` 为 0 或 1。`0x004AFA50` 检查处理器和版本，本包为 `PXA1826 / V3.0.0`，原值 `UE_Boot_Option=1` |
| QFlash 7.4 参数交接 | `0x004B0120` 调 `IFL_SWD!ReadBLF(params, wide_blf_path)`。成功后在 `params+0x1C/+0x20` 安装进度回调 `0x0049CCE0` 和对象指针。GUI 状态字段 `this+0x317D0` 为 0/1 时调用 `IFL_SWD!SetEraseFlashStatus(params,0或1)`，为 2 时跳过。`0x004B0CBF` 调 `WtptpDownLoad!InitializeBL(params)`。前两参数调用后调用者回收 8 B，最后一处回收 4 B |
| QFlash 8.2 | EXE 摘要前 16 位 `b32f252aba1beda8`。对应 IFL 库名引用 `0x004BC62F`，WTPTP 加载 `0x004CD814`，解包和查 BLF `0x004CD884/894`，`ReadBLF` 间接调用 `0x004CCE00`，`InitializeBL` 间接调用 `0x004CD99F`。两套安装的 IFL 文件完全相同，SHA-256 前 16 位 `0791a091f01b39fa`，两套 WTPTP 文件也完全相同，`c3020b108da4d6b9` |

[核] 在 `IFL_SWD.dll` 自身的首选地址空间，`ReadBLF` 导出 `0x100BDC00 → 0x100784D0`。`0x10078854 → 0x10070DB0 → 0x1007B690 → 0x10093730` 准备 TIM，同样存在 `0x1003CD10` 的目录探针。`0x100788E8 → 0x100717B0` 再由 `0x10071FDC → 0x1003BDD0` 获取文件长度，`0x10072069` 给 TIMH 赋值到该 DLL 对象的 `+0x208`，`0x100722C0 → 0x10101430` 仍检查重叠。`InitializeBL` 是另一个 DLL 的 `0x1001DA10`。两个模块的对象布局不能从 SWDConsole 偏移直接套用。

[核] `IFL_SWD!SetEraseFlashStatus`（`0x100C30C0`）确实可能改变主机端待发内容。它按 TIMH 和版本找关联项，匹配后以 `rb+` 打开文件，读入 `0x70C` B，`0x100C32D7..E7` 同步修改 `params+0x30` 的 bit0 和该块 `+0x44` 的字，`0x100C3311/317` 执行 `fwrite/fflush`。这发生在 `ReadBLF` 之后，不能修复前面的重叠报错。未在仓库复刻或调用该写操作。

[核] §1.3 本机 QFlash 7.4 成功日志中的 `SetUEReset:BlfFilename` 与上述分支一致，日志路径在盘符和根分隔符后截断。[未] 不能恢复当次完整包名、GUI 擦除选项或实际下发清单。**[推] QFlash 的成功不能证明它直接把 ZIP 或现成 FBF 交给 `-d`。** 本项目缺两项厂商包成员，失败残留 `BinFile.bin` 只有 113,328 B。不能将残留、改名的 FBF 或自造 INI 拼成下载包。没有兼容的参数定义及回调生存期证据，不直接调用这两套 DLL。

#### 1.4.4 隔离验证 BLF 准备流程与设备访问边界

- [核] 保留 `-f` 和原始目录树，`stage_engine` 只在验证过的解压树中独占新建同名探针并删除。与厂商行为有意区分，已存在即报错。本地 EXE 复制到本次独占目录并重新校验 SHA-256。只改工作目录无法移动按 EXE 定位的 `temp/`。原厂文件、擦除范围和镜像内容未作手工变更。
- [核] 厂商报目录回退时，`Progress::line` 禁止普通路径后续发送 BOOT，保留首个失败原因，继续排空输出并等待进程退出。已在下载模式的目标没有这道保护。`--dry-run` 不运行厂商引擎。

**[核] `-f` 在本版的设备访问顺序。** `0x00401D18` 调用 `0x0040C5B0`（下称 `ReadBLF`），经 §1.4.2 的准备与重叠检查返回。`0x00401D20` 判断 AL，零值打印 `Read blf file failed` 并返回 -1。成功才从 `0x00401D82` 安装回调，在 `0x00401D8B` 调 `0x00488EE0`（`InitializeBL`）。这条 BLF 准备路径未见枚举或打开正常 `2C7C:6005` 串口或 USB 接口。此结论限该 EXE 和本次参数。普通下载会提前独占 REPL，隔离时序探针只做主机检查并启动SDK 本地引擎。

[核] `0x004892B6 → 0x00489350` 注册窗口类并启动 `0x00487E70` 线程。窗口处理器 `0x00489400` 通过 `0x0048950F/549` 登记接口通知，`0x00489575/580 → 0x0048B640` 才调用 `SetupDiGetClassDevsW`（`0x0048B69E`）和 `SetupDiEnumDeviceInterfaces`（`0x0048B6D0/BB4C`）。两组接口 GUID 为 `6F40032F-99BE-47C0-B19C-BDB4BF322F49` 和 `0C8AB63E-040C-428C-8050-1776087AD742`。后续设备打开点在 `0x0048C906/C9A8`，`WinUsb_Initialize` 在 `0x0048CA06`。**不能把无目标试验的 `-t 3` 当成防误刷措施。**

**[核] 2026-12-27 04:19:41（UTC+8）隔离实测。** 两次检查 Windows Present 清单，均有 200 项，`2ECC:3001` 及仓库识别的其他下载和 Dump 设备均为 0。校验 `net_demo` 的三项摘要、13 个 FBF 描述符及原厂 BLF，在同一空目录完成可写性预检并复制引擎。仅运行散列匹配的工作副本 `SWDConsole.exe -f <解压后的完整 BLF 路径> -n 1 -t 3`。没有开串口或发 BOOT。

[核] 使用 Frida 17.4.0，仅在该子进程恢复执行前设置文件 API 跟踪和设备隔离。设备通知禁用，SetupAPI 返回空的设备信息集，另禁用接口打开及 WinUSB 初始化与读写。普通文件 API 的参数和结果不改。日志中两次通知、两次取空集均发生在 `ReadBLF` 成功之后，没有设备打开、WinUSB 调用或传输。**验证覆盖实际包处理和空设备等待，不覆盖真实驱动或设备。**

[核] `0x00406400` 收到的目录长 145，以下是同一次运行中 `_wfopen` 和 `DeleteFileW` 的宽字符串路径，原长 165。示例已隐藏用户目录及随机标识。时间相对主机启动跟踪计时，含约 0.72 s 的启动及准备跟踪开销。

```text
%TEMP%\ec200a-flash-<id>\QPY_OCPU_BETA0002_EC200A_CNHA_FW\QPY_OCPU_BETA0002_EC200A_CNHA_FW\marvellswd_testfile
```

| 相对秒 | 调用及返回点 | 返回值 / 线程 LastError |
|---:|---|---|
| 0.735 | 进入 `ReadBLF` | 解析 14 个 BLF 镜像项 |
| 0.782 | `_waccess(path,0)` 返回 `0x004064A2` | -1 / 2，独占目录中尚无探针，正常进入创建分支 |
| 0.782 | `CreateFileW` 返回 `0x00672C47`，读写 `0xC0000000`、共享 `0x3`、`CREATE_ALWAYS` | 有效句柄 `0x35C` / 0 |
| 0.782 | `_wfopen(path,L"w+")` 返回 `0x004064EA` | 非空 `0x968028` / 131 |
| 0.782 | 清理时 `_waccess` 返回 `0x004057F8`，`DeleteFileW` 返回 `0x00405812` | 0 / 131 和 1 / 131，均成功。`0x004064B6` 的已存在分支未执行，目录检查 AL=1 |
| 0.797 | `GenerateTim`、准备阶段返回。随后 `0x004058C2` 重新打开同目录 `ntim_ddr.bin` | AL 均为 1，读句柄 `0x34C` / 0。其后 `0x0042F3AC` 的 `_wfopen(ab)` 追加成功 |
| 0.891–0.907 | `0x004268B0`、`ReadBLF`、`InitializeBL` | 三者 AL 均为 1。输出 `InitializeBL successfully` 和 `please plug in USB device` |
| 4.985 | `TerminateBL` | AL=1，控制台报告 `SWDConsole download images timeout,please increase timeout time to retry`。进程自行退出，**退出码为 0** |

**[核] 应按 API 的成功判据解释 131。** `_wfopen` 按返回指针、`DeleteFileW` 按 BOOL 判断成功。没有失败的文件创建可据以解释当初的权限提示。`_waccess` 的 2 仅表示本次新建前文件不存在。**[未] 首次失败时的 Win32 错误码仍不可追溯。** 试验确认现有隔离方案可完成准备，无法单独归因于目录迁移、探针预检或当时的系统状态。

[核] 厂商控制台给出 `m_dev.nOfImages = 14`。首项为分区 0 起点 0 的 `0x30000` 擦除命令，另有 13 个镜像头，包含 CALW、WIFI、FS_B、FS_U（均 `commands=3`）。APP 地址 `0x00E70000`、擦除 `0x90000`、长度 `0xD344`、校验 `0x0D0CD3F6`。最终 TIMH 长 `0x18698`，没有独立 OBMI 镜像头，也没报重叠。`GenerateTim`、`Successfully to generate FBF bin file` 和 `Successfully to prepare temp folder file for wtptp download` 均有成功输出，`SWD.log` 中 DKB 和 FBF 的 TIM 各列 2 项。**包头包含这些区域，不能断言真机一定擦写或保留这些区域。**

[核] 厂商退出后，工作目录 22 个文件逐一与原 ZIP、引擎和留存日志比对，均相同。已清理工作目录、反汇编副本及临时跟踪环境。完整证据保留在本机忽略目录 `tools/scratch/flash_prepare_20261227/`。

| 文件 | 内容 | SHA-256 |
|---|---|---|
| `trace.log` | PnP 计数、预检、完整命令、API 实参与返回、控制台输出和退出结果，文本统一 LF | `3bf996cc1c206a4e636c1e0947a2b78c736c791575a304bcf8ab831bc9d23b42` |
| `SWD.log` | 厂商原始初始化日志，235 B | `4ef7e572ec9b69a775eeb6db86f99ae4d13286f29e4518c60d47dde0c5d4e56c` |

## 2. J-Link、JTAG 焊盘与只读调试探测

### 2.1 模组引脚能确认到哪一级

[核] 本机 `SEGGER/JLink/` 有 `JLink.exe`、`JLinkGDBServerCL.exe`、`JLink_x64.dll` 和 `JLinkDevices.xml`。DLL 中存在 `Cortex-R5` 字样，在该 DLL 和 XML 中未找到 `ASR1803` 或 `EC200A` 的明确命名。PATH 所见 `jlink` 还可能是 JDK 工具，后续需指定 SEGGER 绝对路径。[未] 不能据此判断探针型号、R5 调试授权、目标复位策略、专用 Flash 算法或设备脚本可用。

[核] 核对本机归档中的《Quectel EC200A 系列 QuecOpen 硬件设计手册 V1.2》引脚表、`EC200UA_C4-P01` 开发板原理图文本及 [引脚与外设](../hal/pinout_periph.md)。在本机可查文本中没有找到把 JTAG 信号和物理引脚对应起来的表格或网名。底板图也不能证明屏蔽罩内的连接。物理 11/12 是 1.8 V 的 `DBG_RXD/DBG_TXD` 调试 UART，20 是 `RESET_N`，115 是 `USB_BOOT`。它们不能充当 JTAG 接线依据。保留脚、启动绑带和复用脚不做试探性驱动。

| 信号 | 从芯片看 | ASR1803S pad / MFPR 偏移 / AF | EC200A-CNHA 144 个 LCC+LGA 引脚或内测点 |
|---|---|---|---|
| TCK | 输入时钟 | [未] 未获映射 | [未] 无可推荐脚号 |
| TMS | 状态选择输入 | [未] 未获映射 | [未] 无可推荐脚号 |
| TDI | 数据输入 | [未] 未获映射 | [未] 无可推荐脚号 |
| TDO | 数据输出 | [未] 未获映射 | [未] 无可推荐脚号 |
| nTRST | 可选的低有效 TAP 复位输入 | [未] 是否实现独立引脚也待查 | [未] 不与系统复位脚混用 |

[推] 现阶段不建议按开发板排针直连 J-Link。定案需要同版 ASR1803S 球位与功能选择表、CNHA 模组封装网络或厂商测试点图、对应板版次的连通性依据、VTref 电压及共地、链路和授权资料。JTAG 可能是专用 pad，也可能由其它配置决定。没有依据认定引出、未引出、只在罩内或已熔断中的任何一种。外部全核 halt 即使能用，也会影响 USB、蜂窝调度和看门狗。

### 2.2 从 GPIO 到 MFPR 的可核对部分

[核] 用 [tools/ida](../../tools/ida/README.md) 的 `ida_eval.py` 在 p3 副本上反编译 `0x067654CC`，逐分支复核至 `0x067655AE`。以 `0xD401E000` 为寄存器组基址，以下编号 `n` 均指**芯片 GPIO**。区间内地址为基址加首偏移再加 `4 × (n − 首号)`，单值和别名单列。这里的范围两端均含，偏移为十六进制。

| n | 首偏移 | n | 首偏移 | n | 首偏移 |
|---|---|---|---|---|---|
| 0–36 | `0x0DC` | 37–43 | `0x094` | 44、99 | 同为 `0x0B0` |
| 45–47 | `0x2C4` | 48 | `0x2EC` | 49–54 | `0x1A0` |
| 55–60 | `0x2F0` | 61–66 | `0x2EC` | 67–70 | `0x2B4` |
| 71–80 | `0x2C4` | 81–83 | `0x320` | 117–120 | `0x0B4` |
| 121–123 | `0x0C4` | 124 | `0x0C4` | 125–126 | `0x0D4` |

[核] 其余输入返回 `0xFFFFFFFF`。61–66 分支在 `0x0676553A` 使用此前保留的 `R1=0xD401E2EC`，124 命中 `0x06765598` 时保留 `R1=0xD401E0C4`。别名不可当作独立 pad。`0x0676582A` 和 `0x06765A20` 使用该函数并有 `INVALID_GPIO_MFPR_ADDR` 报错。这个计算器仅解析 GPIO 对应的寄存器地址，不给出每个 AF 的信号名。模组脚、QuecPython GPIO 号和芯片编号必须分表。

[核] 启动与运行期写入可作交叉验证。

- 启动 `0x067CCF74 → 0x06760574`，`0x06760596 → 0x06760490`。`0x067CD192` 在本版为 `MOVS R0,#1 / BX LR`，所以 `0x067604D6` 把 `0x10C0` 写到 `+0x304`，`0x067604E0` 把 `0x10C1` 写到 `+0x0C8`。另一分支 `+0x2E0` 不能当成本次启动默认值。后续驱动仍可改写。
- `0x0683AE6C` 的选择 0 写 `+0x150/+0x154`，选择 2 涉及 `+0x1A8/+0x1AC`，日志对应 GPIO51/52，另有 `& 0xFFFFFFF8` 后设置低三位的操作。`0x06856202` 的 RMII 配置触及 `0xD401E0F4`，与 GPIO6 公式一致。低三位是重要的功能选择线索，单凭某个模式值不能命名 JTAG。
- `0x067CD38C` 涉及 `+0x2EC..+0x300`，并有 `HERON WIFI`、`vcxo_req_mfpr`、`clk_req_mfpr` 日志。`0x0675F86C` 也有成组 MFPR 写入。未发现明确配置五根 JTAG 信号的启动分支。

### 2.3 调试授权、eFuse 与安全启动

[核] 在 BETA0905 的 p0–p5 及同包 OBM 上按 ARM 字、Thumb-2 半字序检查寄存器访问，再按周边指令排除数据。OSLO `0x06947AFC` 是索引式 CP15 读取表的一项，OBM `0x07800330`、`0x07800428` 也有 `MRC p15,0,Rt,c0,c0,0`。`0x067B9506` 有 `CR5_CONF` 日志并访问 `0xD4282CA0`。这支持 R5 判断，尚无本轮真机 MIDR 数值。BLF 中的 `Processor_Type=PXA1826` 也不能用来替换芯片手册。

[核] `0x0680B6A0` 和 `0x06949B40` 各有 `0xEE070E10`，即 `MCR p14,0,R0,c7,c0,0` 后接 `BX LR`，方向是写。不能当作安全读取函数。`0x066F701C` 一带貌似 DBGDIDR 指令的字节位于重复半字序列。未在核查范围定位可信的 DBGDIDR、DBGDSCRint、DBGAUTHSTATUS 读取调用链。[未] 设备可访问的调试寄存器子集、外部 CoreSight 基址和认证输入的来源。

| 本机路径 | [核] 实际指令或使用者 | 对探测的限制 |
|---|---|---|
| `0x0684AC42 → 0x0684AC30` | `0x0684AC34` 向 `0xD4282868` 写 9，读 `0xD4201420` 的高 8 位，`0x0684AC3E` 向控制地址写 0。非零值可经 `dro_efuse = %d` 输出，零值另走测量分支 | 反编译可能省掉第一次写，必须以指令为准。该函数包含写操作，没有证据表明 DRO 值代表调试锁 |
| `0x067B9506 → 0x067B94EC` | 同样写 9 和 0，中间提取 `0xD42014A8[6:5]` 并与 1 比较，调用方涉及 `Falcon A1 in low temp` | 不调用，不把位段解释成安全启动或 JTAG 许可 |
| BETA0905 的 BLF / TIM | `Trusted=0`、`Number_of_Keys=0`、TIM 记录、镜像校验及 APP 的 XOR32 可独立查证 | [未] 未定位足以证明安全启动使能位、调试永久禁用位及其含义的 OSLO/OBM 读取路径。包属性不能代表芯片 OTP 状态，也不能覆盖未取得的 Boot ROM |

**[推] 后续只读命令设计**。先做 `periph_demo` 的手动 `DBG INFO`，作为可选诊断，默认启动不探测。下表列出 ARMv7-A/R 调试寄存器的核对项和片上外设的读取限制，实际发出 MRC 前要对照 Arm ARM DDI 0406 和对应核修订的 Cortex-R5 TRM DDI 0460、ASR 的集成说明。这里没有把通用编码升级为本芯片已核准执行的 ABI。

| 项目 | 待核对的读取方式 | 报告字段及解释 |
|---|---|---|
| CPU 身份 | [核] `MRC p15,0,Rt,c0,c0,0` 在本版可见。先查 BETA0905 指纹和当前特权任务上下文 | [推] 记录 `CPSR`、`MIDR`、`SCTLR`。MIDR 的 implementer `0x41`、part `[15:4]=0xC15` 支持 Arm Cortex-R5 判断，保留 variant、revision |
| DBGDIDR | [推] `MRC p14,0,Rt,c0,c0,0` | 有效时按调试架构版本 `[19:16]` 解码。常用 BRP 数为 `[27:24]+1`，WRP 数为 `[31:28]+1`。未知版本或无效返回不套公式 |
| DBGDSCRint | [推] `MRC p14,0,Rt,c0,c1,0` | 对实现且允许读取的位报告 `MDBGen[15]`、`HDBGen[14]`、`MOE[5:2]`。内部视图可能屏蔽字段，当前使能、授权和资源数量分列 |
| DBGAUTHSTATUS | [推] 架构候选 `MRC p14,0,Rt,c7,c14,6`。先确认本核有该 CP14 映射及读取权限 | 常用布局从低到高每两位依次为 NSID、NSNID、SID、SNID。`00` 未实现，`10` 实现但当前禁用，`11` 实现且当前使能，`01` 保留。仅按实际实现的安全状态解释，侵入式和非侵入式分开 |
| MFPR / eFuse | [推] 仅允许已确认上电、可读、读取无副作用且有确切用途的地址白名单 | 有了 pad 资料再输出 AF 和原值。默认 `MFPR_JTAG=unknown`、`OTP=skipped`。不扫地址，不开时钟、不选 bank、不切引脚、不写调试寄存器 |

[推] 先用 [入口指纹](../../crates/ec200a-rt/src/lib.rs) 核对 `entry0` 保存的 `0x06B51BBC` 和 `[0x06BF2F84]=0x06ACB071`。先实现有依据的 CP15 读取，CP14 若缺少无陷阱保证或已验证的可恢复异常机制，输出 `skipped`。未实现的 MRC 可能引发 Undefined，未上电 MMIO 可能触发 Data Abort。现有异常记录只能事后诊断，不提供安全的试读恢复。禁止用 `BKPT` 作探测。初版不修改异常向量，也不以失败重启来探测。

**[未] 即使读到 AUTHSTATUS，仍不能零拆罩断言“熔丝锁死”或“硬件断点可用”。** 授权位只是当前授权输入的结果，可能受封装绑带、调试门控或平台安全策略影响。永久状态需厂商明确锁定位及无副作用读法。Monitor Debug 另需比较器、事件路由、可恢复异常入口和任务调度验证。外部 J-Link 还需要物理信号和可达的 TAP/DAP。三者应各自输出结论。

## 3. 路线 A · 不停核的快照回放与线程观测

### 3.1 黑匣子可以回答哪些 GDB 请求

[核] [crash.rs](../../crates/ec200a-rt/src/crash.rs) 与 [启动 ABI §6.7](../abi/boot_abi.md) 中的 `crash` 功能由 `periph_demo` 安装。`[0x07C7F200,0x07C7F3A4)` 共 420 B。`+0x00` 起为 magic、长度、checksum、generation，`+0x10` 为 19 字帧，`+0x5C` 文本长度，`+0x60` 为 256 B 文本，`+0x160` 为 16 个栈字，`+0x1A0` 为 `stack_valid`。热复位保留有现成路径，不能依赖掉电保留。

| 捕获点 | [核] 本版保存内容 | [推] 回放边界 |
|---|---|---|
| 软件断言 `0x0680958C` | `crash_capture_assert` 保存 R0–R11、入口 SP/LR、标识 PC、有限的文本和通过校验的 64 B 栈。保存块里有 trampoline 的 CPSR，未写入记录。R12 被入口补丁占用，SPSR/DFSR/DFAR 槽不可用 | PC 指向 ASSERT 入口，不能当作应用故障行。保留 LR 原始最低位，独立标注返回地址和可能的尾调用。不可用寄存器用 `xx`，不编造调用点或状态 |
| 硬异常 `0x069497A4` | `crash_capture_exception` 仅复制 `0x06C05124` 的 19 字并追加 `EXC`。没有调用 `copy_stack`。此时可能尚未写回原线程 SP/LR、SPSR 及修正 PC | 记录必须区分早期异常帧和已归一化帧。异常栈上的 SP 不能当作线程 SP。早期帧先用于原始寄存器检查 |
| 格式化完成 `0x0683DAFA` | `crash_capture_str` 补文本，对非 ASSERT 可再次复制硬件帧，不复制栈。enhanced 分支可能绕过此处 | 捕获要独立于输出通道，不能保证每次都能得到第二次帧刷新 |

[核] `0x0676DC04` 先在 `0x0676DC0C..0E` 将异常 LR 拷到 PC 槽，`0x0676DC10` 才调用已挂钩的 `0x069497A4`。返回后 `0x0676DC14` 写 SPSR，模式为 `0x11/0x12/0x13` 时在 `0x0676DC28..36` 取对应 bank 的 LR、SP，`0x0676DC44` 才写回修正 PC。`0x0676DBE8` 对类型 1 减 4，对类型 0 按 T 位减 6 或 8，其余减 0。这是本版软件的换算，不能在 GDB 端重复应用，也不能把它直接用作断点恢复协议。

[推] 保留最早的原始帧作为兜底，后续需另验证一个归一化完成且覆盖所需分支的采样时点。记录来源、捕获阶段、寄存器有效位图、异常种类、原地址、栈长、截断原因、固件和 ELF 标识。真实线程 SPSR 可用时才将其作为被打断线程的 CPSR。对 ASSERT 另定义入口状态语义。禁止混拼不同事件或在重启后借当前线程补齐旧寄存器。

| 栈容量 | 沿用原布局只改栈长时的最小记录长度 | 从 `0x07C7F200` 起的结束地址 | 按 32 B 向上取整的结束地址 |
|---|---|---|---|
| 64 B | 420 B | `0x07C7F3A4` | `0x07C7F3C0` |
| 512 B | 868 B | `0x07C7F564` | `0x07C7F580` |
| 1024 B | 1380 B | `0x07C7F764` | `0x07C7F780` |
| 1536 B | 1892 B | `0x07C7F964` | `0x07C7F980` |

[核] 表中计算为 `0x160 + 栈容量 + 4`，未计新版元数据。当前记录的 14 次 DCCMVAC 与此吻合。[未] **新增地址均未获分配保证。** p3 中 `0x06760ACC`、`0x06766C54`、`0x067CD60C` 等从 `0x07C7F000` 按偏移访问，OBM 多处持有 `0x07C7FFFF`。p3 `0x069D5850` 的字面值 `0x07C7F4B7` 周围像数表，未见确定的指针引用。既不能据此认定占用，也不能凭没有精确 xref 就宣布安全。需核查整个复位链对高端保留 RAM 的块清零、动态偏移及别名，先取得明确所有权再做保留验证。现阶段仍以 420 B 为界。

[推] 下一版写入直接落到已获准的目标缓冲，沿用 `magic → checksum → DCCMVAC → DSB`，记录长度、版本和有效标记参与校验。独立断言栈仅 1024 B，禁止在栈上构造整份扩展记录，回放也应分块。检查 4 字节对齐、地址加法溢出、[OSLO_STACK_RAM](../../crates/ec200a-sys/src/addr.rs) 或 APP 可用区和任务真实栈边界的交集，取从 SP 向高地址的有效前缀。无效则保留原因。限制关中断时间，捕获端不做串口、socket、分配、OS 调度、日志或 GDB 协议。故障本身仍可能复位，零停核指调试器不主动 halt CPU。

### 3.2 ThreadX 线程枚举

[核] `0x06838BEA` 的 OSA 创建包装分配 188 B，名字分配 9 B、有名时最多拷 8 B 再补 NUL，优先级按该层输入加 3。`0x0693D430` 检查第 11 参为 188，在抑制抢占的区间内按 count 和 `tcb[34]` 遍历。`0x06941874` 初始化对象并在屏蔽 IRQ 后插入双向环。`0x06941A40` 清 magic、摘链、更新头和计数。`0x06847F60` 初始化这些全局槽。下列符号是按行为恢复的 ThreadX 语义名，不要求镜像有同名导出。

| 全局槽地址 | [核] 含义 | 读取注意事项 |
|---|---|---|
| `0x06B47A8C` | `_tx_thread_current_ptr` | 当前 TCB 指针，空闲或切换时可能为 0。该任务的保存 SP 可能已经过期 |
| `0x06B47A90` | `_tx_thread_execute_ptr` | 调度器将选取的任务，可与当前不同 |
| **`0x06B47A94`** | **`_tx_thread_created_ptr`** | 这里存首个 TCB 的指针，不能把槽地址当成 TCB 本体 |
| **`0x06B47A98`** | **`_tx_thread_created_count`** | 32 位数量，与回到起点、双向链接及本地上限共同验证 |
| `0x06B47AA0` | `_tx_thread_preempt_disable` | 调度保护计数。观测代码不得改写 |
| `0x06B47AA8` | `_tx_thread_system_state` | 系统初始化或中断嵌套状态。仅从正常任务发起请求 |

[核] 本版 TCB 跨度 `0xBC`，小端，指针和下表字段均为 32 位。`0x06946A90` 的恢复路径、低地址调度器和删除路径可交叉检查创建时赋值。

| 字节偏移 | 意义和限制 |
|---|---|
| `+00 / +04` | ID `0x54485244`（THRD 数值）和调度运行计数，后者在低地址 `0x7960..0x796C` 增加 |
| `+08` | 保存帧最低地址 `saved_sp`，切出时写、调度时读 |
| `+0C / +10 / +14` | 栈起点、**含末字节**的终点、长度。创建用 `(n & 0xFFFFFFFC) - 4`，末字节为起点加长度减 1 |
| `+18 / +1C` | 剩余与重装时间片，不能由此推出 CPU 占用率 |
| `+28` | 线程名指针。OSA 包装的 8 字节规则不外推到所有内核对象，须限长和校验可读区 |
| `+2C / +30` | 当前优先级、状态。创建先置 3，恢复可置 0，删除要求 1 或 2。[推] 按 ThreadX 常用定义分别为 suspended、ready、completed/terminated。其余先显示原值，运行中另比对 current |
| `+3C / +44 / +48` | 抢占阈值、入口地址、入口参数 |
| `+88 / +8C` | created_next / created_previous，单节点时均指向自身。不要沿 ready 链枚举 |
| `+94 / +98 / +B8` | 初始优先级、初始阈值、OSA 是否代为分配栈的标志。最后一项限该包装路径 |

[核] OSA 的任务句柄与裸 TCB 要分清。`0x06838BEA` 将 TCB 指针存入输出槽。创建链能覆盖仍挂在链上的 ThreadX 对象，无法列出已删除任务、ISR 或每个 Embassy future。`rust_main` 经该命名规则可能显示为 `rust_mai`，不能把名称当作唯一线程 ID。

<a id="stacks"></a>

#### 3.2.1 ThreadX 栈高水位

[核] [stacks](../../tools/ec200a-cli/src/stacks.rs) 仅读取已有的 BETA0905 Ramdump 目录（DDR、EE，DTCM 可选），可在仓外直接运行。分析无需连接模组、GDB 或 SDK。以下命令使用同一份快照和采集当时的 ELF，最后一行填入 APP 行的 `ENTRY` 值。

```text
ec200a-cli stacks --dump <dump-dir> --sort free --top 20
ec200a-cli stacks --dump <dump-dir> --elf <matching.elf> --filter net --warn-pct 80
ec200a-cli stacks --dump <dump-dir> --elf <matching.elf> --top 1024 --json
ec200a-cli size --elf <matching.elf> --call-graph --entry <0xENTRY>
```

[核] 默认按峰值百分比 `pct` 降序显示前 20 行。`--sort used` 按峰值字节降序，`size` 按栈大小降序，`free` 按剩余字节升序，优先查看零余量。`--filter` 按线程名子串匹配，忽略 ASCII 大小写。`--warn-pct` 接受 0 到 100 的整数，达到阈值即 `WARN`。汇总在过滤后、截取前计算，`--top 0` 只看汇总。`--json` 用 `null` 表示无法确定的值。线程名、地址和快照均限本地分析，公开报告只保留汇总。

**[核] 填充和指针。** `0x0694188C` 置 `0xEF`，`0x06941898` 调用 `0x06947190` 扩展填充值并经 `0x06809108` 填满原始申请区。`0x0694189C..A0` 将可用长度裁为 `(n & ~3) - 4`，`0x069418CC..DC` 写入上表的栈界。`0x0688F718..0x0688F788` 写入 72 B 初始帧。调度器在 `0x7974` 读、`0x7A04` 写 `+08` 的保存 SP。两份样本各 187 个 TCB 的 `+90` 均为零。`+7C` 有时指向本栈，但 `0x0694095C` 在等待路径写入该槽，不能据此认定为水位。[推] 本构建没有可用的 `tx_thread_stack_highest_ptr`。[未] 其编译选项及其他固件版本的偏移。

[核] [快照解析器](../../tools/ec200a-cli/src/dump.rs) 校验 THRD、4 B 对齐、TCB 全跨度、双向环和计数（上限 1,024），坏环直接报错。逐线程检查区间、加法溢出、映射和 SP。`stack_end` 包含末字节，故用 `end = stack_end + 1`。当前线程取 EE 的 SP，其他线程取 `+08` 原始保存值，`current_used = end - SP` 包含切出帧的 44 或 72 B，不加回 §3.3 的恢复偏移。

| `measurement` | 计算与限制 |
|---|---|
| `measured` | [核] 从 `stack_start` 逐字节数连续 `0xEF`，遇首个异值停止，所得为 `free_bytes`。`peak_used = stack_size - free_bytes`，`peak_pct = peak_used × 100 / stack_size`。栈内部填充不计入余量 |
| `unknown` 且 `OVERFLOW_RISK` | [推] 首字节被改写，且符合至少一条填充线索（高端保留字全为 `0xEF` 或栈内仍有连续 16 B 填充）。此时前缀为 0 B，峰值未知。栈底可能另作他用，不能据此断言发生溢出 |
| `unfilled` | [推] 前缀为零且没有上述填充证据，无法区分未填充与完全覆盖，余量和峰值均未知 |
| `unknown` | [核] 区间非法或未导出、SP 异常、非当前线程运行计数为零、全栈未动或推算峰值小于当前占用时，不报峰值 |

**[核] 与[静态调用链](#diagnostics)对照。** 指定 `--elf` 后按 §3.5.1 逐段比对只读 `PT_LOAD`，错配拒绝分析。线程入口 `+44` 清除 Thumb 位后落在已比对的可执行段内才标亮 `APP`。`ENTRY`（JSON 的 `graph_entry`）可跟随一层已识别的 APP 跳板，例如从 `rust_task_stub` 到 `rust_main`。JSON 同时保留原始 `entry`。无 ELF 时 `app` 和 `graph_entry` 均为 `null`。若入口在 OSLO 包装函数内或缺少函数符号，无法据此确定具体业务函数。

[核] 两份历史样本各枚举到 187 个线程，均无运行计数为零的线程。每份有 186 个栈可读（DDR 184、DTCM 2），184 个能估算峰值，中位数 15.46%，最高 83.99%，其中 2 个达到 80% 告警线（83.99% 和 82.01%），可测项的最小剩余填充为 344 B。另有 2 个零前缀风险和 1 个栈未导出。配对 ELF 在每份样本均识别 3 个 APP 线程，三个入口都能定位静态链。两份样本中这些线程的填充水位估计从 5.37% 到 39.54%，均低于默认告警线。公网测试仅使用[合成快照](../../tools/ec200a-cli/tests/offline.rs)，真实样本测试 `stacks_paired_net_demo` 默认忽略。

[未] 填充法会漏掉只移动 SP、未改写内存的保留区，也可能把栈底的其他写入误判为峰值。快照时点、负载覆盖和切换时序均会影响结果。创建环不包含独立中断栈、已删除线程或单个 Embassy future。静态链也无法覆盖全部间接调用、OSLO 和中断栈。两者都不能独立证明最坏栈深或据此直接缩栈。

### 3.3 两种上下文帧与非停核一致性

[核] 启动 `0x067CCE32..0x067CCE46` 把 p5 起始 `0xD6BC` 字节从 `0x06B02F58` 复制到地址 0，见 [低地址重定位依据](../net/net_firewall_abi.md)。下表使用**运行低地址**。在原始 `oslo_p5.bin` 上按文件偏移作 ARM 反汇编即可复核。令 `S=*(TCB+8)`，`w[i]=*(u32 *)(S+4×i)`，以下 SP 是恢复完成后的值。

| 情况 | 保存与恢复证据 | [核] 布局与 [推] GDB 重建 |
|---|---|---|
| 主动切出，`w[0]=0` | `0x79D0..0x79D8` 保存 `{0,CPSR,R4..R11,LR}`，`0x7A04` 写 SP。`0x79A0..0x79A8` 出栈并 `BX LR` | 11 字、44 B。`w[1]` 为 CPSR，`w[2..9]` 对应 R4–R11，`w[10]` 为 LR，`SP=S+44`。续行 PC 可据 LR 及其 bit0 推导，标为合成。R0–R3、R12 未保存 |
| IRQ 抢占，`w[0]=1` | `0x6648..0x6650` 保存 SPSR 并将 IRQ LR 减 4。`0x655C..0x65A0` 在 IRQ/SVC 间切换并保存任务帧，`0x7990..0x799C` 恢复 | 18 字、72 B。`w[1]` 是原状态，`w[2..14]` 为 R0–R12，`w[15]` 为 LR，`w[16]` 为恢复时覆盖的临时槽，`w[17]` 为 PC，`SP=S+72`。不能再减 4 |
| 新建未运行 | `0x0688F718` 生成 `S=(stack_end & 0xFFFFFFF8)-72`，`w[0]=1`，`w[12]=stack_start`，`w[17]=0x3420` | 与长帧形状相同，PC 指向启动壳。用 run count、入口和状态交叉标记，不能当作曾被 IRQ 抢占 |

[核] `0x7938` 取 execute，`0x795C` 更新 current，`0x7974` 装入 SP，`0x7988..0x799C` 按首字分支。[推] 仅接受已验证标记 0 和 1，未知帧或不完整帧标记 unavailable。未从这些保存路径证实 VFP/NEON、额外寄存器组或其它异常任务帧的布局。主动帧所见 CPSR 是切换例程现场，模拟 `BX` 后的 T 位必须依据续行地址，保留原值供核对。

[推] 建议把 `info threads` 做成一次采样对应一代只读快照。

1. 正常任务内检查底座指纹、系统状态和白名单，固定数组容量，限制总节点数、每次读取的字数与关 IRQ 时间。头与 count 均为 0 时返回空，二者矛盾则丢弃。线程 ID 只在本代内有效。
2. 在极短的纯内存临界区中验证对齐、完整 `0xBC` 范围、ID、栈界和链接。校验目标指针后才读 `next.prev` 和 `prev.next`。每批从有效头重新核对，锁外只保留数值副本，不跨解锁保留可解引用的引用。首尾复查 head、count、current、run count、状态和保存 SP。检测环断裂、重复地址、上限截断或中途变化就标为不稳定，限制重试。
3. 对已切出的任务只取已确认完整的帧，优先提供列表和顶帧。深栈分片要逐片重验证身份与运行代数。双采样仍不能排除释放后同址复用或 DMA 修改，无法证明生存期时跳过栈读取。绝不以长时间关 IRQ、改抢占计数或挂起系统线程换一致性。current 只能通过自身协作采样或现成异常帧提供寄存器。
4. 退出临界区后再格式化、入队、触发 `WakerSlot::wake()`、写串口或经 `net_reactor` 发送。不得在临界区调用 `ql_*`、信号量、锁、分配器或调度函数。遵守 `IRQ1`，避免 `utilities.c:2167`。采样自身耗时、高水位和丢弃数可读，不宣称同一时刻冻结了全系统。

### 3.4 本机 GDB 离线验证

[核] [release 配置](../../Cargo.toml) 保留 `debug=2`，使用 `opt-level="z"` 和 LTO。[链接脚本](../../crates/ec200a-rt/link.ld) 丢弃 `.ARM.exidx/.ARM.extab`。实际检查五个 `dist/<Example>/<Example>.elf`，均有 `.symtab`、`.debug_info`、`.debug_line`、`.debug_frame`。用 `arm-none-eabi-readelf --debug-dump=frames` 统计该节 FDE（描述某段 PC 范围如何还原调用帧的记录），`bringup` 48、`embassy_demo` 115、`os_demo` 97、`net_demo` 298、`periph_demo` 296。FDE 数量不等于函数数或完整覆盖率，汇编桩、内联、尾调用和 OSLO 都可能限制 `bt`。

[核] 主机使用 Arm GNU Toolchain 15.2.Rel1 的 `arm-none-eabi-gdb`。以下合成栈试验使用归档的 `dist/net_demo-4721b65/net_demo.elf`，SHA-256 前 16 位 `4256dfebca5c8860`，raw 为 `489718674805dd31`。`info line rust_main` 定位到 `0x0733D780` 和 `net_demo/src/main.rs:1133`，覆盖入口的 FDE 长 2800 B。`objdump` 在 `0x0733D780..0x0733D78C` 依次看到压入 R4、R5、FP、LR 共 16 B，建立 FP，再减 168 和 1024。函数序言总占用 **1208 B**，旧 LR 位于新 SP 加 `0x4B4`。

[核] 离线试验用 GDB 的 `target remote |` 启动本机标准输入输出管道对端，未打开任何监听端口。测试输入为两条**合成线程**，只读内存来自对应 APP raw 和合成栈。线程 1 的 PC 与 LR 均设为 `0x0733D7B8`，SP 为 `0x07100000`，FP 为 `SP+1200`，CPSR 为 `0x13`，R12 缺失。在 `SP+1204` 处放入小端测试值 `0x06809617` 后截取不同长度。线程 2 的 PC 设为 `0x07330038`。这些数值用于协议测试，不表示真实调用关系。验证结果如下。

| 测项 | 主机观察 |
|---|---|
| `info threads`、`info registers r12 sp pc` | 两条线程均出现，第一条定位到内联的 `ec200a_hal::port3::open`，第二条为 `entry0`。R12 为 `<unavailable>`，SP、PC 均与注入值一致 |
| 栈 1024 B 和 1204 B，`bt 3` | 显示 `port3::open` 和 `net_demo::rust_main`，在 `0x071004B4` 读不到保存 LR，停止。前两行包含内联信息，不能据此认定已跨过物理栈帧 |
| 栈 1208 B 和 1536 B，`bt 3` | 出现 `#2 0x06809616 in ?? ()`。1208 B 时 `x/wx 0x071004b4` 读回 `0x06809617`。最低位用于 Thumb 状态，显示地址与原始字有别。更深处报前一帧相同，未获得 OSLO 的有效回溯 |

[核] GDB 有主机 CP1252 转 UTF-32、重读符号和源码时间戳较新的提示。上面仅验证本地 ELF、raw 与合成数据的兼容性，已逐节比对可装载字节，未据时间戳推定真机版本。[推] 每次构建需配对存档 ELF、raw 摘要、构建标签和源码版本。512 B–1 KiB 可做局部定位，深栈更适合在合法 RAM 内按需采样。不能为了超过这个样本的 1208 B 门槛直接占用更多保留 RAM。

### 3.5 主机只读 RSP 和实测结果

[核] 在仓库根按 §1 初始化后，执行 `cargo --offline ec200a gdb --crash tools/scratch/crash.log --listen 127.0.0.1:2333`。可省略 `--listen` 使用同一默认地址，只允许 IPv4 回环。`--stdio` 和 `--listen` 互斥。`--crash -` 从标准输入读到 EOF，适用于独立 TCP 服务。对文件输入附加 `--elf dist/periph_demo/periph_demo.elf` 会自动拉起 GDB，文本模式没有用于校验版本的 DDR，也不生成 OSLO 展开规则。应自行保留与故障固件配对的 ELF 和源码。

[核] 独立服务模式下，在另一终端执行 `arm-none-eabi-gdb -nx -nh dist/periph_demo/periph_demo.elf`，然后连接本机回环地址。

```text
(gdb) target remote 127.0.0.1:2333
(gdb) info threads
(gdb) info registers
(gdb) x/4wx $sp
(gdb) info line rust_main
(gdb) bt
(gdb) detach
```

也可用 `Get-Content -Raw -Encoding utf8 tools/scratch/crash.log | cargo --offline ec200a gdb --crash -` 读到 EOF 后监听。`--listen 127.0.0.1:0` 分配空闲端口。仅接受一个会话，重连需重新运行。共享主机建议用 `--elf` 默认的私有管道。

[核] `--stdio` 要求显式日志文件或 `--ramdump` 目录，标准输入输出独占给 RSP，摘要及 FATAL 文本走 stderr。日志允许带时间戳和串口前缀。遇 `CRASH generation=... text_len=...` 开新记录，取末代，遇 `CRASH no record` 作废旧记录。无头片段需单独提供，至少有 PC、LR、SP。`text_len` 为原样元数据，原文本无完整性校验，不能从节选推断截断部分。保存 R0–R11 和逐行 `[SP+0x...]` 数据，支持更大偏移、空洞、缺行和无栈。冲突值、未对齐的栈行或 32 位地址溢出报错。禁止把当前 RAM 或零填充值拼入旧现场。

| 协议部分 | [核] 当前行为 |
|---|---|
| 协商 | `$payload#cc`、ACK/NAK 和重发。`qSupported` 仅声明 `PacketSize=1000`（十六进制）与 `qXfer:features:read+`。target.xml 描述 ARM R0–R15 和编号 25 的 CPSR。未知包返回空响应 |
| 线程和结束 | `?` 给合成停止状态 `T05thread:1;`，`qC` 报告故障线程。`qfThreadInfo/qsThreadInfo` 每页最多 128 项，`qThreadExtraInfo` 给名称与来源，`Hg` 选择寄存器组，`T/Hc` 校验线程。文本仅一项。`D` 回复 OK 后结束，`k` 只关闭本次服务。Ctrl-C 不停核 |
| 只读 | `g` / `p` 返回 32 位小端，每个缺失寄存器为 `xxxxxxxx`。保留 LR 原值。文本的 SPSR/DFSR/DFAR 作为附加字段解析。`m` 读取文本的 SP 相对快照或 Dump 映射，单次至多 2048 B，空洞或越界返回 `E14`。APP 符号和行号由本机 ELF 提供 |
| 拒绝 | `M/X/G/P`、`Z/z`、运行、单步、复位、`vFlash*` 及远程命令等返回 `E01`。不提供任何对模组、外设或主机地址空间的访问 |

[核] 按 §1 运行 [单元测试](../../tools/ec200a-cli/src/tests.rs) 与 [进程级测试](../../tools/ec200a-cli/tests/offline.rs)，覆盖坏校验、NAK 重发、写拒绝、稀疏及截断输入、合成大栈、记录换代和两次真实 GDB 批处理。两条 `utilities.c:2167` 输入均为 `e19adff` 真机日志节选，仅含 PC、LR、SP、R6–R9、首行四个栈字和 FATAL。两次都读到 `PC=0x0680958C`、`LR=0x06809617`、`R6=0x0733A8CC`、`R7=0x0733ACE0`，R0、R12、CPSR 等均为 `<unavailable>`，最后成功 `detach`。

| 输入与通道 | 读回结果 | 独立检查本机 ELF 的 `info line rust_main` |
|---|---|---|
| SPI0，文件 + stdio | `SP=0x071846FC`，`R9=16`，`070E0200 200001D3 0733A8CC 0683D553`，FATAL 末尾 `0x37f3` | `net_demo`，`0x0733D598`，`examples/net_demo/src/main.rs:1184` |
| I2C，stdin + 回环 TCP | `SP=0x0716487C`，`R9=1`，`07127EC0 200001D3 0733A8CC 0683D553`，FATAL 末尾 `0xd85` | `periph_demo`，`0x0733AB64`，`examples/periph_demo/src/main.rs:1070` |

[核] 对本机留存的 `dist/periph_demo-e19adff/periph_demo.elf` 单独执行 `info symbol`，R6 对应 `embassy_executor::raw::waker::VTABLE`，R7 对应 `periph_demo::command_task::POOL`。表内两套当前 ELF 只用于验证协议与 APP 的符号加载。故障 PC/LR 在 OSLO 内，显示 `??` 合理。`utilities.c:2167` 来自断言文本，两份节选各只有 16 B 栈，无法据此还原完整调用链。

#### 3.5.1 原厂 Dump 目录回放

**[核] 一键交互回放。** 在仓库根执行下例，指定与采集配对的 APP ELF。Rust CLI 使用 PATH 上的 `arm-none-eabi-gdb`。默认通过 stdio 管道提供只读快照，无设备访问，无需监听 TCP、GDB Python、汇编器或链接器。

```text
cargo --offline ec200a gdb --ramdump tools/scratch/rust_ramdump_20261227 --elf dist/net_demo-4721b65/net_demo.elf
```

[核] 进入 GDB 后执行 `info threads`、`thread 184`、`bt`、`frame 4`、`info frame`，用 `detach` 和 `quit` 结束。线程号只对该样本有效。使用 `--batch` 时可重复传 `-ex` 追加本地 GDB 命令，工具自动追加 `detach`。调试命令来自本机操作者，不能从不可信文件复制执行。

[核] `--ramdump` 搭配 `--elf` 时自动验证配对。Rust CLI 可显式传 `--listen 127.0.0.1:0`，由同进程服务已校验的内存快照，另起 GDB 连接本机动态端口。加载器先校验 APP 是小端 ARM ELF32，并逐字节比对非空只读 `PT_LOAD` 段与 DDR。段越界、缺可执行代码或字节不符都会在启动 GDB 前报错。父进程对 DDR 取 SHA-256，stdio 子进程重新打开后复核，防止两次读取间镜像被替换。GDB 启用 `-nx -nh -iex "set auto-load off"`。辅助 ELF 和初始化命令只写进 `tools/scratch/gdb-*/` 的一次性目录，随 GDB 进程退出清理。七个展开位置的校验规则见 §3.5.2。

**基础 RSP 回放。** 省略 `--elf` 不加载辅助 CFI。`--ramdump` 与 `--crash` 互斥。运行 `cargo --offline ec200a gdb --ramdump tools/scratch/capture --listen 127.0.0.1:2333`，在另一终端启动 GDB。目录来源与接收条件见 §4.3.4。

```text
arm-none-eabi-gdb -nx -nh dist/net_demo/net_demo.elf
(gdb) target remote 127.0.0.1:2333
(gdb) info threads
(gdb) info registers
(gdb) bt
(gdb) x/16wx $sp
(gdb) x/4wx 0x06b47a8c
(gdb) x/4wx 0xb0020000
(gdb) thread 2
(gdb) bt
(gdb) detach
```

[核] [dump.rs](../../tools/ec200a-cli/src/dump.rs) 仅加载 §4.3.5 的 DDR、EE 和 DTCM 三个已定位文件，文件名忽略大小写。严格核对长度、DDR 中 `0x0676CBAE` 和 `0x06941874` 的各 16 B 指令、EE 魔数、反和、DDR 与独立 EE 的 764 B 正文一致性，拒绝无已核实寄存器布局的类型。两处指令是版本防误用检查，不验证 APP 与 ELF 配对。缺 DTCM 的既有样本可带告警回放 DDR，存在但长度错误则拒绝。EE 的 512 B 栈副本与同址 RAM 不同时告警，`m` 始终提供 RAM 原值，绝不拼接两个采样时点。

[核] 线程 1 固定为 EE。350 显示 `EE ASSERT handler`，450 显示 `EE exception`。按 §3.2 的创建环枚举，检查 head/count、上限 1024、TCB 对齐和跨度、THRD、双向链接及准确闭环。坏环退到 EE 并告警。current 的栈界与 EE SP 相符时合并，无法对应时单列 current 且寄存器不可用。其余按 §3.3 解帧，坏 SP、栈界或帧标记只令对应任务失去寄存器。主动帧按 `BX LR` 合成续行 PC 和 T 位，IRQ 使用已修正 PC。任务 ID 只在本次回放有效。不能从链上恢复已删除任务、独立 ISR 或任意 future。

[核] §1 的主机测试包含 [YModem 模拟](../../tools/ec200a-cli/src/ymodem/tests.rs) 和 [快照回放](../../tools/ec200a-cli/src/tests.rs)。默认测试使用[合成 APP 和三个 TCB](../../tools/ec200a-cli/tests/common/mod.rs)，DDR 文件逻辑长度与真机表一致。YModem 测试用内存发送端模拟分片、首包等待、CRC/反码/序号错误、短包、重发、回绕、重复 EOT、同名切片、占位长度、危险文件名、错误端口和损坏 EE，三份核心文件合计 **33,587,976 B**。快照测试覆盖坏环、坏帧、缺失区段、多页、EE 校验和跨界访问。仅本地扩展测试嵌入当前 `net_demo.raw.bin` 并使用 ARM GDB 和 `net_demo.elf`。其中 `arm-none-eabi-readelf -Ws` 从当前 ELF 取 `rust_main + 0x38` 和 `__bss_start`，允许平坦镜像末尾与 BSS 之间的对齐填充。

| 合成镜像操作 | [核] 本机 ARM GDB 观察 |
|---|---|
| `info threads`、`thread 2`、`thread 3` | `rust_mai` 为 EE，`writer` 主动切出，SP=`0x07105000`、R4=`0x44`、R0 不可用。`reactor` 为 IRQ，SP=`0x07109000`、R12=`0x99` |
| EE 和 IRQ 两次 `bt 3` | `port3::open → net_demo::rust_main → #2 0x06809616`。读到 `SP+1204` 的 `0x06809617`，穿过 1208 B 序言。测试在合成 OSLO 返回点停止，GDB 提示相邻帧相同，不能据此推断更深 OSLO 调用链 |
| `set language c` 后 `x/wx &__bss_start`、`x/wx 0xb0020000` | 分别读回合成 `0xCAFED00D` 和 `0xD7C01234`，切回线程 1 后正常 `detach` |

#### 3.5.2 真机回放与 Rust 源码定位（2026-12-27）

**[核] 两份真机样本使用同一个 APP ELF。** 以下寄存器、任务表和全局变量细节来自首份 `tools/scratch/real_ramdump_20261227`，通过 §3.5.1 的一键入口和基础 stdio 管道核对。第二份 `tools/scratch/rust_ramdump_20261227` 使用 release CLI 一键回放，差异见下表。本机另存的 `dist/net_demo-4721b65/net_demo.elf` 的 SHA-256 为 `4256dfebca5c886064a22b47087b3abc5322fdfa76f881ae09e8d7191bed53ff`。ELF 文件区间 `[0x10000,0x2B2E8)` 的 `.header/.text/.rodata` 与 DDR `[0x07330000,0x0734B2E8)` 逐字节相同。采集时 `crates/` 和示例源码相对 `4721b65` 无差异。核对旧行号时使用对应版本的源文件。GDB 的 CP1252 转码、重读符号及源文件时间较新提示不影响这两项比对。

[核] `info threads` 分页列出 **187 项**，逐项核对名称、TCB、优先级及状态与解析结果一致。`0x06B47A94` 的 head 为 `0x06D64854`，相邻 count 为 `0xBB`，双向创建环闭合。`current=0x0700A1E0` 合并到 EE 线程。状态码 0/1/3/4/5/6/7 各有 4/3/3/3/95/60/19 项，共 184 个主动切出帧、1 个 IRQ 帧、1 个 EE 现场、1 个仅有元数据。名称按设备原文保留。

| GDB ID | 名称 | TCB | 优先级 / 状态 | 来源和恢复的 PC |
|---|---|---|---|---|
| 1 | `ATChanT` | `0x0700A1E0` | 73 / 0 | EE ASSERT handler，`0x06949828` |
| 75 | `tcpip_th` | `0x07076000` | 83 / 7 | `<unavailable>`，见下文 |
| 145 | `DTCERRORHISR` | `0x0709F8C0` | 0 / 6 | IRQ，`0x069422FC`，SP `0x070A01D0` |
| 184 | `rust_mai` | `0x070E0100` | 103 / 6 | switch/BX，`0x00007460` |
| 186 | `net_reac` | `0x070A1F20` | 104 / 4 | switch/BX，`0x0693D3D4` |
| 187 | `net_bg` | `0x070A0C40` | 103 / 4 | switch/BX，`0x0693D3D4` |

[核] **第二份样本。** 真实 `arm-none-eabi-gdb` 批处理用时 26.0 秒，退出 0。`contexts=187`，逐一核对编号 1–187，184 个主动帧、1 个 IRQ、1 个 EE、1 个栈不可用。`state=0/1/3/4/5/6/7` 的任务各有 7/3/3/1/95/59/19 个。IRQ 为 94 号 `L1SimDri`，145 号此时为主动帧。线程名、状态和 TCB 应从各自的创建环读取。

| GDB ID / 名称 | 第二份样本 TCB | 优先级 / 状态 | `7/7 sites verified` 后的实际回溯 |
|---|---|---|---|
| 1 `ATChanT` | `0x0700A1E0` | 73 / 0 | 原厂 C 断言 `quec_atcmd_general.c:4593`，`ee_save → ee_entry → assert_entry → 0x06A21B9A`，`[SP+44]=0x06A21B9B` |
| 184 `rust_mai` | `0x070E0100` | 103 / 0 | `embassy.rs:425 → net_demo::rust_main`（`main.rs:1326`），`frame 4` 的 `[SP+1204]=0x00003460`，通过 1,208 B 序言 |
| 186 `net_reac` | `0x070E0500` | 104 / 0 | `task.rs:99 → net_reactor_entry`（`async_io.rs:408`） |
| 187 `net_bg` | `0x070D2820` | 103 / 0 | `task.rs:99 → net_bg_worker`（`main.rs:427`），正常 `detach` |

[核] 两份清单的唯一告警 `tcpip_th: bad stack bounds` 来自映射覆盖检查。栈 `[0xB00282D4,0xB00292D0)` 长度 `0xFFC`，保存 SP `0xB00291E4` 落在栈内，整段却在 `COM_DTCM.BIN` 的末端 `0xB0028000` 之后。GDB 切至线程 75 也明确显示 SP、PC 不可用。没有证据表明创建环或该栈损坏。未补零也未放宽地址检查。

**[核] 故障线程和全局变量。** 只加载 APP ELF，`thread 1` 的 `info registers` 与 `bt` 给出以下现场。`x/s $r1` 为 `quec_atcmd_general.c`，R2 为 4593，和 EE 摘要 `0,quec_atcmd_general.c,L:4593` 相符。

```text
r0..r3   06C05124 06A21DB4 000011F1 0000000D
r4..r7   06A21DB4 000011F1 06A21DCC 06A21DB4
r8..r11  00000004 0000000B 06B21856 00000003
r12      0000000A  SP=06C07938 LR=0676E217 PC=06949828 CPSR=20000153
#0 0x06949828 in ?? ()
#1 0x0676e216 in ?? ()
(gdb) x/wx $sp+44
0x6c07964: 0x06a21b9b
(gdb) x/uw &'ec200a_hal::net::async_io::REACTOR_TICKS'
0x734c72c <...REACTOR_TICKS>: 1386557
```

[核] `0x06949820` 保存寄存器时没有压栈。`0x0676E1E6` 和 `0x0680958C` 各压 24 B，`[SP+20]=0x068095DD`，**`[SP+44]=0x06A21B9B`**。后者对应 `0x06A21B96 BL 0x0680958C` 的 Thumb 返回地址。EE 自身 LR 指回 `0x0676E216`，不可将这两个 LR 混用。`REACTOR_TICKS` 比断言前最近心跳的 1,386,533 大 24，`REACTOR_CLAIM/READY` 均为 1。`x/wx &__bss_start` 在 `net_demo::STATE` 首字读到 0，DTCM 首字也能直接读回。

**[核] 原生 `bt` 与补充展开信息的区别。** 三个 APP 线程切出时都在 OSLO 等待。仅有 APP ELF 时，GDB 在 `0x7460` 或 `0x0693D3D4` 报 `previous frame identical`，不会自动跳回 Rust。一键模式由 [cfi.rs](../../tools/ec200a-cli/src/cfi.rs) 生成单个辅助 ELF，`add-symbol-file` 加载七个窗口，每个仅覆盖返回点前后各 4 B。下表给出按实际指令核实的 DWARF 调用帧信息（CFI）。标签为分析用名，未修改 RSP、镜像、寄存器或栈，也未写入预期返回值。

| 本机标签 | 展开 PC | 指令证据 | 调用者 SP / 返回地址 |
|---|---|---|---|
| `ee_save` | `0x06949828` | ARM `0x06949820` 存寄存器到 R0 指向的区 | SP / LR |
| `ee_entry` | `0x0676E216` | Thumb `0x0676E1E6` 压 R2–R6、LR | SP+24 / [SP+20] |
| `assert_entry` | `0x068095DC` | Thumb `0x0680958C` 压 R4–R8、LR | SP+24 / [SP+20] |
| `tx_wait` | `0x00007460` | ARM `0x7398` 压 R4、LR，`0x745C` 调度 | SP+8 / [SP+4] |
| `osa_wait` | `0x0680AE84` | Thumb `0x0680AE54` 压 R1–R5、LR，经 `0x068483D0 → 0x06838720` 尾转 `0x7398` | SP+24 / [SP+20] |
| `ql_wait` | `0x06A860B4` | Thumb `0x06A86096` 压 R4、LR | SP+8 / [SP+4] |
| `tx_sleep` | `0x0693D3D4` | ARM `0x0693D348` 压 R4、LR，`0x0693D3D0` 调度 | SP+8 / [SP+4] |

[核] `cfi.rs` 在主机上临时生成小端 ARM ELF32。每处各有 8 B 指令节、ARM/Thumb 映射符号和分析标签。共享一个 DWARF v1 CIE，`.debug_frame` 中七个 FDE 各自定义 CFA（SP 加压栈字节数），记录被保存的非易失寄存器与 LR 相对 CFA 的偏移。`ee_save` 直接沿用 LR。只将易失寄存器的压栈槽计入深度，不推断其调用前值。没有可供下载的程序段。

[核] **每处独立校验。** SHA-256 常量来自 BETA0905 归档，和本板 DDR 的 `[函数入口,展开 PC+4)` 比对，包括真实压栈序言、调用及续行指令。低地址 `tx_wait` 从 `0x06B02F58+0x7398` 取重定位源。匹配时才拷贝末 8 B，FDE 覆盖 `[PC-4,PC+4)`。低地址本身未导出，故对已配对的 ELF 启用 `set trust-readonly-sections on`，由 GDB 读取验证过的指令节。单处不符会告警并省略该节、符号及规则，全部不符则只做基础回放。§3.5.1 中两处镜像版本检查仍为硬性条件。**只覆盖表列位置，不推及任意 OSLO 函数。**

```text
thread 1    06949828 → 0676E216 → 068095DC → 06A21B9A
thread 184  00007460 → 0680AE84 → 06A860B4
  #3  073428EC  ec200a_rt::embassy::run                   embassy.rs:425
  #4  0733E168  net_demo::rust_main                        main.rs:1326
  #5  00003460  ??
thread 186  0693D3D4 → Task::sleep_ms (task.rs:99)
  #2  07341EC4  ec200a_hal::net::async_io::net_reactor_entry  async_io.rs:408
thread 187  0693D3D4 → Task::sleep_ms (task.rs:99, ms=10)
  #2            net_demo::net_bg_worker                    main.rs:427
```

[核] 线程 184 从 `S=0x07157DFC` 恢复至 `SP=0x07157E28`。三层 OSLO 后 `SP=0x07157E50`，`embassy::run` 保存的 FP/LR 为 `0x07158308/0x0733E168`。`frame 4` 显示 `embassy::run();`。`info frame` 给出 `rust_main` 的 SP `0x07157E58`，CFA `0x07158310`，差 **1,208 B**。`x/wx $sp+1204` 在 `0x0715830C` 读到 `0x00003460`，与三条 APP 栈的线程入口 `0x345C BLX R1` 后继一致。GDB 在无展开信息的外层停止，两次回放均可 `detach`。这验证了真实等待栈和 APP 序言，未验证 APP 自身触发 ASSERT 或其他任意 OSLO 栈。

**[核] 一键模式的真机样本回归。** 下列命令在仓库根执行。配对样本仅留本机。第一条查询线程、原始断言返回地址、三条 Rust 回溯和 `rust_main` 的保存槽，结束时自动 `detach`。第二组在测试进程中使用新采集的私有样本。

```powershell
cargo --offline ec200a gdb --ramdump tools/scratch/rust_ramdump_20261227 --elf dist/net_demo-4721b65/net_demo.elf --batch -ex 'info threads' -ex 'thread 1' -ex 'bt 4' -ex 'x/wx $sp+44' -ex 'thread 184' -ex 'bt 6' -ex 'frame 4' -ex 'x/wx $sp+1204' -ex 'thread 186' -ex 'bt 4' -ex 'thread 187' -ex 'bt 4'

$env:EC200A_TEST_RAMDUMP = (Resolve-Path tools/scratch/rust_ramdump_20261227).Path
cargo test --manifest-path tools/ec200a-cli/Cargo.toml --target host-tuple --offline --locked -- --include-ignored
Remove-Item Env:EC200A_TEST_RAMDUMP
```

[核] `ec200a-cli` 的 [进程级测试](../../tools/ec200a-cli/tests/offline.rs) 已分别用两份真机样本通过上述四条回溯和正常分离断言。未设置环境变量时 `real_net_demo` 使用首份样本，普通测试默认跳过该项。配对固件重建后 ELF 摘要未变。测试还覆盖合成镜像、指纹失配、错误 APP 和路径含空格与 `&`，用 `arm-none-eabi-readelf` 复核单条 FDE，运行工具无需它。GDB 在超出已核实的最外层仍可能输出 `previous frame identical`，不能把该行单独当成栈已损坏。

### 3.6 后续板端传输选择

[推] 桌面故障回放优先使用 §4.3.4 的原厂批导出。以下选项只针对另有需求的运行期观测或轻量记录读取。

1. **USB port3 导出至主机**。复用现有 REPL 的显式导出命令，带版本、长度、偏移、校验和结束标记。主机可先经本地管道或仅绑定回环地址的服务接 GDB。串口直跑 RSP 需要独占模式，关闭心跳文本及其它写者，切走外层命令解析，特别避免 `bringup` 的 `BOOT` 子串匹配。`ql_uart_write` 只入 4 KiB 环，TX 门 `0x06B32F54`、短写、满环、超时和断线要处理。不能把心跳字节夹进 RSP。超时后回到 REPL。
2. **RNDIS 直连**。`4721b65` 已验证 LAN 入站，支持进一步试验。仅在开发构建和本地显式开启后，对 USB 接口地址如 `192.168.43.1:2333` 做单客户端短时监听。拒绝 `0.0.0.0` 和 WAN，检查本地地址、允许的对端及 USB/ETH 同地址风险。不能确认入接口隔离时退回 USB 导出。RSP 自身无认证和加密，IP 白名单不等于身份认证，栈可含凭据。仅用于隔离测试台，默认禁用，不修改 NAT、防火墙或 USB 模式。板端采用固定缓冲和既有异步监听器，超时收尾并回收槽位。

[推] 将来的验收会话可用以下命令。第二行仅当板端只读服务已经显式启动且隔离条件满足时使用，当前固件没有该服务。串口独占版可将第二行换为 `target remote COM<n>`，端口按本机实际枚举及 GDB 对设备名的支持确定。

```text
arm-none-eabi-gdb -nx -nh dist/net_demo/net_demo.elf
(gdb) target remote 192.168.43.1:2333
(gdb) info threads
(gdb) thread 1
(gdb) info registers
(gdb) x/16wx $sp
(gdb) bt
(gdb) detach
```

## 4. 路线 B · APP 任务级断点和单步

### 4.1 异常向量和现有返回行为

[核] p5 头部八条 ARM 指令均为 `0xE59FF018`，即 `LDR PC,[PC,#0x18]`。低地址文字池从 `0x20` 起，顺序为 `0x06949B4C`、`0x06949BFC`、`0x06949C54`、`0x06949D04`、`0x06949CAC`、`0x06949BA4`、`0x00007EF0`、`0x00007EFC`。既有实测 `SCTLR=0x00E5187D` 的 V 位为 0。对 p3 中 IDA 按数据处理的向量入口，另以 ARM 模式 objdump 复核，再用 IDA 追踪 BLX 落点。

| 向量 / 文字池 | ARM 入口 → 调用点 → Thumb 处理函数 | 类型和允许返回时的指令 |
|---|---|---|
| Undefined `0x04 / 0x24` | `0x06949BFC → 0x06949C30 → 0x0676DD06` | 类型 4，`MOVS PC,LR` |
| Prefetch Abort `0x0C / 0x2C` | `0x06949D04 → 0x06949D74 → 0x0676E39C` | 类型 1，常规出口 `SUBS PC,LR,#4` |
| Data Abort `0x10 / 0x30` | `0x06949CAC → 0x06949CE0 → 0x0676DDC2` | 类型 0，`SUBS PC,LR,#8` |

[核] 三处共用 `0x06949B48` 的 `0x06C05124` 帧地址。普通入口保存通用寄存器、异常模式 CPSR 和 CP15 的 DFSR/DFAR。Prefetch Abort 有特殊快路，`0x06949D08` 实际读 `p15,0,c5,c0,0`，按 `0x40F` 掩码比较 `0x408`，命中时按地址失效 I-cache 行、递增 `[0x06949DA0]`、`SUBS PC,LR,#4`。这条路径没有比较 `BKPT #0`，不能当作断点服务，也不能把这里读出的 DFSR/DFAR 解释成 IFSR/IFAR。

[核] `0x067CCE6E → 0x0676E304` 早期清 `[0x06C0523D]` 和 `[0x06B32C64]`。三类处理函数均按运行时标志分流。

- 标志 `[0x06C0523D]==0` 且计数不大于 3 时调用 `0x0676DC04` 归一化，再到 fatal `0x0676E490`。此分支返回值为 0 或进入后续 fatal 处理。
- 另一分支归一化后经 `0x0676DBDC` 查 `[0x06B217E4]`。p5 初值为 0，空指针返回 0，非空才间接调用。返回 2 有特殊处理。还可到 `0x0676DB76` 的 `Exception - Undefine instruction`、`PrefetchAbort`、`DataAbort`，两个 Abort 路径中的 `0x067E2780` 在本版返回 0。`0x0676DFC0` 设置的是 `0x06B217D0`，`0x0676DFFE` 涉及另一张回调表，不能推定它们能注册可恢复的断点处理器。
- 常规汇编出口测返回值 bit0，零则分别在 `0x06949C4C`、`0x06949D90`、`0x06949CFC` 自旋。允许返回时会从帧 `+0x3C` 重新装 LR，再执行表中指令。归一化和恢复对 PC 的处理分属不同阶段，不能只让回调返回 2 就假定可以跳过断点。[未] 该槽运行时注册者、完整回调约定和安全恢复条件。

[核] p3 内按半字搜 `0xBE00` 有误命中，例如 `0x06760A9A` 是一条 `B.W` 的后半字，`0x0685543C` 是常量。上述可见入口未发现将 `BKPT #0` 或 CP14 调试事件识别后仅暂停当前 APP 任务的逻辑。[未] 不能排除运行时注册的其它处理器。

### 4.2 为什么先用协作式暂停点

[推] ARMv7-R 的 BKPT、硬件断点、观察点和未定义指令应分别处理。按调试实现、授权和模式，指令断点可能进入外部 halting debug 或以调试事件进入 Prefetch Abort，数据观察点可能走 Data Abort。未知 CP14 指令还可能 Undefined。不能把 `BKPT` 等同于 `UDF`，不能假设一定能进入 Monitor Debug，也不能照用 Cortex-M 的 DebugMonitor 或单步模型。

[推] 当前风险最高的是在异常中等待 GDB。异常模式使用 banked SP/LR，中断可能已屏蔽，同时 OSLO 只提供全局异常帧。此时睡眠、持锁等待、socket 收发或唤醒可能使 USB 或网络任务无法被调度，甚至触发 `utilities.c:2167`。直接 halt 核也无法保证同核的基带、USB、网络和看门狗继续运行。

[推] 可先在独立 APP 工作任务设置编译期开关控制的协作式暂停点。仅在正常任务、IRQ 开启、锁和外设借用均已释放、无 DMA 在途且不承担系统喂狗职责时采样。把状态交给独立调试任务后再限时等待，断连或超时自动释放。若业务与 RSP 共用 Embassy 执行器，使用异步等待且只挂起目标 future，不能阻塞执行器。支持“继续到下一个暂停点”，不宣称实现任意源码断点或指令级 `stepi`。

[未] 真正交互式调试需要另立项验证调试授权、事件分类、重入和嵌套、线程归属、ARM/Thumb 与 IT 状态、PC 修正、断点重装、单步资源和异常返回。比较器还可能作用于同一代码的其它线程。即便能捕获调试事件，也必须先证明能返回到可调度的普通任务上下文，且不会冻结底座或丢失故障。当前不改向量、不挂接内部回调、不试写 CP14 或执行断点。

### 4.3 BETA0905 原厂 Crash Dump / USB Ramdump

**[核] 本板已通过原厂增强异常处理器（EE）和独立 USB Dump 口取得 32 MiB 减 4 B 的 DDR、DTCM 及故障现场。** 本次验证的是一次 AT 层主动软件 ASSERT。[推] 无人值守固件仍应保留 `0x07C7F200` 的轻量记录与自动复位路径。[未] 未见单独名为 BlueScreen 的可配置模式。不能保证所有异常都会进入导出路径或得到完整调用链。

#### 4.3.1 官方文章与本板适用范围

[核] [移远《ASR 平台 Log 工具使用说明》](https://developer.quectel.com.cn/doc/quecpython/Application_guide/zh/dev-tools/LogTool/ASR.html) 的普通日志和 Dump 导出是两套流程。

| 用途 | 官方资料可确认的操作 | 本版证据与限制 |
|---|---|---|
| AP/CP 实时日志 | 正常系统的 Quectel USB DIAG Port，CATStudio 或 QWinLog 的 QASR log，解析依赖配套 DB | 正常运行的 DIAG、AT 和 REPL 是不同接口。诊断日志、pcap 及 GDB 需要的物理地址快照用途不同 |
| 异常取证 | 指南说明默认发生 Dump 会复位。图示在系统正常时使用 USB AT Port 配置，异常发生后出现 **Quectel USB Dump Debug Port**。CATStudio 选择专门抓取日志、Dump 页、YModem、实际 Dump 口、Open、Browse、Receive，等待文件接收完成 | 截图中 COM59、115200、`com_errlog.bin` 和完成提示均为官方样例。§4.3.4 在 BETA0905 独立核实了模式和协议。[未] 未核实 QWinLog 或 QLog 能直接接收同一批内存文件，也未证实本机装有匹配 DB |

[核] 指南所列三条是 **会改变状态的厂商示例**，按原顺序记为 `AT+QDUMPCFG=0,0`、`AT+QDUMPCFG=2,1`、`AT+log=19,1`。本次采集没有发送这三条命令。下表区分指南和本版实现，尤其不能把第三条当作已核实的 Dump 开关。

#### 4.3.2 设置、默认值与持久性

[核] p5 的 `+QDUMPCFG` 表项 `0x06B26500` 指向名称 `0x06703D67`、两个参数槽和 Thumb 回调 `0x06A01306`。`0x06A01352..0x06A01364` 按动作分流。帮助文本为 `+QDUMPCFG: (0-2),(0,1)`。参数路径实际由 `0x06A67428` 计数，单参读选项，双参写，其他数量报错。无参分支可只给成功，不能用 OK 推定当前状态。单参候选读法为 `AT+QDUMPCFG=<选项>`，须核对返回行而非仅看尾部 OK。[未] 本机 AT 端口实际受理范围未验证。

| 选项 | 本机指令级行为 | 保存位置与后果 |
|---|---|---|
| `0` | `0x06A014A0..0x06A014F6` 将值 0 映到 `[0x06C05242]=3`、`[0x06C05260]=0`，非零映到 `5,1`。读分支只认这两种配对。二者为 60 B EE 配置 `0x06C0523C` 的 `+6/+0x24` | **可写 NV**。配对不变则跳过，变化时调用 `0x06A01028`，校验 `PlatformCfg.nvm` 的 264 B 头，读取 148 B 数据，把 60 B EE 配置放到数据体 `+0x3C`，再写文件。模式 5 在第一次异常路径优先复位，3 可进入后续导出判断 |
| `1` | `0x06A014F8` 将非零归一为 1，写 `u32[0x06B217C8]`，p5 初值 1 | 本分支只见 RAM 写。它控制**收尾**复位或停驻，无法阻止更早的模式 5 复位，也不能跳过 YModem 握手等待 |
| `2` | 内存字节 `[0x06B2100B]`，初值 0。`0x06760142` 仅在值恰为 1 时返回真。`0x06A01502..14` 对文档值 0/1 先检查配置影子 `[0x06BF9F90+0x7F]`，再写运行值 | **有条件写 NV**。影子为 1 时先清开关并调用 `0x06A01100` 尝试把持久值清为 0，然后设本次运行值。`0x06A01472..7E` 还存在帮助未列的值 2 分支，将 RAM 置 1 并调用同一保存函数。[未] 前级是否接受 2，不建议试探。不能把官方 `2,1` 解读为无条件持久开启或保证无 NV 写 |

[核] `0x06A01100` 和 `0x06A012D8..0x06A012FE` 同样读写 `PlatformCfg.nvm`，比较差异后更新数据体 `+0x7F`。另有 `0x06760154` 可更新同一文件。`0x0675F4D2` 从有效配置恢复 EE 块与 `[0x06BFA00F] → [0x06B2100B]`。`0x0676E440` 的缺省初始化从 `0x0697A68C` 拷 60 B 并设 `+0x24=1`，前两字节均 1、`+6=5`、`+14/+15=2`。`0x0676E456` 也可装载外部配置。上述初值与官方默认直接复位相符。[未] 设备实际 NV、启动覆盖及写文件成功与否均不能从出厂镜像或 AT 的 OK 推定。

**[核] `+QDBGCFG` 的 `dumpcfg` 解析。** `0x06B24F40` 表项指向 `0x06A20672`，最多四个参数槽，描述表 `0x06B269D1`。仅动作 3 进入键解析，`0x06A206DC` 提取第 0 项到 40 B 缓冲，`0x06A206F2` 从 `0x06B39BE0` 扫描 20 个 8 B 表项，`0x0662C2FE` 比较时忽略 ASCII 大小写。索引 4 的 `0x06B39C00` 为 `dumpcfg`，`0x06A2071C` 间接调用 Thumb `0x06A210C0`。`0x06A67428` 每个参数槽 8 B，遇槽内 `+2` 为 1 停止计数。选项和值按 32 位数从参数区 `+12/+20` 读取。

| 语法 | 解析结果 |
|---|---|
| `AT+QDBGCFG="dumpcfg"` | 只返回成功，无状态数据。全局 `?`、`=?` 不是单项查询入口 |
| `AT+QDBGCFG="dumpcfg",0` | `0x06A21180` 只把 `[0x06C05242],[0x06C05260]` 的 `(5,1)` 编为 `+QDBGCFG: "dumpcfg",0,1`，`(3,0)` 编为 `+QDBGCFG: "dumpcfg",0,0`，其余组合报错 |
| `AT+QDBGCFG="dumpcfg",1` 或 `AT+QDBGCFG="dumpcfg",2` | 返回 `+QDBGCFG: "dumpcfg",1,<值>` 或 `+QDBGCFG: "dumpcfg",2,<值>`，分别读取 `u32[0x06B217C8]` 和 `u8[0x06B2100B]` |
| `AT+QDBGCFG="dumpcfg",<选项>,<值>` | 仅有 0/1/2 三个选项，约定值 0/1。`0x06A2125A..96` 选项 0 写 `0→(3,0)`、`非零→(5,1)`，相同则跳过。`0x06A21298` 选项 1 写收尾复位字，`0x06A21232` 选项 2 写 USB 字节，均按非零归一。三个写分支均不触及文件阈值 `0x06C05244` |

[核] 以上内层成功交给 `0x0662B90C` 的状态参数为 `(1,0)`，未知选项或选项 0 配对异常为 `(2,1036)`，参数数目不对为 `(2,50)`，其余非法动作为 `(2,1016)`。内层动作 5 有 `+QDBGCFG: "dumpcfg",(0-2),(0,1)` 帮助字符串，但外层对动作 5、取键失败或未匹配直接给 `(3,4)`，其余非 3 动作给 `(3,50)`。[未] 这些内部参数不能直接等同于终端的 CME 编号，前级词法对越界数值的接受范围未实测。

**[核] COM15 运行值。** 2026-12-27 01:59:53.953–.968（UTC+8），Windows 确认 `Quectel USB AT Port (COM15)` 为 `2C7C:6005 MI_03`，设备正常。以 115200、DTR/RTS 关闭独占打开，成功后只发送下列三条，读完第三条随即关闭。原始记录保留在本机忽略目录 `tools/scratch/blf_review/at_queries.log`。

| 基线查询 | 返回行 | 终止行 | 对应运行态 |
|---|---|---|---|
| `AT+QDBGCFG="dumpcfg",0` | `+QDBGCFG: "dumpcfg",0,1` | `OK` | 模式 5，配对字节 1，增强异常优先复位 |
| `AT+QDBGCFG="dumpcfg",1` | `+QDBGCFG: "dumpcfg",1,1` | `OK` | 收尾复位字为 1，无法中断等待 ACK 的路径 |
| `AT+QDBGCFG="dumpcfg",2` | `+QDBGCFG: "dumpcfg",2,0` | `OK` | USB Dump 运行开关为 0 |

**[核] 两次实测均从 `1/1/0` 切至 `0/1/1`，自动复位后恢复 `1/1/0`。** COM15 依次用 `+QDBGCFG` 的 `dumpcfg` 设置 `0,0`、`1,1`、`2,1`，三条均返回 `OK`。按选项 0、1、2 查询，逐行确认 `0/1/1` 后才触发。02:35:30 和 16:40:09 的只读查询重现上表全部返回行和 `OK`，没有下发恢复命令。

[核] 两份故障 DDR 中 `u8[0x06C05242]` 和 `u8[0x06C05260]` 分别为 3、0，`u32[0x06B217C8]=1`、`u8[0x06B2100B]=1`。运行中 EE 配置块 `0x06C05240` 起的两个字节均为 1，文件回绕阈值 `u32[0x06C05244]=0`。两份快照里平台配置 RAM 影子 `0x06BF9F90` 的 `+0x42/+0x60/+0x7F` 仍为 `5/1/0`，与运行块分离。**三项运行值未跨这两次复位保留。** [未] 未对盘上 `PlatformCfg.nvm` 做读写操作，没有文件前后哈希或冷启动样本。影子和 AT 回读不能替代逐字节持久性验证。

**[核] `PlatformCfg.nvm` 写回审计。** p0–p5 的同名字符串位于 `0x0675F574 / 0x06A000BC`。磁盘头长 `0x108`，数据体长 `0x94`，RAM 影子始于 `0x06BF9F90`。按字面量、相对引用、分支和 Thumb 指针交叉核查得到以下路径。

| 路径 | 写入内容与 `dumpcfg` 的关系 |
|---|---|
| `0x0675F4D2` | 启动读盘，校验头及数据体 `+0x90` 的 `0x47464350`。`0x0675F676..67C` 恢复 `+0x3C` 的 60 B 到 `0x06C0523C`，`0x0675F68A..68E` 恢复 `+0x7F` 到 `0x06B2100B`。缺失或校验失败走初始化路径。缺省 EE 配置的文件回绕阈值 `u32[+8]=0` |
| `0x0675F1CE / 0x0675F2EA / 0x0675F3D6` | 前两者重读影子后分别更新 `+0x78` 的 7 B、`+0x8C` 的 1 B。第三条在 `0x0675F456` 只从 `0x06B2100F` 拷 3 B 到影子 `+0x0C`。均未从运行态抓取整块 EE 或 USB 字节 |
| `0x06760154` | `0x06760212..21E` 可选择修改模式和 `+0x24`（参数 `0xFF` 保留），`0x06760222..236` 把**整个运行中 EE 块**拷到影子 `+0x3C` 后写盘。`0x06760258/25E/264/26A` 为四个单字段短跳包装。五个 Thumb 指针位于 `0x06977EAC..0x06977EBC`，未发现指向这五个入口的直接 BL/B.W，不能排除间接调用 |
| `0x06A01028 / 0x06A01100` | 前者见直接调用 `0x06A014E2`，由 `QDUMPCFG` 选项 0 发生变化时整块保存。后者见 `0x06A0147A / 0x06A01510`，按上表条件写 USB 持久字节。`QDBGCFG` 的同名子命令无这些调用。未见收尾字 `0x06B217C8` 保存在该文件 |

**[推] 断电并非无条件回退。** 未查到由 `QDBGCFG` 设脏位再经后台周期刷盘的证据。若原盘确为缺省、其后没有整块保存和覆盖，下次加载预期回到模式 5。若原盘已非缺省或发生其它保存，冷启动会沿用对应配置。[未] 无法以静态证据排除所有间接调用和外部配置，不能承诺 100% 自动恢复。

[核] 其余候选入口核查结果如下。
- `+LOG` 表项 `0x06B21B20` 的设置函数 `0x06570A22`。对数值 19，`0x06570AB6` 的 TBB 项跳 `0x06570C9E → 0x06571166`，再调用 `0x0660F90C(1,(u16)value)`。常量指向 `setUnknownPdpCause` 和 `sysMainMode`，依 `[0x06B34A74]` 写 `0x06B34D18+0x84/86/88` 的半字。未见这条分支写 EE 开关。[推] 本版可能改变蜂窝失败原因处理。不要为复现指南盲发 `AT+log=19,1`，也不要猜逆命令。
- `+QCFG` 表项 `0x06B25300 → 0x06A243C4` 和 p0–p5 的 AT 名称、子键、`AT*` 入口中未找到另一条可确认的 `ramdump/crash/ee` 配置。`+VDUMP` 的 `0x06B22CC0 → 0x06570628` 只见 `loglevel` 读写 `[0x06B27A18]`。`*LWIPCTRL` 的 `dump` 在 `0x06590E74` 注册 `0x0658EDF4`，用于网络诊断。名称相近不能作为内存导出证据。

**[推] 回退前提。** 仅在可恢复样机上单独授权，先记录三个选项的原始返回、匹配的固件/DB、USB 接口、NV 备份与厂商恢复办法。后续试验须区分两套命令及其保存路径，复位后先只读复核。读到的运行值不足以证明原持久值，尤其 `+QDUMPCFG` 的选项 2 可能清掉原有持久开关。没验证 NV 备份和独立下载救援，或无从恢复蜂窝设置时不切换。不能把断电、单次 `0,1` 或重刷 APP 当作恢复保证。以下地址仅供静态复核。

#### 4.3.3 主动软件 ASSERT 入口和异常收尾

**[核] 有原厂主动断言入口。本次仅触发一次 `AT+QDBGCFG="system/abort"`，未使用网络调试入口。** 用 `tools/ida/` 核对 p4 处理器和 p2 网络回调，再用 p5 表项、Thumb 指针与原始指令交叉检查。p4 的间接回调未被自动识别为函数，按实际指令边界核对。

| 环节 | BETA0905 指令证据 |
|---|---|
| 分派 | `+QDBGCFG` 的动作 3 见 §4.3.2。索引 8，`0x06B39C20` 两字为 `0x06B00308`（`system/abort`）、`0x06A21B1D`。`0x06A2071C BLX R4` 进入 `0x06A21B1C`。**仅该键就可能触发，不能拿它探测支持情况** |
| 前置动作 | `0x06A21B52..54` 写 AT 会话号，`0x06A21B62` 调参数计数后直接比较动作是否为 3，未按计数或确认值设第二道检查。`0x06A21B72 → 0x06A875F0` 走条件日志，字符串为 `quectel_exec_qdbgcfg_system_abort_cmd` 和 `ABORT initiative!!!`。`0x06A21B7E → 0x0662B90C(id,1,0,0)` 先请求成功响应 |
| 触发 | `0x06A21B88 → 0x06838FF4 → 0x0693D344`，正常任务写入 5 个 ThreadX tick（约 25 ms，见[启动 ABI §6](../abi/boot_abi.md)），返回值未检查。`0x06A21B96 BL 0x0680958C` 传 `("0", "quec_atcmd_general.c", 4593, 1)`。调用处 LR `0x06A21B9B` 已由 §3.5.2 的真机栈确认，这是直接软件断言，不经过格式化调用点 `0x06809612`。收到成功响应不能证明已枚举 Dump 口 |
| 增强路径 | 首次正常命中时经 `0x068095D8 → 0x0676E1E6 → 0x0676E212` 保存现场（`0x06949820`），类型 350 经 `0x0676DB76` 进入 `0x0676CF3E`。是否备份到 `EE_Hbuf`、复位或转 USB，见下列步骤和 §4.3.4。USB 分支可能无限等待。收尾 `0x0676DB36..3E` 仅在复位字等于 1 时调用 `0x067D0D84` |

[核] 另见 `*LWIPCTRL` 的 `debug` 配置回调。`0x06B24480 → 0x06571ACE`，`0x06590E9A..A0` 将 `0x0659107C` 的键和 `0x0658E7CB` 注册到 `0x06590CFC`，`0x0659049E` 分派。`0x0658E7CA` 对非空值经 `0x0658E7F0` 比较小写 `assert` 的前六字节，匹配就由 `0x0658E800` 直接断言 `("0","lwip_atctl.c",1226,1)`。`delayassert` 与 `killassert` 另走延时任务管理。该入口使用前缀匹配，外层先回成功，详见[网络防火墙 ABI §2](../net/net_firewall_abi.md)。本次未使用该入口。

**[推] 仅就触发分支，优先使用原厂 AT 层主动断言。** 两条直接分支未见保存 EE 配置、文件写入或烧写 NV 的操作。AT 分支仍有会话 RAM、条件日志、响应及调度副作用。**[未] 无法保证从触发、导出到重启的全过程绝无持久写入。** 还受日志后端、异常处理、旧记录转存阈值及其它配置保存路径影响。严格要求全程零 NV 时不执行。本次采集未改 Rust，故障源在 AT 层，回放时另选 APP 线程检查 `rust_main`，不能把处理器内保存的 PC/LR 当作调用点。若以后要验证 APP 自身触发栈，可在仅供测试的构建加入限时、一次性二次确认，禁止上电触发。`periph_demo` 的 `CRASH TEST` 只合成黑匣子记录。

1. **[核] 入口。** `0x068095EC` 格式化到 `0x06C52ADC` 的 256 B 区，`0x06809612` 调 `0x0680958C`，对应返回 LR `0x06809617`。入口先检查 `[0x06B217C0]`，已在处理则跳过。mode 0/1 经 `0x068095D8 → 0x0676E1E6`，较大的 mode 走 `0x0676E22C` 的条件警告路径。硬异常分别为 §4.1 的 `0x0676DD06 / 0x0676E39C / 0x0676DDC2`，存在专用返回分支，只有未获豁免的 fatal 才继续。
2. **[核] 普通处理。** 软件和硬件分别按 `0x06C0523C / 0x06C0523D` 判断增强开关。未开且 `[0x06B32C64] ≤ 3` 时，`0x0676E490` 通过 `0x0683DADA` 输出文件行号或异常摘要，延时、写复位相关寄存器后至 `0x067D0D84`。后者更新 `0x07C7F034/38`，依平台分支调用 PMIC 或其它复位例程。普通路径无 USB 批量传输保证。
3. **[核] 增强处理。** ASSERT 在 **进入原函数之后** 经 `0x0676E212 → 0x06949820` 执行 ARM `STM R0!,{R0-PC}` 和 CPSR 存储。此时 R0 已指向 `0x06C05124`，上下文已在处理器内部。硬异常按 §3.1 归一化，经 `0x0676DBDC` 及两种 Abort 的 `0x067E2780` 判断。软件/硬件以类型 350/450 进入 `0x0676DB76`，组织 24 B 参数，`0x067609B8` 从加载表取异常栈上下界，有效时由 `0x0676DB64` 切栈，否则直接进 `0x0676CF3E`。
4. **[核] 首次与重入。** `0x0676CF3E` 屏蔽中断，置 `[0x06B217C0]=1`，`0x0676D036` 递增 `[0x06B217D4]`。首次走 `0x0676D154`。IDA 在 `0x0676D5C0` 标的 noreturn 会截断此函数，实际 `0x0676CACA → 0x067E7288 → 0x0612F5A8` 经 Thumb/ARM 跳板回到 `0x0680B5A8` 恢复中断掩码。按原始指令继续看 `0x0676D5C4`。再入计数不等于 1 时走单独的 `EE re-entry` 分支，模式 5 的复位点为 `0x0676D0CE`，其它还可经 `0x0676D0F2` 尝试 DDR 导出，最后按 `0x06B217C8` 在 `0x0676D14A` 复位或自旋。
5. **[核] 记录和复位决策。** 首次路径的 R6 标志初值 `0x1E`。`0x0676D5FE` 读模式到 R5，`0x0676D65C` 对模式 3 另检查 `[0x06B217D0]` 和 R6 bit3，局部值可变为 0，模式 4 也局部归零。`0x0676D686` 按 R6 bit2 决定是否调用 `0x0676CBE4` 备份。`0x0676D6A8` **重读全局模式**，为 5 时延时、记复位标志并由 `0x0676D6E2` 复位。其余走 `0x0676D6E6` 后的回放和导出判断。USB 开关单独置位无法越过这里。

#### 4.3.4 USB 切换、传输和退出

[核] `0x0676D71C` 调 `0x06760142`，值为 1 才经 `0x06764CD2` 选 USB 模式 `0x3A`。若需切换，则清 USB 状态，`0x06764D28 → 0x06763386` 重建描述符、重新上电并模拟插入，`0x06764D82` 等待 `[0x06B32D9C]`。可交叉检查 `Update Ymodem descriptor`、`Power on USB Phy`、`Usb simulate plug in` 等日志。`0x3A` 是内部枚举选择值。

[核] `0x0676344E → 0x0676355C → 0x06763D5C → 0x0676455C → 0x06764698` 写设备描述符 `0x079AA6F8`。VID/PID 从 `0x06B21548/50/68/70` 各取一字节，镜像初值组合为 **2C7C:6000**。`0x079AA710` 的配置长 32 B，单接口、厂商类 `FF/FF/FF`，Bulk IN `0x81` 与 OUT `0x0A`。本机 `qcser.inf` 将这个 VID/PID 映到 `Quectel USB Dump Debug Port`，与官方截图一致。正常 `2C7C:6005` 的 port3 和 DIAG 不在该配置里，不能假定切换后 REPL 或 RNDIS 仍可用。

[核] `0x0676D726` 设置 `[0x06B217C2]`。`0x067CD948` 结合平台、存储和 YModem 标志决定导出，USB 开关为 1 时可通过。`0x067E287E` 对非空段在 USB 路径生成 `com_%s.bin`，转 `0x067D7ECA`。另有 `C:\ACAT%u\com_%s.bin` 或本地文件分支，不能承诺每块板有对应介质。

**[核] 批次交互。** 本版采用 YModem 帧和 CRC，握手与通用批传输存在差异。以下仅描述首轮增强处理走 USB 的正常路径。模块每次发送后等待一个字节。

| 顺序 | 主机和模块交互 | 指令证据 |
|---|---|---|
| 1 | 主机发送 `43`（ASCII C），模块进入批次。只在整个批次开始等一次 C | `0x0676D73E → 0x067D7CAA` 循环至读到 C |
| 2 | 模块发送 `01 00 FF`，跟 128 B 的 `ASCII名 NUL 十进制长度 NUL 零填充` 和两字节 CRC。主机只回 `06`（ACK），不追加 C | `0x067D7BF6` 用 `%lu` 写长度。`0x067D7ECA` 和分段版 `0x067D7D36` 仅检查 ACK |
| 3 | 模块从序号 1 开始，发 `标志 序号 反码 数据 CRC高 CRC低`。剩余 ≥1024 B 用 `02`（STX）和 1024 B，余下反复用 `01`（SOH）和 128 B，末块 `1A` 补齐。每块独立 ACK，序号 255 后回 0 | `0x067D7C54` 组帧，`0x067D7B24` 只对含填充的数据区算 CRC16/XMODEM，初值 0、多项式 `0x1021`。`0x067D803A..4E` 递增和回绕 |
| 4 | 模块发送一次 `04`（EOT），主机 ACK 即进入下个文件头。没有先 NAK 再第二个 EOT 的要求，不追加 C | `0x067D8076` 或 `0x067D7E7E`，正常头、数据和 EOT 遇非 ACK 重发，失败计数到 10 即退出该发送例程 |
| 5 | 模块发送 `01 00 FF` 加 128 个零及 `00 00` CRC，主机 ACK，批次结束 | `0x067D7CC8`。`0x067D7D22` 的非 ACK 分支绕过计数增量，终帧不适用统一的十次上限 |

[核] 发块 `0x067D7BCA` 和发单字节 `0x067D7B66` 将数据放在 `0x06C9BAC4`，经 `0x067D622E(0,buf,len)` 检查 `[0x06B32F50]`，用 `[0x06B32D40]([0x06B32F41],buf,len,1)` 提交，轮询 `0x06B32EDC`。接收 `0x067D7B90(...,-1)` 先清 `0x06B32EDD`，循环调用 `0x067CEE5E`。`0x067D6F78 → 0x067D6D9C` 回调通知后只取 `0x06C99AC4` 首字节。超时参数非正时不按轮数退出，**无应答可以无限等待**。ACK 与 C 连写可能只消费首字节。[核] 本次 Windows 主机用 115200、8N1、无流控正常接收。描述符为厂商 USB Bulk，未发现要求物理 UART 波特率的逻辑。下文记录主机串口读写时序，不能据此推断底层每个 USB 事务的分片。

**[核] 文件顺序与特殊长度。** `0x0676D748/750/754` 依次尝试 DDR、errlog、EE。errlog 允许缺省或两段同名。之后按 R6 标志及运行注册顺序经过 `0x06C05174` 回调、`0x0676D7F4` 的 `0x06C051C4` 回调（含 DTCM）、`0x0676D802` 的 MipsRam 及后续登记段。`0x0676D836 → 0x065C6284` 还可经 `0x065C640E..6642` 发 `PSM0.dump` 至 `PSM3.dump`，长度来自 `[sub_67E427C(0)]`。单凭镜像不能固定总文件数和总字节数。

[核] `0x0676C9F8 → 0x0676CAAC` 对回调输出统一填写 **`0xA00000` 占位长度**。`0x06850F70 / 0x06851FA0` 经 `0x067E725C` 包装打开的 `com_IPCDump.bin` 和 `com_GBDump.bin` 分别单次写 `0x1008 / 0x100000` B。`0x0676301C` 的 `com_rti.bin` 多次调用 `0x0676C96E → 0x067D7DB8`。`0x067D7E36..38` 在每次调用的最后一块直接返回，下一片可复用同一序号，各片还有独立填充。RTI 不能按 10 MiB 截取或仅按同号去重。

**主机接收。** [Rust 接收器](../../tools/ec200a-cli/src/ymodem.rs) 使用 `serialport` 独占打开 Windows 串口，115200、8N1、无流控。仅 Dump 口拉高 DTR/RTS。`TimedOut` 交给协议按首包或帧内超时处理，其他读错误直接返回并保留现场。可加 `--port COMx`。以下示例仅用于获准的实际采集，会向 Dump 设备发送协议控制字节。使用新的私有目录或空目录，不能复用已有采集目录。

```text
cargo --offline ec200a ramdump --wait 60 --timeout 15 --block-timeout 4 --out tools/scratch/capture
```

[核] 省略 `--port` 时只选唯一 `2C7C:6000`，显式端口仍检查 VID/PID，拒绝普通复合口。`--wait` 为等待枚举的秒数，默认 0。`--timeout` 为首个 C 和首文件头阶段的单次读写超时，默认 5 秒。首头通过帧和文件名、长度检查后，在 ACK 前一次性切换到 `--block-timeout`（默认 4 秒），覆盖后续数据、EOT 及后续文件头。两项均为正整数秒，按串口读写计时，不限制整批时长。首包无响应重发 C，其后坏帧或超时回 NAK，普通重复帧仅再 ACK，每次最多重试 9 次。接收器不会发 AT、BOOT 或更改配置。中断接收不能保证设备退出等待。

[核] 使用空目录、平面文件名、独占临时文件，按 EOT 完成单文件。最多 128 项，单文件 64 MiB，总保存量 128 MiB。普通文件校验序号、反码、CRC、长度和补齐字节，按声明长度保留真实尾部 `1A`。同名分段如 `com_errlog.2.bin` 另存，三份核心文件禁止重名。只有上述三项且长度为占位值才特殊处理，IPC/GB 按实际长度校验，RTI 逐帧保留填充并告警。`manifest.json` 记录接收顺序、源名、保存名、声明和预期长度、含填充的有效帧数据量、保存长度、SHA-256、重试及校验结果。RTI 的逻辑文本长度不可独立核对。空终帧 ACK 后再核对总量、三份核心长度及 §3.5.1 的镜像校验。校验失败返回非零，保留已收文件，传输中断可能留下 `.part`。原始 RAM 含敏感数据，仅存入受限目录，禁止提交、共享或对外开放 RSP。

[核] `0x0676DAC2 → 0x067D7CC8` 结束 YModem 批次。`0x0676DB36` 检查 `[0x06B217C8]`，等于 1 则走 `0x0676DB3E` 复位，否则 `0x0676DB42..62` 循环。**崩溃后等待接收和传完后是否复位是两个决策。** 重枚举、首个 C 和后续 ACK 任一等待点都可能拖延恢复。适合人工值守的开发台，不能保证无人值守恢复时限。

**[核] Rust CLI 真机采集（2026-12-27，UTC+8）。** `f9142b8` release 使用上面的参数，输出目录为 `tools/scratch/rust_ramdump_20261227/`。在 `eed247b` 已完成下载的板上直接验收，采集期间没有运行下载器、发送 BOOT、写 `PlatformCfg.nvm` 或使用持久配置命令。

| 主机时间 | USB 与串口事件 |
|---|---|
| 16:39:03.657–.678 | COM15 先读 `1/1/0`，三个 RAM 设置均返回 OK，回读 `0/1/1`。启动 Rust 接收器 |
| 16:39:04.755–.905 | 确认接收进程仍运行后发送一次 `system/abort` 并立即关闭 COM15 |
| 16:39:05.975–06.294 | 观察到 `2C7C:6000`，16:39:06.225 打开 COM26，随后收到 DDR 文件头 |
| 16:39:44.474–48.944 | 从第二项 `com_errlog.bin` 到最后一项 `PSM3.dump` 的文件头 |
| 16:39:49.162–.288 | Dump 口消失，接收器核验通过，退出 0。启动至退出 **45.609 s**，触发至退出 **44.531 s**，包含 USB 等待与回读校验 |
| 16:39:49.632–50.374 | 自动复位途中短暂枚举 `2ECC:3001`，未向其发包 |
| 16:39:58.002 | 主机采样恢复 `2C7C:6005` 全部原接口，确认 COM15、COM19 |
| 16:40:08.960–09.038 | COM19 心跳 #6，`online=1 reactor=600`，单次 PING 在 62 ms 后收到 PONG。COM15 回读 `1/1/0`，两个端口关闭 |

[核] **21 个文件共 37,698,437 B，`retries=4`，EE 类型 350，校验 `0x9C12`。** 主机另行逐项核对文件名、保存长度与 SHA-256，目录中只有上述文件和 `manifest.json`。清单自身 SHA-256 为 `2dd6bd7c5cd6c59fd0bab45c7f6a44c3caf68b97ee8843d9119e419b73ea7c00`。DDR、DTCM、EE 分别为 33,554,428、32,768、780 B。DDR 魔数 `0x57E2`、382 个半字反和与 764 B 正文一致性复核通过，额外 16 B 和 512 B 栈副本也相符。唯一告警为 §3.5.2 的 `tcpip_th` 栈未导出。主机时间线和 GDB 输出存于 `tools/scratch/rust_accept_20261227/conpty/`。

[核] 两份实机清单的文件名与顺序相同。对照下方首份清单，仅第 2 项长度变化，`com_errlog.bin` 声明和保存均为 23,359 B，含补齐 23,424 B。Rust 采集去重后含补齐共 37,699,072 B，裁去 635 B。[未] Rust 接收器只报告协议重试总数，缺少逐帧记录，无法将 4 次响应细分为超时、重复帧或其他重发原因。

**[核] 首次真机接收与自动复位（2026-12-27，UTC+8）。** 已运行的 `net_demo` 无需重刷。主机以原接收器和透明串口记录采集，以下为主机观测时间，含 Windows 驱动及调度延迟。该次采集未启动下载器、未发 BOOT、未调用 §4.3.1 所列配置命令。

| 主机时间 | 现场 |
|---|---|
| 02:34:18.146–.380 | `2C7C:6005`，COM19 心跳 #13980、`online=1`、`PING → PONG`。COM15 三项设置和回读完成，确认 `0/1/1` |
| 02:34:18.552 | 接收器已报告等待唯一 `2C7C:6000`。COM15 发送一次 `system/abort` 后随即关闭 |
| 02:34:20.212–.224 | 发现并打开 `2C7C:6000` 的 COM25，发 C，收到 DDR 文件头 |
| 02:35:10.302 | 进入 `com_errlog.bin`。首个 C 到 DDR 的 EOT 确认约 50.062 s |
| 02:35:15.396–.489 | ACK 空终帧，**首个 C 到最终 ACK 为 55.171 s**。接收器核验通过，退出码 0 |
| 02:35:24.613 | 最终 ACK 后约 9.22 s，主机重新识别 `2C7C:6005` 的 COM15 和 COM19 |
| 02:35:28.505–30.880 | 重新驻网，PDP 激活，心跳 #1，`reactor=100`。02:35:30.818 收到 `PONG`，距触发约 72.27 s。`STATUS` 报 `sim=1 reg_a=1 reg_b=1 reg=1 online=1` |
| 02:35:30.896 | COM15 只读复核 `1/1/0` 完成，全部串口已关闭 |

[核] **`retries=2` 对应一次读超时和一次重复帧确认。** 主机收到 DDR 第 646 个数据帧（STX，序号 `0x86`）并 ACK，之后等待约 15.001 s 未读到下一标志，发一次 NAK。设备重发逐字节相同的 `0x86`，接收器再次 ACK 且未重复写入，下一帧为 `0x87`。无需重新触发。首份样本使用 15 秒串口超时。[Rust 模拟测试](../../tools/ec200a-cli/src/ymodem/tests.rs) 在内存重演了第 646 帧停顿、NAK、重复帧确认及跨文件头超时，验证首次握手 15 秒与后续默认 4 秒分离，且数据不重复。[未] 仅凭首份串口记录无法区分设备、驱动或链路延迟。

[核] 离线复查全程串口记录，主机共发送 1 个 C、1 个 NAK 和 36,897 个 ACK。检查 36,798 个 STX（含一次重复）、78 个 SOH（含 21 个文件头和空终帧）的序号、反码及 CRC16，均通过。21 个 EOT 各一次。按序去重后数据区含补齐共 37,687,296 B，裁去 610 B，**保存 21 个文件共 37,686,686 B**。按串口记录独立重组的每份内容和磁盘每份文件的 SHA-256 均匹配 `manifest.json`。清单自身的 SHA-256 为 `d2e2b4d1a4744356aaa67ee31a1d577bd2757c2edcef513ea596f616a978cc1d`。

| 序号 | 首份样本保存名 | 头声明 B | 含补齐 B | 保存 B |
|---:|---|---:|---:|---:|
| 1 | `com_DDR_RW.bin` | 33,554,428 | 33,554,432 | 33,554,428 |
| 2 | `com_errlog.bin` | 11,608 | 11,648 | 11,608 |
| 3 | `com_EE_Hbuf.bin` | 780 | 896 | 780 |
| 4 | `COM_DTCM.BIN` | 32,768 | 32,768 | 32,768 |
| 5 | `com_GBDump.bin` | 10,485,760 | 1,048,576 | 1,048,576 |
| 6 | `com_IPCDump.bin` | 10,485,760 | 4,224 | 4,104 |
| 7 | `com_MipsRam.bin` | 4,096 | 4,096 | 4,096 |
| 8 | `com_rti_tsk.bin` | 2,136 | 2,176 | 2,136 |
| 9 | `com_usbLog.bin` | 32,768 | 32,768 | 32,768 |
| 10 | `com_squ.bin` | 65,536 | 65,536 | 65,536 |
| 11 | `com_DSP_DDR.bin` | 2,621,440 | 2,621,440 | 2,621,440 |
| 12 | `com_wdtKICK.bin` | 24 | 128 | 24 |
| 13 | `com_aplpSpy.bin` | 8,184 | 8,192 | 8,184 |
| 14 | `com_GplcSpy.bin` | 26,532 | 26,624 | 26,532 |
| 15 | `com_dtcSpy.bin` | 1,496 | 1,536 | 1,496 |
| 16 | `com_L1aSpy.bin` | 6,000 | 6,016 | 6,000 |
| 17 | `com_MipsEvt.bin` | 4,066 | 4,096 | 4,066 |
| 18 | `PSM0.dump` | 65,536 | 65,536 | 65,536 |
| 19 | `PSM1.dump` | 65,536 | 65,536 | 65,536 |
| 20 | `PSM2.dump` | 65,536 | 65,536 | 65,536 |
| 21 | `PSM3.dump` | 65,536 | 65,536 | 65,536 |

[核] 第 5、6 项使用 10 MiB 占位头，落盘长度与回调输出相符。第 8 项有明确长度，名称为 `com_rti_tsk.bin`，本批没有 `com_rti.bin`。DDR `0x079A6020` 起为 `E2 57 12 9C`，即 magic `0x57E2` 和反和 `0x9C12`。382 个小端半字之和 `0x9263ED`，低 16 位取反相符。类型 350，独立 Hbuf 文件的前 764 B 与 DDR `0x079A6024` 起正文一致，校验范围外的尾部 16 B 也一致。EE 的 512 B 栈副本逐字节匹配 DDR `0x06C07938` 处的栈。

[核] 本机私有目录 `tools/scratch/real_ramdump_20261227/` 保留原件和清单，`tools/scratch/ramdump_session_20261227/` 保留 `session.log`、串口记录 `wire.bin`、原生 `gdb.log`、补充展开信息及回放记录。两目录都在 Git 忽略范围内，限本机用户和 SYSTEM 访问。**禁止提交或分发内存、串口原始记录和这些本地调试文件。**

#### 4.3.5 可导出地址、现场时点和 GDB 适配

[核] `0x06760AA8` 将 `[0x06B210A8]` 设置为 `0x06001600`。这里应读原始 `FALCON_CP_MIFI_TX_lzma.bin` 的 8 KiB 头，解压后的 p0 从 `0x06002000` 开始。文件 `+0x17BC` 指回 `0x06001600`，`+0x160C` 为 `0x06B33FE0`。`0x06760990 → 0x067E281A` 据此取分段表。条目为 16 B 名称、u32 源地址、u32 长度，步长 24 B，遇空名或索引到 31 停止。启动可动态注册其它段。

| 数据 | [核] 范围和来源 | [推] 使用边界 |
|---|---|---|
| `com_DDR_RW.bin` | 首次路径 `0x0676D748 → 0x067E2A0C`，全局指针有效且非 `0xBAD0DEAD` 时读取加载表 `+0x1DC/+0x1E0`。镜像头 `+0x17DC/17E0` 为 `0x06000000/0x07FFFFFC`，长度直接相减，得 **`0x01FFFFFC`（33,554,428 B）** | 覆盖 APP、OSLO 主 RAM、TCB 和保留区候选地址，末 4 B 未计入。本次文件实长与头一致，逐段发送期间 RAM 可能已改变，不能保证所有缓存和区段同时一致 |
| `com_errlog.bin` | `0x0676D750 → 0x067E2A26` 检查环初始化值、轮转状态和索引，上限 `0x8000`，可分段送出 | 官方界面的同名文件用于日志，不能直接当作 DDR |
| `com_EE_Hbuf.bin` | `0x0676D754 → 0x067E29BC` 单独发首项。p5 表首项为 `EE_Hbuf`，源 `0x079A6024`、长度 `0x30C` 即 780 B | 从正文开始，跳过 4 B 头，长度超过 764 B 正文 16 B。不可按含 magic 的完整保留区直接解码 |
| `COM_DTCM.BIN` | `0x0676E060 → 0x0676DE2C` 注册 `0x0676DE5C`。`0x0676D7F4 → 0x0676C958` 扫描 `0x06C051C4` 的十个回调。USB 路径发送 `0xB0020000` 起 `0x8000` B | DTCM 在上述 DDR 以外，需单独映射 |
| `com_MipsRam.bin` 等 | `0x0676D802 → 0x067E29DC` 从第二项起逐条发送，p5 第二项 `MipsRam` 为 `0x079A4000` 起 `0x1000` B | 以实际注册表、文件名、地址和长度为准，不能推断所有运行时区域都会保存 |

[核] `0x0676E032` 设 `[0x06B217CC]=0x079A6024`。`0x0676CBE4` 对非重入且参数有效的记录写正文，`0x0676CBAE(1)` 对 `[0x079A6024,0x079A6320)` 的 382 个小端半字求和再按 16 位取反，写 `0x079A6022`，最后写 `0x079A6020` 的 magic `0x57E2`。`0x0676E088` 复核。以下偏移均相对 **正文**，单槽步长 764 B。

| 偏移（十进制） | 数据及有效性 |
|---|---|
| +2、+4、+12 | u16 类型、8 B 时间数据、100 B 摘要。异常可附加 PC，文件名可能截断 |
| +112 至 +191 | 从 `0x06C05124` 拷 80 B。前 16 字为寄存器槽，+64 为状态字，硬异常后继槽可含 DFSR/DFAR。第 20 字含义未定，回放时正文 +188 可被复位原因覆盖。ASSERT 的 PC/SP/LR/CPSR 来自异常处理函数内，不能覆盖入口黑匣子值 |
| +192、+193 | 类型 2 时从 `[0x06C05158]` 指向的 SP 拷 512 B，分别受 `[0x06C0524A/4B]==2` 控制。类型 16 为调用者提供的最多 512 B 负载，0 为空。只有类型 2 可尝试按栈解释 |
| +716、+728/+732、+760 | 任务名或 `INTRRPT/Unknown`、任务相关字段、警告计数。不能只据名称决定当前 TCB |

#### 4.3.6 自动复位留痕与 `crash.rs` 取舍

**[核] 默认配置下，`mode=5` 的普通增强崩溃在下次启动时会被校验和清除，默认不写 `EEhandlerV3_Log.bin`。`rust_main` 已错过原厂记录。** 这是本版镜像初值和启动控制流结论。实测模式 3 导出前的文件阈值为 0。[未] 未读取设备 NV，也未采样复位后启动代码清区前后的内存。

1. [核] 故障阶段 `0x0676D6A2 → 0x0676CBE4` 组织正文，`0x0676CCD6..CE0` 拷 80 B 上下文，`0x0676CED4` 置校验头。`0x0676D6A8` 重读全局模式为 5 时走 `0x0676D6E2` 复位，未进入 USB 等待。
2. [核] 正常启动的 `0x06760F8C` 先在 `0x06760F90 → 0x06760072`、`0x06760074 → 0x0675FD5A` 进入初始化。`0x0675FDB0` 装载平台配置，`0x0675FDD8 → 0x0676C1A0`，`0x0676C1AA → 0x0676E032` 绑定 EE 正文指针。`0x0676C1BE..C8` 在 `0x06C0523C/3D` 任一非零时调用 `0x0676E0BE`，缺省二者均 1。两者都关时跳过该步骤，不据此保证旧记录有效。
3. [核] `0x0676E0C2 → 0x0684BA40` 取得复位原因。`[0x06C0523F] != 0` 且原因 bit0 置位时另建 `EE_SYS_RESET`（类型 300），清寄存器区、填原因后 `0x0676E12A` 调文件例程并直接返回。此开关默认 0，该分支不能当作上次断言。
4. [核] 普通分支 `0x0676E134 → 0x0676E088` 检查 magic 与反和。有效时 `0x0676E144` 改写正文 `+188` 的一个原因字节，按 `[0x06C05241]` 选择日志回放 `0x0676C308`，再在 `0x0676E188` 调文件例程。`0x0676E18E → 0x0676CBAE(0)` 清 `[0x079A6020,0x079A6330)` 共 784 B，模式 4 可在此后停驻。普通返回及无效记录均由 `0x0676E1B0` 尾调清区。随后 `0x0676C1D4..1EC` 又写 `0x079A6320` 起的尾部标识，故**不能要求全部 784 B 在 APP 时仍为零**，旧 magic 与 764 B 正文已被清掉。
5. [核] 同一启动函数的原始 Thumb 分支 `0x06761026/28/2A` 跨文字池到 `0x06761230/64/4E`，不能在 IDA 提示的 noreturn 截断。`0x067612BE B.W 0x069F0000` 后 `0x069F0020 → 0x06854248` 才调用 `[app+4]`。`0x069F0042` 创建的 `0x069FC99E` 在 `0x069FC9DE/EE` 用 Thumb 指针 `0x06854267` 创建 `quec_open`，`0x06854294 BLX R1` 调 `[app+8]`，由 APP 创建 `rust_main`。这里判断的是任务入口时序，不把早期 `[app+0]` 与 `rust_main` 混同。

**[核] 唯一确认的普通转存文件。** `0x0676C1F8` 读 `u32[0x06C05244]`（EE 配置 `+8`），为 0 立即返回。非零值是按字节比较的回绕阈值。路径来自 `[0x0697A6C8] → 0x069DC7D0`，字面量就是 **`EEhandlerV3_Log.bin`**，无目录前缀。`0x0676C208` 先以 `rb+` 尝试打开，失败在 `0x0676C23E` 以 `wb` 创建。两者均走 `0x06809A5C`，即 `ql_fopen` 导出桩 `0x06AD9BE0` 所到的 FDI 路径 `0x067E3220`。p0–p5 直接调用扫描仅见上述 `0x0676E12A / 0x0676E188` 两处调用文件例程，未找到普通启动再另存其它文件的证据。

| 步骤 | 文件格式与覆盖规则 |
|---|---|
| 初始位置 | `u16[0x06B217BC]` 缓存下次写入的字节偏移 `next`。新启动缓存初始为 0，已有文件且缓存为 0 时 `0x0676C21E` 从文件 0 读小端 2 B。新建分支沿用缓存 |
| 写正文 | `0x0676C254` 比较 `next >= threshold` 时先回到 0。`0x0676C266` 直接 `seek(next,0)`，`0x0676C286` 写 764 B。阈值只检查起点，末条可超过阈值。无独立条数或代数 |
| 更新位置 | `0x0676C2A0..A4` 以 16 位截断 `next + 764`，`0x0676C2AC` 回到 0，`0x0676C2CA` 写 2 B 新位置再关闭。因此记录从 `0,764,1528,…` 开始，位置字覆盖第 0 条的前两个字节，类型在 `+2`。首条之后文件长 764 B，头字 `0x02FC`。回绕覆盖旧槽，文件末端可能保留旧数据 |

[核] 原厂读回路径提供了独立佐证。`0x0676C39E` 在 `0x0676C3C6` 用 `rb` 打开同一名字，从偏移 0 开始每次读 764 B（`0x0676C462`）。`0x0676C442` 将**读入副本**的首半字清零后交给 `0x0676C308` 按类型输出，直到短读，在 `0x0676C650` 关闭。另有 `0x0676C65C → 0x0680A962` 删除同名文件的独立函数。读、删的 Thumb 指针分别位于 `0x06976098 / 0x06976094`，普通启动回放没有直接调用这两个入口。

**[核] 文件存在性查询边界。** `+QFLST` 表项 `0x06B26340 → 0x06A31F5C`，两参数槽。`0x06A32410/0x06A32438` 校验路径和存储类型，去掉 `UFS:` 后由 `0x06A324C2 → 0x06A93F72` 提交类型 12 的请求。`0x06A97FA8` 通过 `0x06A93690` 取 UFS 表 `0x06BDEDE4`，`0x06A98000` 间接调用 `+0x24` 的 `0x06A938CC`。有两处容易造成误判。

- [核] 默认 `u8[0x06B3A128]=0`。普通单文件查询在 `0x06A93910..1A` 调 `0x06A92002` 追加五字节 `_QUEC`，通配枚举 `0x06A979E0` 也经过 `0x06A93DBE` 后缀过滤。原厂日志是无后缀的原名。默认列表里看不到它，不能判定它不存在。
- [核] 第二参数为 1 的精确文件名查询可跳过追加，走 `0x06A93922 → 0x0680AC8C(path,0)` 和 `0x06A93946 → 0x0680AB32` 取元数据。但参数先写共享 RAM 字节 `0x06B3A128`。正常完成在 `0x06A981CE` 清零，取大小失败的 `0x06A98012..2C` 直接返回，未经过清零点。这个分支可能改变后续文件操作语义，不能视作无副作用的探测。本轮未发送文件命令。`+QFDIR` 所见为 `pwd/cd` 目录操作，也不能据此判断指定文件。

**[未] 当前板上是否存在该文件仍未知。** [推] 最直接的非创建式探测是现有 [HAL fs](../../crates/ec200a-hal/src/fs.rs) 的 `fs::stat("EEhandlerV3_Log.bin")`。当前 `net_demo` 未提供该命令。后续可单独提供只读入口，区分不存在、无权限和 I/O 失败。若存在，可用 `File::open("EEhandlerV3_Log.bin", OpenMode::Read)`，配合 `File::seek(offset,0)` 和分段 `File::read`，无需新 FFI。先检查 `next >= 764`、`next % 764 == 0`、`next <= 文件长度`，再试读 `next - 764` 的完整一条，检查类型和时间。文件仅含正文，已改写复位原因，没有 DDR 的 `0x57E2` 和反和头，无法按 USB Dump 直接导入。遇 16 位溢出、半写、头损坏或重新创建时不能保证找到最新记录。[未] FDI 与物理 FS_U littlefs 或 NV 分区的对应关系见[外设 ABI §7.2](../abi/eth_pm_abi.md)，目前没有板上文件样本，也未证实 APP 的实际读取权限。

[核] [外部工程的热复位验收](#accept-demo)验证了 `0x07C7F200` 内的 Rust `PAN1` 摘要及[启动任务中的显式转存](../hal/hal_api.md#nv-v2-和显式-panic-转存)。它与 `0x079A6020` 的原厂 EE 正文分开，未读取或启用 `EEhandlerV3_Log.bin`。

**[推] 保留最小可选黑匣子。** 桌面开发优先复用原厂 USB Dump 与主机 GDB，避免在 `ec200a-rt` 增加整片 RAM 导出或另一个调试协议栈。需要无人值守自动复位留痕的应用按需安装 `crash::install_crash_hook`，Rust Panic 摘要另用 `enable_panic_record()`。默认文件阈值为 0，正常启动已清区，启用文件也无法保证断电原子性。更重要的是类型 350 保存的是处理器内部现场，单凭这组寄存器不能保证恢复 `0x0680958C` 的实参、原 SP/LR 和入口栈。§3.5.2 的返回地址另有完整 DDR、匹配代码与栈帧作为依据。USB 等待又与无人值守恢复存在冲突。缺少等价的入口证据与稳定的自动复位读取路径前，**不能彻底删除 `0x07C7F200` 记录**。

## 5. 复核索引和推荐排期

[核] 本轮使用本机归档 OSLO 原始段及 IDA 库的工作副本。p0–p5 的 SHA-256 前 16 位依次为 `5af473ef7e49d2bb`、`bd2e4d9f9e3c4dcc`、`2d16953967b17044`、`4f526edb1750caf4`、`1ef3e1d9c890beae`、`e15c47b20c8184e9`。OBM 副本与本次 ZIP 内的 75,416 B 映像逐字节核对。固定地址移植到其它版本前需重新核验。

| 要复查的结论 | 最小离线复核入口 |
|---|---|
| 下载器与分区 | QPYcom 的 `blfFwDownload / fw_download`，SWDConsole 副本 `0x00406400 / 0x00435560 / 0x004268B0 / 0x00454AE0 / 0x0040BFD0`，QFlash 7.4 副本 `0x004B0AB0` 及两套 DLL 的导出。按 ZIP 内 BLF 的 `Image_ID` 与 FBF 描述符逐项关联，另查 `EraseOnly_Option` 和 TIM `+0x2D8` |
| 引脚和 eFuse | `tools/ida/ida_eval.py` 目标 `oslo_p3`，查 `0x067654CC`、`0x06760490`、`0x0684AC30`、`0x067B94EC` 的汇编及上层调用。必须核对被反编译折叠的寄存器写入 |
| TCB 和异常 | 同一目标查 `0x06838BEA`、`0x0693D430`、`0x06941874`、`0x06941A40`、`0x0688F718`、`0x0676DC04` 和三条异常分派。p3 原始段 ARM 入口按 `0x06720000` 为基址，p5 低地址代码按 0 为基址复核 `0x64FC..0x6670`、`0x7938..0x7A30` |
| EE 和 YModem | `tools/ida/ida_eval.py` 在 `oslo_p3` 查 `0x0676C1F0 / 0x0676E0BE`，对照 `0x0675F4D2` 与 `0x06760154` 的读写方向。`oslo_p4` 查 `0x06A210C0`，回到 p3 查 `0x067D7CAA / 0x067D7ECA / 0x067D7CC8` 与分片发送 `0x067D7DB8` |
| GDB | `arm-none-eabi-readelf --debug-dump=frames dist/net_demo-4721b65/net_demo.elf` 检查 FDE。用 `arm-none-eabi-objdump -d --start-address=0x0733D780 --stop-address=0x0733D7BC dist/net_demo-4721b65/net_demo.elf` 复核栈偏移。按 §3.5.1 运行接收和回放测试 |

**[核] 主机侧统一使用 `ec200a-cli`。** 已完成本板全包下载、刷后独立存活核查、原厂 USB 接收与离线多线程回放。按 §1.4 区分厂商成功、USB 恢复与应用就绪，避免因单次探测失败再次擦写。

| 优先级 | 交付范围 | 验收条件与停止条件 |
|---|---|---|
| P0 已验收 | Rust CLI 主机回归 | Windows 的 63 个单元测试与 24 个集成测试覆盖三种模板、FOTA、模拟输入和本地样本。见 §1、§3.5 |
| P0 已验收 | 本板原厂 Dump 与多线程回放 | §4.3.4 的 21 个文件、自动复位、联网和三项回读均核对。§3.5.2 列出 187 个任务，完成断言和三个 APP 线程回溯 |
| P0 已验收 | 本板 `net_demo` 全包烧录 | §1.4 记录单次切换、下载成功、重枚举以及独立复核。测试槽保留不构成分区安全承诺 |
| P0 已验收 | 本板 `periph_demo` 下载后自动就绪探测 | §1.4 的第 2 次 PING 发送后成功，探测窗口内用时 1,193 ms，CLI 退出 0。失败仍须保留尾部输出和现场，禁止自动重刷 |
| P1 | 只读 CPU 身份和有资料支持的调试字段 | 先交付 MIDR 和明确的 `skipped` 说明。取得 R5 与 ASR 资料后才引入 CP14。无电气图纸不接探针，无锁定位定义不下熔丝结论 |
| P2 | 归一化异常帧、栈扩容、ThreadX 任务列表和顶帧 | 先确认 RAM 所有权、热复位保留、短临界区上界、变动任务与坏指针处理。检查 `IRQ1`、心跳、内存水位与采样失败行为。可先用普通 RAM 做运行时快照 |
| P2 | USB 独占或受限 RNDIS RSP 直连 | 单客户端，超时恢复，跨区读与所有写请求被拒。保持系统心跳、网络和看门狗正常，确认停用后没有监听和串口占用 |
| P3 / 条件立项 | APP-only、J-Link、交互式断点 | 单分区需可验证下载计划。J-Link 需信号与授权证据。先评估 APP 协作式暂停点，硬件断点及单步待可恢复异常路径得到验证后再考虑 |
