# AGENTS.md — EC200A Rust 固件仓库工作纪律

本仓库是 EC200A（ASR1803S，ARMv7-R）纯 Rust 固件工程。**所有在本仓库工作的 agent / 开发者
都必须遵守以下 5 条铁律**，以及目录与底座约定。

## 5 条铁律

1. **禁止根目录散落过程文档。**
   仓库根目录只允许：`AGENTS.md`、`README.md`、`README_EN.md`、`CHANGELOG.md`、`LICENSE-MIT`、`LICENSE-APACHE`、`Cargo.toml`、`Cargo.lock`、`.gitignore`、`.gitattributes`、
   `.cargo/`、`.github/`、`crates/`、`examples/`、`tools/`、`docs/`、`vendor/`、`dist/`。
   调研笔记、实验记录、临时报告一律不要放根目录；需要长期保留的结论写进 `docs/` 对应主题文件。

2. **禁止数字前缀临时脚本。**
   不要新增 `17_xxx.py`、`18_xxx.py` 这类序号脚本或一次性脚本。工具按用途命名，构建脚本放
   `tools/build/`，离线测试和文档检查放 `tools/tests/`，只读 IDA 辅助工具放 `tools/ida/`。
   一次性试验放 `tools/scratch/`（已 gitignore），用完即弃。

3. **构建产物放在专用输出目录。**
   `cargo build` 产物在 `target/`（gitignore）。仓库示例由 `ec200a-cli build` 把 ELF 副本、`*.raw.bin`、`app.bin`、
   `*_fbf.bin`、`*.zip`、`check.txt`、`layout*.txt`、`verify*.txt`、`SHA256SUMS.txt`
   全部写入 `dist/<Example>/`。外部独立项目在自身的 `dist/<binary>/` 或指定的独占输出目录构建。
   不得清空外部路径。独立项目集成测试仅用仓库外自建的临时项目，退出时清理。不要提交构建产物。
   由 `cargo ec200a init` 按[来源和摘要](vendor/README.md)准备本地参考包与下载引擎。严禁将厂商文件、带原厂镜像的构建产物、私有备份或含这些文件的历史纳入公开仓库。

4. **文档原地更新，不堆勘误。**
   `docs/` 里的文档只保留**当前最终事实**：发现错误就直接改正文（连同表格/数字/哈希），
   不要追加 "勘误/更正/历史记录/旧版本" 之类的段落或作废表格。过时内容直接删除；
   需要考古请查只读归档（见下）。

5. **每次改代码必须通过 Rust CLI 的五应用构建。**
   任何对 `crates/`、`examples/`、`tools/`、`Cargo.toml`、链接脚本的改动，提交前必须运行：

   ```text
   cargo --offline ec200a build --example bringup
   cargo --offline ec200a build --example embassy_demo
   cargo --offline ec200a build --example os_demo
   cargo --offline ec200a build --example net_demo
   cargo --offline ec200a build --example periph_demo
   ```

   代理批量执行时建议对子进程设置 `EC200A_OUTPUT=json`，或单次传 `build --example bringup --json`、
   `size --example bringup --call-graph --top 1 --json`。分开捕获 stdout 和 stderr，先读退出码和单份 JSON。
   构建失败先看 `stage`、`failed_checks`、`stderr_tail`，必要时才读本次 `log_path` 指向的本机日志。
   `-v` 可临时恢复完整输出。预检必须显式加 `--dry-run`，输出选项不改变设备操作权限。

   要求每个应用的 `check.txt`（汇编/ABI/镜像检查：通用 + 该 app 专属断言）、`verify.txt`（ZIP 校验）、
   `verify_orig_roundtrip.txt`（BETA0002 底座回环）**全部 PASS**，否则不得提交/交付。
   改动 `crates/` 时要五个 app 都跑（`bringup` 不得被 embassy/alloc 拖累，`embassy_demo` 不得破坏
   通用 ABI，`os_demo`/`net_demo` 必须保持零 alloc 且不引入全局分配器）；只改 `docs/` 时可跳过，
   但要在提交说明里注明。

## 目录结构

