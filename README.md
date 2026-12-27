# ec200a-rs — EC200A 纯 Rust 固件（BETA0002 / BETA0905 底座）

EC200A（ASR1803S，ARMv7-R）应用侧纯 Rust 固件工程：从 OSLO 交接进入，建立 ThreadX 任务，
跑 USB REPL 心跳，并可在收到 `BOOT` 后软进 OBM 下载模式。`no_std`；workspace 收敛为 **3 个核心
crate**：`ec200a-sys`（ABI/FFI）、`ec200a-rt`（运行时；只依赖 `ec200a-sys`）、`ec200a-hal`
（片上外设、`os` 原语、`net` 蜂窝与 lwIP、`tls` 客户端，依赖 `ec200a-sys` 及可选 trait 和时间库）。
`ec200a-rt` 提供 heap 区地址 API、nested-safe `critical-section`、可选 ThreadX 后端 embassy
运行时（`embassy` feature 默认关）；分配器只允许出现在应用层。

五个应用（都输出单层 ZIP 刷机包，`tools/build.ps1 -App <name>`）：

* **`apps/bringup`** — 纯轮询 bring-up：REPL（USB port 3）每秒 `pure rust alive #<n>`；
  收到 `BOOT` → 写 `0x07C7F048 = 0x444B4E4F` → 清 cache → `ql_power_reset()` →
  打印 `DL magic set, reset to download` 并切换出下载口；无 alloc、无 embassy。
  **真机验证**（2,080 B raw / 1,262 B app.bin 的构建）：心跳递增、`BOOT` 进下载、版本防呆
  （底座不符时不建任务/不复位，OSLO/AT 存活）。当前构建 raw 2,940 B / app.bin 1,507 B，静态校验 33/33。
* **`apps/embassy_demo`** — `no_std + alloc` + embassy：应用层 `#[global_allocator]`
  `embedded_alloc::LlffHeap` 取自 `ec200a_rt::heap_region()`；ThreadX 信号量唤醒的
  `embassy_executor` + 以 `ql_rtos_get_systicks()`（ThreadX 5 ms tick）为基准的 `embassy_time_driver`；两个并发任务——
  (a) `Timer::after_secs(1)` 心跳（tick / 实测 elapsed_ms / `alloc::format!` 动态分配 /
  heap used/free），(b) 异步轮询 port 3 RX：`PING`→`PONG`、`MEM`→堆统计、`BOOT`→软进下载。
  **真机验证通过**（`96d69b2` 构建：raw 13,016 B / heap 1,296,880 B，`MEM` 输出
  `start=0x07333610 end=0x07470000 total=1296880`）：1000 ms 节拍精准、动态分配无泄漏、1.24 MiB 堆健康。
  当前构建 raw 12,956 B / heap 1,296,976 B（`MEM` 预期
  `start=0x073335B0 end=0x07470000 total=1296976`），静态校验 42/42，待再次上机复核。
* **`apps/os_demo`** — 零分配 OS 原语验证：`ec200a_hal::os` 的 `Mutex<u32>`/`Queue<u32>`/`Task`/`block_on`；
  后台 ThreadX 线程与主线程并发争抢 mutex 累加并经 value-copy 队列传递；后台线程
  `block_on(Timer::after_millis(200))` 验证跨线程 `block_on`；主线程 embassy 执行器每秒打印
  `os stats: mutex_val=.. queue_rx=.. block_on_cnt=..`，保留 `PING`/`STATS`/`BOOT` 命令。
  无 `#[global_allocator]`、无 `alloc`。**真机验证通过**（并发统计与后台 `block_on(Timer)` 正常）；
  当前构建 raw 7,848 B / app.bin 3,830 B，静态校验 36/36。