```
Cargo.toml                  workspace（3 个核心 crate：ec200a-sys / ec200a-rt / ec200a-hal + 主机入口宏 + 5 个内置示例）
.cargo/config.toml          默认 target = armv7r-none-eabi
crates/ec200a-sys/          OSLO 固定地址常量 + extern "C" FFI 声明（+ 绝对地址 stub：UART/RTOS 任务/
                            信号量/mutex/queue/flag/SIM/驻网/拨号/lwIP/时钟/复位/cache）+ 动态 resolver + 诊断保留区
crates/ec200a-macros/       仅主机编译的 entry 过程宏，只用标准 proc_macro。由 ec200a-rt 默认重导出
crates/ec200a-rt/           底座调用只依赖 ec200a-sys（严禁依赖 ec200a-hal）：link.ld（基址 0x07330000，
                            RAM_END 0x07470000，__heap_start/__heap_end）、APP 头 3 指针、entry0/4/8、
                            .bss 清零、版本防呆（0x06B51BBC / 0x06ACB071）、panic_handler、heap_region()、
                            critical-section（CPSR 保存/恢复）、可选 feature `embassy`（ThreadX 信号量唤醒的
                            raw Executor + 5 ms tick 时间驱动；信号量/时钟/睡眠由本 crate 直接调 ec200a-sys）、
                            显式注册 `crash`（post-format/ASSERT/异常 trampoline + 0x07C7F200 fatal 黑匣子）
crates/ec200a-hal/          硬件/OS/网络抽象（默认同步，异步仅需 embassy）
                            rng — 实例独占的非密码 PCG32，兼容 rand_core 0.10 / 0.9 / 0.6
                            embedded-hal 0.2 / embedded-io 0.6 — 旧版 GPIO、延时、阻塞总线和字节流 Trait，详见 docs/hal/hal_api.md
                            port3 — USB port 3（TX 门控 0x06B32F54 + open/write/read）；
                            download — 软进下载（0x07C7F048=0x444B4E4F + cache flush + reset）；
                            os — 零分配 OS 原语（Semaphore/Mutex<T>+MutexGuard/Queue<T: Copy>/Task/spawn_task!/
                              block_on/systicks；无 alloc、无 embassy-executor、无全局分配器）；
                            audio — 8/16 kHz 单声道整块录放，静态回调按代际隔离。外接路径独占 PCM 与 I²C0。
                            sys — 系统诊断、显式复位与关机。console — 独占 Port3 和显式软下载
                            net（embedded-io 和 embassy-sync）— 4G 蜂窝管理 + lwIP Socket：
                              cellular（Modem/DataCall/SIM/驻网/显式 PDP/IPv4+DNS/wait_register/身份与信号/运营商/小区/NITZ）、
                              usbnet（UsbNet/WorkType，内部 AT，显式模式与 CID 1 共享控制）、
                              netmgr（BETA0905 指纹守卫，显式只读 netif、驱动计数器和防火墙运行表）、
                              events（PDP、NW、SIM、短信静态队列与单消费者），sms（就绪、SMSC、CPMS、指定索引读删、文本发送）、
                              sync（TcpStream/TcpListener/embedded-io Read+Write/UdpSocket/resolve_v4），
                            net::async_io（feature `embassy`，并启用 embedded-io-async + embassy-time）：
                              固定 8 槽 + 后台 ThreadX net_reactor 线程 + O_NONBLOCK/lwip_select 20 ms 轮询；
                              AsyncTcpStream/AsyncTcpListener/AsyncUdpSocket，
                            net::tls（TLS 1.2 客户端 TlsStream，加开 embassy 提供 AsyncTlsStream），
                            全局 lwIP 锁（crate::os::Mutex<()>）+ select 分片保证同步/异步共存；
                            periph（embedded-hal v1.0 + embedded-io）— 片上外设/文件/低功耗：
                              peripherals（Peripherals::take 单例 + Peri<'d,T>/reborrow；30 个 ZST 引脚与
                                Uart/Spi/I2c 关联引脚类型约束，禁止同时复用）、
                              delay（任务上下文 DelayNs，5 ms tick）、gpio（Output/Input/Flex，ExtiInput 用静态 WakerSlot 等待边沿，
                                HISR 无参回调只做计数+wake，wait 完成/取消自动 disable+unregister）、
                              uart（Uart::new_blocking/new_async + split；Uart1/Uart2；异步 RX 使用
                                ql_uart_register_cb 的 (port,&len) 回调；最后一个半句柄 Drop 才 close）、
                              spi（Spi0→ql port0 / Spi1→ql port2；Blocking/Async SpiBus）、
                              i2c（I2c0 固定 ql port0，需外部 1.8 V 上拉；Blocking/Async I2c）、
                              adc / rtc / wdt（电压、日历和软件任务看门狗，Peripherals 独占令牌）、
                              worker（embassy：单一静态 job + ThreadX 卸载线程，prio 101；
                                空闲只 Semaphore::wait_forever，静态 256 B 分片缓冲，支持取消）、
                              fs（Fs 服务令牌、File Drop 自动 ql_fclose、write_atomic、nv 模块的 A/B 配置）、
                              pm（Pm 服务令牌 + autosleep_enable + RAII SleepLock + USB 状态 + VBAT 与开关机原因）
examples/bringup/           bring-up 应用：每秒 "pure rust alive #<n>"，收到 "BOOT" 进下载（无 alloc/embassy）
examples/embassy_demo/      no_std+alloc+embassy 示例：应用层 LlffHeap #[global_allocator]；
                            2 个 async 任务（1 s Timer 心跳 + 动态分配；PING/MEM/BOOT shell）
examples/os_demo/           零分配 OS 原语验证（ec200a_hal::os）：后台 ThreadX 线程（Mutex/Queue 生产者 +
                            block_on(Timer::after_millis(200))）+ 主线程 embassy 每秒打印
                            mutex_val/queue_rx/block_on_cnt；PING/STATS/BOOT
examples/net_demo/          零分配 4G/lwIP 验证（ec200a_hal::net）：SIM 状态 → ql_nw_wait_register 循环等驻网 →
                            显式 start_data_call 首次激活 PDP，打印 IPv4/DNS。后台 ThreadX 同步
                            worker（STATUS/DNS/SYNC/DIAL/INFO/CELL/NITZ/PWR/USBNET/SMS/NV、同步和异步 TLS、同步回环）
                            + 主线程 embassy 心跳、EVENTS 消费和 shell。LISTEN 为本机回环，LISTEN LAN 显式通配监听一次。
                            NETSTAT、FW DUMP 和 PROXY 预检仅按命令只读采样，不改 OSLO 规则或 NAT。
                            PROXY 仅在本板 USB IPv4 上接收指定 PC 的一次连接，目标由本地串口指定。
                            HTTPS 和 HTTPS_ASYNC 均校验证书，HTTPS_INSECURE 仅供手动诊断。启动不自动重拨、发送短信、改 NV 或 USB 共享状态
examples/periph_demo/       零分配强类型/异步外设验证（Peripherals::take + reborrow；ec200a_hal 的
                            embassy），port 3 shell + 3 s 心跳。上电不接管外部脚，不写 PM、RTC、PWM。
                            RTC 只读并记录 #111。LOOP GPIO/PWM/UART/SPI 及 PM VOTE 仅接收完整命令行。
                            WDT 与监督复位每次启动二选一。WDT STALL 必须在 30 s 内另发确认行，复位试验最后做。
                            环回各串 1 kΩ，GPIO28/PWM0(脚1)→GPIO29(脚2)、UART1 63/66、SPI0 38/39。
                            I2C 41/42 需外部 1.8 V 上拉
tools/README.md             工具目录与离线检查命令
tools/ec200a-cli/           Windows / Linux / macOS 独立主机包（真实下载仅 Windows），init / new / doctor / build / size / flash / monitor / ramdump / stacks / gdb，独立锁文件
  src/build.rs              构建入口（Cargo → objcopy → LZMA → check → pack → verify → 回环）
                            内置示例用 --example，独立项目用 --project / --manifest-path 和可选 --out-dir
tools/build/                CLI 调度的 Python 脚本
  vendor_inputs.py          init 的下载、摘要核对与本地参考包转换
  lzma_alone.py             raw → LZMA-alone app.bin
  check_image.py            汇编/ABI/镜像核对（Capstone + nm，通用及应用专属断言，含 IRQ1）
  pack_zip.py               生成单层 ZIP（布局借 BETA0001，镜像 100% 取 BETA0002）
  verify_zip.py             ZIP 校验（硬断言 FBF == 9,534,100 B）
tools/tests/                离线测试入口与配套 Rust 测试桩
  test_hal.py               ARM Trait 约束与借用反例、主机外设测试、UDP/TCP 与代理模拟（含 test_proxy.py）
  test_industrial.py        全栈工业参考工程，--host-only 仅验证命令解析
  test_vendor_inputs.py     离线验证 init 原厂输入处理
  check_docs.py             Markdown 相对链接和锚点检查
tools/swdconsole/           仅保留 SWDConsole.exe，版本与 SHA-256 见 docs/tooling/dev_debug_toolchain.md
tools/ida/                  只读 IDA MCP 辅助脚本（不参与构建；export_oslo_exports.py 生成导出表 CSV）
docs/                       README.md 总索引，hal/ 接口与选脚、abi/ 底座与导出、net/ 网络、tooling/ 主机工具链
vendor/                     仅本机保留 BETA0002 SDK 参考包，摘要见 vendor/README.md
dist/<Example>/             构建产物（gitignore）
```