* **`apps/net_demo`** — 4G 联网 + lwIP 同步/异步共存验证（零分配、无 `alloc`）：上电在 port 3 打印
  SIM 状态 → 用 `ql_nw_wait_register(10, 2)` 循环等待双域驻网成功 → 读默认 APN（空则空串交给网络分配）
  → 显式 `ql_start_data_call(sim=1, IPv4, apn, "", "", 0)` 激活一次 PDP，成功后打印 IPv4 与主备 DNS。失败不自动重拨。
  之后主线程 embassy 执行器运行心跳（每秒 `net alive #<n> ...`）、事件消费与 shell：`PING`→`PONG`、`STATUS`
  （后台查询 SIM、驻网、当前 IPv4 PDP 和 IP/DNS，附业务计数）、`DNS [host]`（后台 ThreadX worker 线程解析，默认 `example.com`）、
  `SYNC [host]`（后台 ThreadX 线程用阻塞 `sync::TcpStream` 发 `HTTP/1.0 GET /` 打印响应首行）、
  `ASYNC [host]`（embassy 任务用 `AsyncTcpStream`（非阻塞 connect + slot/reactor 唤醒）发同一请求，
  期间心跳继续）、`DIAL`（worker 重试拨号）、`BOOT`→软进下载。
  `INFO` 显示完整 IMEI、ICCID、IMSI、CSQ、RSRP、RSRQ 和有符号 SINR 原值，分享串口记录前请脱敏。
  `CELL` 打印运营商、服务小区和邻区摘要，`NITZ` 并列显示网络时间与 RTC，`PWR` 读取 VBAT 和上次开关机原因。
  `HTTPS [host]`、`HTTPS_ASYNC [host]` 默认连接 `example.com:443`，要求 TLS 1.2、可信 CA 和主机名校验。
  输出状态行及 `heap_before`/`heap_after`，证书失败附 `verify_flags`。仅手动 `HTTPS_INSECURE [host]`
  跳过本次认证并标记 `UNVERIFIED`，不自动降级。详见 [TLS 验收](docs/tls_abi.md)。
  `LISTEN` 验证同步/异步回环。`LISTEN LAN [port]` 默认在 `0.0.0.0:18101` 等一个连接，30 s 超时，
  响应中带来源 IP 与端口。**通配绑定可能对 WAN 可见**，仅在受控网络中测试。
  `USBNET` 只查询运行模式和 CID/PDP 绑定状态，`status=0` 时 RNDIS 本机入站仍可能正常。`USBNET MODE 1`（ECM）或 `USBNET MODE 3`（RNDIS）写 NV，需手动重启。
  `USBNET OPEN` / `USBNET CLOSE` 操作 CID 1，也可能清除自动拨号配置。上电不执行上述操作。
  写入前阅读 [USB 回退清单](docs/qpy_onchip_abi.md#72-usb-防失联与回退清单)，确认有独立救援路径。
  `EVENTS` 查看四类注册结果、计数、丢弃数和近期事件。`SMS WATCH` 开启到达通知，`SMS WATCH OFF` 停止打印，保留原始事件号、存储和 16 位索引。
  `SMS` 查询就绪、SMSC 和三组 CPMS。核对当前读取存储后再用 `SMS READ <index> [PDU]`，读取可能置已读。
  `SMS SEND <number> <text>` 仅手动单段发送，可打印 ASCII 优先 GSM-7，中文用 UCS2，串口输入 UTF-8。可能计费，提交成功不代表送达，失败不自动重发。
  `NV READ` 只读。`NV` 显式写 `rust_ab_test_a/b` 两次并完整回读，重启后用 `NV READ` 比对序号、槽与 CRC32。启动不写 NV 或发短信。
  `NETSTAT` 只读显示 USB、WAN、ETH 的 IPv4、掩码、标志和包数，按驱动统计字节与包，WAN 合计跨 PDP。
  `FW DUMP` 打印全局模式和 16 条规则的解析结果与 448 B 原文。两条命令均校验 BETA0905 指纹，不改规则或 NAT。
  `PROXY <lan_port> <dst_ipv4:port>` 显式转发一条 TCP 连接。仅在 USB `192.168.43.1/24` UP、ETH 未启用且 WAN 在线时监听，
  只接入 `192.168.43.100`，接入、连接、转发时限分别为 30、10、60 s。命令串行等待，保留心跳。详见[实测步骤](docs/net_firewall_abi.md#72-新镜像验收)。
  BETA0905 关闭监听器会清零已接入连接的本地端口。`PROXY` 和 `LISTEN LAN` 保留监听器至子连接收尾。`python tools/test_proxy.py` 在主机离线验证端口、双槽调度和半关闭。
  `45d26b9` 冷启后实测三网卡统计正常，控制字及 16 条规则全零。原生 AT 接口缺少 gate 控制和可靠恢复能力，不用于生产透明过滤。
  网络命令用 CR 或 LF 结束。Rust 侧使用固定 8 个 async 槽、32 条事件环、静态单任务槽和栈上缓冲区。
  当前构建 raw 111,336 B / app.bin 54,083 B / heap 1,194,024 B，静态校验 45/45。
  `1fbd56b` 已真机确认 CELL、NITZ、PWR、同步及异步 HTTPS 和 RNDIS 本地入站。`8b0c1b6` 已确认 4G 共享、PDP 和 LTE 通知、普通 ME 短信事件、GSM-7 与 UCS2 提交、NV 双写回读。详见 [片内能力与验收](docs/qpy_onchip_abi.md)。
* **`apps/periph_demo`** — 强类型 / 异步片上外设、文件系统与低功耗验证（`Peripherals::take` +
  `reborrow`，`ec200a_hal` 的 `periph` feature，零分配、无 `alloc`）：port 3 shell +
  3 s 心跳。**上电只开 REPL 口，不驱动任何外部引脚**，全部测试仅在用户输入命令时执行：
  `GPIO`（`Output` 驱动 GPIO28，`ExtiInput::wait_for_rising/falling_edge` 异步监听 GPIO29）、
  `UART1`（异步 115200 8N1 回环）、`SPI0`（异步 mode0 812.5 kHz，16 字节全双工比对）、
  `I2C [addr]`（异步扫描 `0x08..0x77` 或读指定地址 1 字节，打印 ACK/错误码）、
  `ADC [0|1]`（默认两路，单位 mV）、`RTC`（读日历）、`RTC SET YYYY-MM-DD HH:MM:SS`（写系统时间并回读）、
  `WDT`（软件任务看门狗设 60 s 后立即喂狗并请求停止，每次上电限一次有效初始化尝试）、
  `FS`（写测试文件 → 读回校验 → `write_atomic` 原子替换 → 清理）、`FS_KEEP`/`FS_READ`（跨重启保留）、
  `PM`（`autosleep_enable` + `SleepLock` 创建/释放 + `ql_usb_get_connect_state`）、`PING`、`BOOT`。
  另有 `CRASH`/`CRASH CLR`（回放/清除 `0x07C7F200` 的 fatal 黑匣子）、`CRASH TEST`
  （写入 TEST 记录，供复位保留自检）和 `DBG_MAIN`（切换 OSLO fatal 输出到主 UART/AT 脚67）。
  启动横幅后自动回放上次记录。建议命令以 CR 或 LF 结束，详见 [USB shell](docs/usb_port3.md#32-appsperiph_demo-的-rx-与黑匣子命令)。
  `SPI0_BLK` 和 `I2C_BLK [addr]` 可单独验证同步路径。
  所有异步外设等待均带超时，心跳独立运行。环回需 1 kΩ 短接：脚 1↔2（GPIO28→29）、63↔66
  （UART1 TX/RX）、38↔39（SPI0 MOSI/MISO）；I2C 41/42 需外部 1.8 V 上拉。
  当前构建 raw 46,144 B / app.bin 18,848 B，静态校验 41/41。`5637228` 已真机确认 SPI0 16 B 环回成功、
  I2C 返回 `rc=-308` 且无复位、心跳持续。`b66f56f` 实测 ADC0/1、RTC 读取与自动校时、WDT 初始化/喂狗/停止通过。

## 工具链

* Rust **edition 2024**（workspace `resolver = "3"`；rustc ≥ 1.85，本机 1.97.1），target `armv7r-none-eabi`
* `llvm-objcopy`（LLVM 或 rustlib 自带）、python 3（`capstone` + `lzma`）
* 裸机 target 没有 `libtest`：各 crate 已把 `[lib]`/`[[bin]]` 的 test/bench/doctest target 关掉
  （`test = false` 等），因此 `cargo check --all-targets`、`cargo build --release`、`cargo test`、
  rust-analyzer 都正常；逻辑检查用 `tools/check_image.py`（由 `tools/build.ps1` 调用）。

## 快速开始

```powershell
# 前置：rust target armv7r-none-eabi、llvm-objcopy、python(带 capstone+lzma)、
#       vendor/ 下放好 BETA0001 布局参考包 + BETA0002 源包（`vendor/QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip`、`vendor/QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip`；说明见该目录 `README.md`）
pwsh -File tools/build.ps1 -App bringup        # 或 embassy_demo / os_demo / net_demo / periph_demo
```

产物在 `dist/<App>/`（`bringup` / `embassy_demo` 同名模式）：

| 文件 | 说明 |
|---|---|
| `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_<App>.zip` | **刷机包**（单层布局；布局借 BETA0001，镜像 100% 取 BETA0002） |
| `..._<App>_fbf.bin` | 打补丁后的 BETA0905 FBF（9,534,100 B；仅 APP 窗口 + size/check32 变化） |
| `..._orig_roundtrip.zip` | 纯 BETA0002 回环验证包（底座/布局校验用） |
| `app.bin` / `<App>.raw.bin` / `<App>.elf` | LZMA-alone APP / 平坦镜像（0x07330000 起）/ ELF |
| `check.txt` / `verify.txt` / `verify_orig_roundtrip.txt` | 汇编·ABI 检查 / ZIP 校验 / 回环校验报告 |
| `SHA256SUMS.txt` | 上述产物哈希 |

## 主机预检与离线调试

Windows 10/11 上使用独立的 [ec200a-cli](tools/ec200a-cli/)。主机依赖由 [CLI 的 Cargo.lock](tools/ec200a-cli/Cargo.lock) 单独锁定。`clap` 生成命令帮助，`zip`、`crc32fast`、`sha2` 校验刷机包，`serde` 和 `serde_json` 写 Dump 清单，`serialport`、`windows-sys`、`tempfile` 和 `anyhow` 负责串口、Windows 检查、临时目录和错误上下文。根工作区通过 `workspace.exclude` 隔离主机包，固件继续使用 `armv7r-none-eabi`。

首次在缺少缓存的 Windows 主机上构建时，可先在联网环境运行 `cargo fetch --manifest-path tools/ec200a-cli/Cargo.toml --target host-tuple --locked`。缓存齐备后，从仓库根执行以下离线命令。进入 `tools/ec200a-cli/` 后，该目录的 Cargo 配置会选择主机目标，可直接运行 `cargo build --release --offline --locked`。

```powershell
cargo build --manifest-path tools/ec200a-cli/Cargo.toml --target host-tuple --release --offline --locked
$cli = "./tools/ec200a-cli/target/$(rustc --print host-tuple)/release/ec200a-cli.exe"
& $cli --help
& $cli flash --app net_demo --dry-run
```

**保留 `--dry-run` 才是离线预检。** 它检查三项摘要、构建报告、原厂 ZIP、BLF/FBF、目录探针和引擎副本，清理临时目录后退出。加 `--build` 会先调用 `tools/build.ps1` 和原有固件构建工具。去掉 `--dry-run` 会进入真实全包下载流程。`--app` 仅选择固件包，引导区、FS_U、FS_B、WIFI 和 CALW 都有被改写的风险。Rust 实刷与重枚举仍待验收。

已有原厂 Dump 和配对 ELF 时，可在同一 PowerShell 会话中一键启动 `arm-none-eabi-gdb`。下例使用本机留存样本，其他采集请替换目录和 ELF。`info threads` 列出线程，`thread 184` 和 `bt` 可在本样本回到 `rust_main`。

```powershell
& $cli gdb --ramdump tools/scratch/real_ramdump_20261227 --elf dist/net_demo/net_demo.elf
```

`gdb --crash <日志文件>` 可读黑匣子文本。省略 `--elf` 可单独提供只读 RSP。`ramdump` 是实际接收命令，会访问已进入 `2C7C:6000` 的设备。模拟串口测试无需连接硬件。

五个应用都构建完成后，在仓库根运行主机回归。需要 PATH 中有 `arm-none-eabi-gdb` 和 `arm-none-eabi-readelf`。

```powershell
cargo test --manifest-path tools/ec200a-cli/Cargo.toml --target host-tuple --offline --locked
```

[工具链说明](docs/dev_debug_toolchain.md) 给出离线验收与私有样本测试（§1 开头）、实刷风险（§1.3–1.4）、CFI 展开范围（§3.5）和原厂接收参数（§4.3.4）。保留 [flash.ps1](tools/flash.ps1)、[crash_gdb.py](tools/crash_gdb.py)、[pull_ramdump.py](tools/pull_ramdump.py) 及其依赖和测试作对照，待 Rust CLI 实刷验收后再评估清理。

## 结构

```
crates/ec200a-sys/    OSLO 固定地址 + extern "C" FFI（绝对地址 stub：UART/RTOS/信号量/mutex/queue/flag/
                      SIM/驻网/拨号/lwIP/时钟/复位/cache）+ 动态 resolver（ql_sym_lookup）+ 诊断区 0x07C7F100
crates/ec200a-rt/     只依赖 ec200a-sys（严禁依赖 ec200a-hal）：link.ld（基址 0x07330000，
                      RAM_END 0x07470000，导出 __heap_start/__heap_end）、APP 头 3 指针、entry0/4/8、
                      .bss 清零、版本防呆（0x06B51BBC / 0x06ACB071）、panic_handler、heap_region()、
                      critical-section（CPSR 保存/恢复）、可选 feature `embassy`（raw Executor +
                      __pender 信号量 + 5 ms tick 时间驱动；信号量/时间基/任务睡眠直接调 ec200a-sys）
crates/ec200a-hal/    只依赖 ec200a-sys（feature 默认全关，不拖累 bringup）：
                      port3 — USB port 3（TX 门控 0x06B32F54 + open/write/read）、
                      download — 软进下载（0x07C7F048=0x444B4E4F + cache flush + reset）；
                      os — 零分配 OS 原语（Semaphore / Mutex<T>+Guard / Queue<T: Copy> / Task /
                        block_on（局部 Semaphore + RawWaker）/ systicks；无 alloc/embassy-executor）；
                      net（feature `net`，启用 embedded-io 和 embassy-sync）— 4G 蜂窝管理 + lwIP Socket（零分配）：
                        cellular（Modem/DataCall、SIM/驻网/显式 PDP/IPv4/DNS、身份与信号、运营商/小区/NITZ）、
                        usbnet（UsbNet、WorkType，内部 AT 通道，显式操作）、
                        events（PDP、网络注册、SIM、短信），sms（就绪、SMSC、CPMS、PDU 解码、文本发送与显式删除）、
                        sync（TcpStream/TcpListener/embedded-io Read+Write/UdpSocket/resolve_v4）、
                        async_io（feature `embassy`，启用 embedded-io-async + embassy-time：8 槽 +
                          net_reactor ThreadX 线程 + O_NONBLOCK select；AsyncTcpStream/
                          AsyncTcpListener/embedded-io-async Read+Write/AsyncUdpSocket）、
                        tls（feature `tls` 启用 net，TlsStream，加开 embassy 提供 AsyncTlsStream），
                        全局 lwIP 锁（crate::os::Mutex）+ 20 ms select 分片保证同步/异步共存；
                      periph（feature `periph`，启用 embedded-hal v1.0 + embedded-io）— 片上外设/文件/低功耗：
                        peripherals（Peripherals::take 单例 + Peri<'d,T>/reborrow；30 个 ZST 引脚与
                          UART/SPI/I2C 关联引脚类型约束，禁止同时复用）、
                        gpio（Output/Input/Flex；ExtiInput 静态 WakerSlot 等待边沿；HISR 无参回调
                          只计数+wake，wait 完成/取消自动 disable+unregister）、
                        uart（Uart::new_blocking/new_async + split；Uart1/Uart2；异步 RX 使用
                          ql_uart_register_cb 的 (port,&len) 回调；最后一个半句柄 Drop 才 close）、
                        spi（Spi0→ql port0 / Spi1→ql port2；Blocking/Async SpiBus）、
                        i2c（I2c0 固定 ql port0，需外部 1.8 V 上拉；Blocking/Async I2c）、
                        adc / rtc / wdt（Peripherals 独占令牌，电压、日历和软件任务看门狗）、
                        worker（periph+embassy：单一静态 job + ThreadX 卸载线程，prio 101；
                          空闲只 Semaphore::wait_forever，静态 256 B 分片缓冲，支持取消）、
                        fs（Fs、File、write_atomic、nv 模块的 CRC32 A/B 配置存储）、
                        pm（Pm 服务令牌 + autosleep_enable + RAII SleepLock + USB 状态）
apps/bringup/         bring-up 应用（心跳 + BOOT 检测；无 alloc、无 embassy）
apps/embassy_demo/    embassy 应用（global_allocator + 2 个 async 任务：心跳/命令 shell）
apps/os_demo/         零分配 OS 原语验证（后台 ThreadX 线程 mutex/queue 生产者 + block_on(Timer)；
                      embassy 主线程每秒打印并发统计；PING/STATS/BOOT）
apps/net_demo/        零分配 4G/lwIP 验证（蜂窝诊断、PWR、USBNET、EVENTS、SMS、NV、NETSTAT、FW DUMP、同步/异步 HTTP 和 HTTPS、回环与 LAN 监听，
                      后台 ThreadX 同步 worker + 主线程 embassy 心跳 + async reactor）
apps/periph_demo/     强类型外设、ADC/RTC/WDT、文件与低功耗验证，支持 CRASH 回放与清除
tools/ec200a-cli/     独立 Windows 主机包，flash / ramdump / gdb
tools/                build.ps1 / lzma_alone.py / check_image.py（通用 + 按 --app 专属断言）/
                      pack_zip.py / verify_zip.py / ida/（含 export_oslo_exports.py）/
                      flash.ps1 / flash_plan.py / swdconsole/ / test_flash.ps1
                      crash_gdb.py / oslo_cfi.py / ramdump.py / pull_ramdump.py
                      test_crash_gdb.py / test_ramdump.py / test_pull_ramdump.py
docs/                 memory_map.md / boot_abi.md / usb_port3.md / net_abi.md / eth_pm_abi.md / pinout_periph.md /
                      cellular_abi.md / tls_abi.md / oslo_capabilities.md / qpy_onchip_abi.md / net_firewall_abi.md /
                      dev_debug_toolchain.md / oslo_exports.md / oslo_exports.csv / ql_symbols.csv
vendor/               BETA0001 布局参考包 + BETA0002 源包（gitignore，本地必备）
dist/                 构建产物（gitignore）
```

## 文档

* [开发与调试工具链](docs/dev_debug_toolchain.md) — 命令行刷机与分区擦写边界、JTAG 和 CP14 证据、ThreadX 多线程 GDB 回放、原厂 USB Dump 接收与自动复位留痕。
* [OSLO 能力与封装路线](docs/oslo_capabilities.md) — BETA0905 的 475 项导出、HAL 接入基线、IPv4 转发与防火墙、
  PHY、TLS、外设、内存及升级边界，按证据等级标注已核实的实现和待验证项。

* [`docs/memory_map.md`](docs/memory_map.md) — Flash 分区、RAM 布局（APP 安全上限 0x07470000、heap 区）、
  MPU 属性、保留 RAM、时间基准（`ql_rtos_get_systicks` 5 ms tick；`0xD4014090` ≈3 MHz 计数未采用）
* [`docs/boot_abi.md`](docs/boot_abi.md) — 底座版本、LOGO 解压要求、OSLO `[+0/+4/+8]` 契约、
  软进下载 `0x07C7F048` 与 USB 枚举超时（≈0.9 s）；RTOS 信号量/时间基准/resolver/critical-section/
  embassy 运行时设计（§6）
* [`docs/usb_port3.md`](docs/usb_port3.md) — port 3 初始化、TX 门控、错误码、诊断块
* [`docs/net_abi.md`](docs/net_abi.md) — 4G 驻网/PDP 激活责任 + lwIP 最小闭环：函数清单/精确签名/
  结构体布局（`sockaddr_in`、`ql_data_call_info_s`、`addrinfo`、`fd_set`/`timeval`、`O_NONBLOCK`、
  `lwip_select`）、`ql_nw_wait_register` 与驻网判据（`out[0]`/`out[24]` ∈ {1,5}）、`sim_id` 1..8、
  fd 0..127 与 fd_set 下标、非阻塞 connect 完成判据、监听与接入、reactor 槽锁和取消规则。
* [QuecPython 片内能力与 ABI](docs/qpy_onchip_abi.md) — BETA0905 实际模块注册表、USBNET 与双串口回退、短信、蜂窝事件、电源、NV 和分批验收计划。
* [网络防火墙与流量计数](docs/net_firewall_abi.md) — BETA0905 规则布局、USB 与 WAN 转发路径、NAT、只读命令和 RNDIS 验收方法。
* [蜂窝诊断 ABI](docs/cellular_abi.md) — 标识符容量、CSQ 未知值和 36 B 信号快照的字段证据。
* [TLS 客户端 ABI](docs/tls_abi.md) — 五个对象的跨度、BIO、认证选项、内存归属、示例根证书指纹和连续连接验收。
* [`docs/eth_pm_abi.md`](docs/eth_pm_abi.md) — IDA 核对结论（FS/pm 已接 FFI，见 `ec200a_hal::fs`/`pm`；
  以太网 RMII 仍未接）：OSLO RMII/YT8512H 驱动链路
  （PHY ID 硬门限、YT8512 族扩展寄存器、`PHYAD=0`、RMII pinmux/时钟/3.3 V 域默认、`set_up/down` 异步可重入、
  `autosleep`=PHY sleep 位、4G↔LAN NAT 已内置）、低功耗 pm/autosleep/wakelock 与 USB 拔除→DRX 前提、
  Flash FS_U/FS_B littlefs 文件 API 与 `0x8F0000..0xE70000` 保留区/禁区；**PHY 选型结论：YT8522H 不能直换，
  优先 YT8512H(3.3 V)/YT8512B/SZ18201**
* [`docs/pinout_periph.md`](docs/pinout_periph.md) — 外设引脚与底层编号对照（GPIO/ExtInt、UART、SPI、I2C、ADC、RTC、软件 WDT 已接 FFI，
  见 `ec200a_hal` 的 `periph` feature）：EC200A-CNHA 外设引脚与底层编号对照
  （QuecPython `Pin.GPIO1..47` 经 app 47 项映射表→芯片 GPIO 号→OSLO `ql_gpio_*`/`ql_eint_*`；UART0/1/2、SPI0/1、
  I2C0 端口/物理脚/签名/结构体；RMII、UART0、boot strap 冲突与保留脚；1.8 V 1 kΩ 环回自测接线：
  GPIO28(脚1)→GPIO29(脚2)、UART1 脚63→66、SPI0 脚38→39、I2C 脚41/42+4.7 kΩ 上拉）
* [`docs/oslo_exports.md`](docs/oslo_exports.md) + [`docs/oslo_exports.csv`](docs/oslo_exports.csv) —
  OSLO 导出表（474 静态项 + 1 预置项；439 项哈希核对恢复，35 项未恢复）与可用接口（网络/4G、
  外设、Flash/FS、RTOS、低功耗）及动态 resolver 用法
* [`docs/ql_symbols.csv`](docs/ql_symbols.csv) — `ql_*` 旧符号表（271 项，含 C 签名）
* [`AGENTS.md`](AGENTS.md) — 仓库工作纪律（必读）

## 底座红线

所有地址属 **BETA0002 / BETA0905**：FBF `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin`
= 9,534,100 B；OSLO = `FALCON_CP_MIFI_TX_lzma.bin` = 6,111,232 B；APP 窗口 `0x60000`；
`[0x06BF2F84] = 0x06ACB071`。BETA0001（BETA0606 FBF 9,418,516 B）只作 ZIP 布局模板，
其镜像字节禁止进入本工程；`tools/verify_zip.py` 硬拒绝 9,418,516 B 的 FBF。

## 只读归档

`../ec200a_fw/` 与 `../ec200a-rust/` 是只读逆向归档（原始/解包镜像、IDA 数据库、
分析文档、旧版 pure_app 与打包脚本），保留原样用于溯源；本仓库不依赖它们构建。