## 底座版本（铁律之外的第二条红线）

* 本仓库所有地址/镜像属 **BETA0002 / BETA0905**：FBF `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin`
  = **9,534,100 B**，OSLO `FALCON_CP_MIFI_TX_lzma.bin` = **6,111,232 B**，APP 窗口 `0x60000`，
  resolver 槽 `[0x06BF2F84] = 0x06ACB071`。
* BETA0001 历史包（FBF **BETA0606** 9,418,516 B / OSLO 6,021,120 B）
  **仅在 `tools/build/vendor_inputs.py` 记录单层布局和压缩规则**，禁止取其任何镜像字节。`tools/build/verify_zip.py` 会硬拒绝 9,418,516 B 的 FBF。
* 改 `ec200a-sys` 地址前，必须先在归档的 BETA0905 反汇编里核对（`docs/abi/ql_symbols.csv` 为准）。

## 只读逆向归档（不要修改/删除）

`../ec200a_fw/` 与 `../ec200a-rust/` 是只读逆向归档：原始/解包镜像、IDA 数据库
（`decomp/app.dec.i64`、`oslo/oslo_p*.bin.i64`）、分析文档、旧版 pure_app 与打包脚本。
它们保留原样用于溯源；**不要在其中新增/修改/删除文件**，也不要把归档路径写进本仓库的
构建脚本。`tools/build/` 的打包与校验脚本对 `vendor/` 只有读取操作。

## 约定

* **主机 CLI** 在 `tools/ec200a-cli/` 内使用独立的 `Cargo.toml`、`Cargo.lock` 和 `.cargo/config.toml`。
  保持根 `workspace.exclude`，固件依赖图和目标与主机工具隔离。主机通用能力使用成熟 crate，
  依赖变动一起提交主机锁文件。`windows-sys` 仅用于设备、进程检查、监控 Ctrl+C 和 ConPTY 子进程，Unix 用 `libc` 安装和恢复 SIGINT 处理器。串口使用 `serialport`。
  在该目录中，若缺少缓存，先在联网环境执行 `cargo fetch --target host-tuple --locked`。从仓库根运行
  主机 Cargo 构建和测试时显式传 `--manifest-path tools/ec200a-cli/Cargo.toml --target host-tuple`。
  先按[独立项目指南](docs/tooling/quickstart.md)准备固件构建工具和离线缓存，再构建五套 dist，备好 GNU ARM GDB/readelf。
  使用外部项目时由 `ec200a-rt` 导出 `ec200a.ld`，外部检查保留通用 ABI、IRQ1、软下载和零分配断言。不要并行重建 GDB 在用的 ELF。
  在主机包目录运行 `cargo fmt --check`、
  `cargo clippy --all-targets --offline --locked -- -D warnings` 和 `cargo test --offline --locked`。
  完整本地测试（含五应用、独立项目和私有样本）加 `-- --include-ignored`，`EC200A_TEST_RAMDUMP` 和 `EC200A_TEST_ELF` 可指定配对样本和 ELF 的绝对路径。
  重建前将配对 ELF 另存至 `dist/` 其他子目录。历史样本默认先找 `dist/net_demo-4721b65/net_demo.elf`。
  测试使用模拟串口、主机进程、离线回放与 `flash --dry-run`，不操作模组。构建缓存 `tools/ec200a-cli/target/` 已忽略。
  主机下载与调试统一使用 `ec200a-cli`。`--probe-console` 会启动真实引擎，只能在确认无下载目标时显式使用。
  仅 `PING` 可周期探测，禁止自动重试 BOOT、下载或强杀正在擦写的进程。设备操作边界见[工具链 §1](docs/tooling/dev_debug_toolchain.md)。
* **固件工具链 / edition** 使用 Rust **edition 2024**（workspace `resolver = "3"`，需 rustc ≥ 1.85，本机 1.97.1）。
  裸机 target `armv7r-none-eabi` 没有 `libtest`/`std`，所以每个固件 crate 的 `[lib]`/`[[bin]]` 都显式
  `test = false`（lib 另有 `doctest = false`、`bench = false`）——**不要删掉这些字段**，否则
  `cargo check --all-targets` / rust-analyzer 会报 `can't find crate for test`。
  `cargo check --all-targets`、`cargo build --release`、`cargo test` 都应静默成功；逻辑验证不靠
  `cargo test`。修改 HAL 时运行 `python -B tools/tests/test_hal.py`，并保留 Rust CLI 的镜像与 ZIP 校验。
  edition 2024 写法：`unsafe fn` 内的 unsafe 操作也要显式 `unsafe { }` 块；`extern` 块写 `unsafe extern`；
  属性写 `#[unsafe(no_mangle)]` / `#[unsafe(link_section = ...)]` / `#[unsafe(naked)]`。
* **文档**　[分类总索引](docs/README.md)、[HAL 接口与迁移](docs/hal/hal_api.md)（Trait、错误和编译期借用边界）、
  [OSLO 能力与封装路线](docs/abi/oslo_capabilities.md)（475 项导出、内部调用前提、风险与验收边界）、
  [开发与调试工具链](docs/tooling/dev_debug_toolchain.md)（刷机预检与擦写边界、JTAG、CP14、ThreadX 栈高水位与多线程 GDB 回放、原厂 YModem、自动复位留痕与 NV 持久性）、
  `docs/abi/memory_map.md`（Flash/RAM/MPU、APP 安全上限 0x07470000 + heap 区、时间基准）、
  `docs/abi/boot_abi.md`（LOGO 解压、OSLO 交接、软进下载与 USB 枚举超时（≈0.9 s）、RTOS 信号量/mutex/queue/
  flag/task/时间基准/resolver/critical-section/embassy 运行时）、`docs/abi/usb_port3.md`（port 3、TX 门控、
  错误码、诊断块）、`docs/net/net_abi.md`（4G 驻网/PDP、TCP 监听、异步 reactor 与取消），
  [QuecPython 片内能力与 ABI](docs/abi/qpy_onchip_abi.md)（实际注册表、USBNET 与端口回退、短信、蜂窝事件、电源和 NV），
  [网络防火墙与流量计数](docs/net/net_firewall_abi.md)（p5 低地址映射、规则表、NAT、驱动计数与 RNDIS 验收），
  [蜂窝诊断 ABI](docs/net/cellular_abi.md)（标识符、CSQ 和 36 B 信号快照），
  [TLS 客户端 ABI](docs/net/tls_abi.md)（BETA0905 对象跨度、BIO、CA 和连续连接验收），
  [音频、PCM 与 UART2](docs/abi/audio_pcm_abi.md)（回调与持久化边界、共享引脚）、
  [厂商 FOTA](docs/abi/fota_abi.md)（升级参数、分区与掉电风险）、
  `docs/abi/eth_pm_abi.md`（以太网 RMII/YT8512H 驱动与 PHY 选型（YT8522H 不可
  直换，优先 YT8512H 3.3 V）、低功耗 pm/autosleep/wakelock 与 DRX 前提、Flash FS_U/FS_B 文件 API 与
  `0x8F0000..0xE70000` 保留区/禁区；**FS/pm 已接 FFI**（`ql_fopen`/`ql_fclose`/`ql_fread`/`ql_fwrite`/
  `ql_fseek`/`ql_remove`/`ql_rename`/`ql_stat`、`ql_autosleep_enable_safty`/`ql_sleep_flags_*`/
  `ql_usb_get_connect_state`；无 `ql_ftell`/`ql_spi_release`/`ql_i2c_release` 导出）、
  `docs/hal/pinout_periph.md`（EC200A-CNHA 外设引脚与底层
  编号对照（QuecPython `Pin.GPIO1..47`→app 47 项表→芯片 GPIO 号→OSLO `ql_gpio/eint`；UART0/1/2、SPI0/1、I2C0
  端口与物理脚/签名/结构体；RMII/UART0/boot strap 冲突；1.8 V 1 kΩ 环回接线：GPIO28→GPIO29、UART1 63/66、
  SPI0 38/39、I2C 41/42+4.7 kΩ 上拉。**GPIO/ExtInt、UART、SPI、I2C、ADC、RTC、软件 WDT 已接 FFI**，见 `ec200a_hal` 的
  片上驱动）、`docs/abi/oslo_exports.md` + `docs/abi/oslo_exports.csv`（474 静态项 +
  1 预置项：名/地址/Thumb/分类；439 项已哈希核对，未恢复名称留空，**不得猜测/编造**）、`docs/abi/ql_symbols.csv`
  （`ql_*` 签名）。新事实写进对应主题文件并原地更新。
* **代码**：`unsafe` 只出现在 `ec200a-sys`/`ec200a-rt`/`ec200a-hal` 的硬件/ABI 边界及
  `examples/*` 启动胶水；`examples/*` 只调用 HAL 封装。`#![no_std]`、`panic = abort`。
  **分配器只允许出现在应用层**：`ec200a-rt`/`ec200a-hal` 不得声明 `#[global_allocator]`、不得依赖
  分配器 crate；`ec200a-rt` 只导出 `heap_region() -> (*mut u8, usize)`（link.ld 的
  `[__heap_start, __heap_end) = [ALIGN8(__bss_end), 0x07470000)`，严格 `< 0x07480000` 的 OSLO 数据），
  由应用决定用量。embassy 接入放在 `ec200a-rt` 的 feature `embassy`（默认关，不拖累 `bringup`）：
  `__pender` 只释放 ThreadX 信号量；主循环 `poll()` 后用时间驱动的下一到期时间算 `ql_rtos_semaphore_wait`
  的**毫秒**超时，且在临界区外调用；**禁止 WFE/WFI 空转**；`check_image.py` 对 `__pender`/等待/时间基准/
  无 WFE 有断言。
* **Crate 拓扑**：workspace 只有 **3 个核心 crate** —— `ec200a-sys`、`ec200a-rt`、`ec200a-hal`
  （OS 原语与网络层分别是 `ec200a_hal::os`、`ec200a_hal::net` 模块，**不是独立 crate**；不要再拆分）。依赖方向：
  `ec200a-sys ← ec200a-rt`、`ec200a-sys ← ec200a-hal`、examples → `ec200a-hal`/`ec200a-rt`/`ec200a-sys`。
  运行时直接重导出 `entry`，仅在主机上编译 `ec200a-macros`，不引入第三方宏依赖。
  **`ec200a-rt` 的底座调用只依赖 `ec200a-sys`，严禁 `rt -> hal` 反向依赖**。
  HAL 和运行时默认同步，唯一开关 `embassy` 增加异步 Trait、网络与时间驱动。同步 HAL 同时提供新旧 Trait、
  `rand_core`/`rand_pcg` 和事件队列所需的 `embassy-sync`。未使用的代码由 Release LTO 裁剪。
  整机、蜂窝、USB 共享和 NV 写入均须显式调用，不靠 feature 授权。遵守 [RMII 诊断和持久化边界](docs/hal/hal_api.md#rmii)。
  HAL 不暴露 `nb` 串口接口。`rng` 仅用于非安全场景，禁止给 PCG32 标记 `CryptoRng`。
* **OS 原语**（`ec200a_hal::os`，只依赖 `ec200a-sys`，**禁 alloc / embassy-executor / 全局分配器**）：
  `Mutex` 是**非递归二值互斥**（OSA 与 `init=1,max=1` 信号量同核，超时/忙 = `-6711`），`MutexGuard`
  是 `!Send`，禁止跨 `.await`；`lock`/`lock_timeout(>0)` 禁 ISR（`-6737`），`try_lock`（ticks=0）可在 ISR；
  `spawn_task!` 每个展开点使用一次性静态槽，在 IRQ 开启的任务上下文发布 `Send + 'static` 数据后调 `Task::spawn`。
  `Queue<T: Copy>` 依赖 IDA 核对过的值拷贝语义（`msg_size ≤ 256`，`(msg_size+4)*max_msgs`）；
  `block_on` 用局部 `Semaphore` + `RawWaker`（零堆），waker 生命周期仅在调用期内有效。
  `ec200a-rt` 的 embassy 模块**不依赖 `ec200a-hal`**：执行器唤醒信号量、`ql_rtos_get_systicks` 时钟与
  失败空转的 `ql_rtos_task_sleep_ms` 直接调 `ec200a-sys::ffi`（薄封装只存在于 `ec200a-rt` 内部）。
  可能迟到的网络和定时器唤醒用 `block_on::block_on_static`，每个等待线程独占一个常驻信号量。
  `examples/os_demo` 是零分配应用（无 `#[global_allocator]`/`alloc`）。
* **网络层**（`ec200a_hal::net`，`embassy` 才引入 `embedded-io-async` + `embassy-time`；
  禁 alloc/全局分配器）。全局 lwIP 锁为 `crate::os::Mutex<()>`，所有 lwIP 调用持锁、`errno` 在锁内读取；
  所有 socket 非阻塞，阻塞等待只以 20 ms `lwip_select` 分片持锁（同步/异步可共存）。async 为固定 8 槽 +
  后台 ThreadX `net_reactor` 线程（`select` 轮询窗口 20 ms）+ `ReadyFuture` 槽 waker；`Drop` 必须清槽并
  `lwip_close`；禁止在 async 路径 busy-poll/WFE。`examples/net_demo` 零分配、无全局分配器；PDP 必须显式
  `ql_start_data_call`。监听和客户端共用 reactor。同步和异步 `accept` 返回的流必须借用父监听器直至子流关闭，禁止裸 fd 绕过。槽锁与 lwIP 锁不嵌套，waker 的 clone/drop/wake 都在锁外且 IRQ 开启时执行。
  TLS 工作区由调用者独占提供，内部记录和证书由 OSLO 分配并通过配对 free 释放。`IRQ1` 覆盖 `ql_*`、`lwip_*`、
  `netif_*`、`mbedtls_*`、`quectel_nv_fat_*`、pender 和间接唤醒，时钟计数读取沿用白名单。
  `net_demo` 的 `N14` 核对四类回调仅入队并锁外唤醒，`N15` 核对短信、NV 和停拨的后台命令边界。
  `N16` 核对 netmgr 指纹、只读访问、表与网卡范围及命令入口。`N17` 核对单次代理的地址、来源检查、异步收发和超时清理。
* **新增 FFI 前**：先在 `docs/abi/oslo_exports.csv` 查名字/地址，再在归档 BETA0905 反汇编里核对 C 签名、
  参数顺序、超时单位（ms vs tick）与返回值（`docs/abi/boot_abi.md` §6 已核对的有：`ql_rtos_semaphore_*`、
  `ql_rtos_mutex_*`、`ql_rtos_queue_*`、`ql_rtos_flag_*`、`ql_rtos_task_*`（含 `task_delete`/`task_get_current_ref`）、
  `ql_rtos_get_systicks`、`ql_uart_*`、`ql_power_reset`、`cache_clean_invalidate`；
  网络/lwIP 见 `docs/net/net_abi.md`：`ql_sim_*`、`ql_nw_*`、`ql_start/stop_data_call`、
  `ql_get_data_call_info`、`lwip_*`、`netif_get_default_nw`）。
  `docs/abi/oslo_exports.csv` 由 `tools/ida/export_oslo_exports.py --archive <归档>` 生成（只读归档）。
* **ABI 常量单一来源**：地址只在 `crates/ec200a-sys/src/addr.rs` 定义；`tools/build/check_image.py`
  保留一份独立期望表用于交叉核对（两者必须一致）。
* **产物命名**：`dist/<Example>/EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_<Example>.zip`（刷机包）、
  `..._<Example>_fbf.bin`、`..._orig_roundtrip.zip`（纯 BETA0002 底座回环验证包）、
  `app.bin`、`<Example>.raw.bin`、`<Example>.elf`、`check.txt`、`layout*.txt`、`verify*.txt`、`SHA256SUMS.txt`。
* **Git**：提交前核对 `git status`，`target/`、`dist/`、`tools/scratch/` 已忽略。
  提交说明写清改动点与五应用构建结果。不提交二进制、压缩包或设备 Dump。
* **Git 提交标题**必须使用 Conventional Commits 格式 `<type>(<scope>): <subject>`，包括纯文档提交。
  `type` 仅允许 `feat`、`fix`、`refactor`、`perf`、`docs`、`test`、`build`、`ci`、`chore`、`style`、`revert` 和 `diag`（诊断与定位）。
  `scope` 必填，用小写模块或目录名，如 `cli`、`tools`、`net`、`net_demo`。英文冒号后空一格，`subject` 简述具体改动。
  提交前逐项核对标题，提交后用 `git log -1 --format=%s` 复核。示例为 `fix(cli): 等待应用启动后再确认 REPL 存活`。
