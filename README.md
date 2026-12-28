# ec200a-rs

> **非官方独立开源项目** · [MIT 或 Apache-2.0](#许可与第三方材料)。本项目与 Quectel（移远通信）、ASR 无关联，未经两家公司背书。公开源码版不分发原厂固件或下载工具。刷机可能导致设备变砖、数据丢失，错误接线或电平可能损坏硬件。请自行确认授权、备份和恢复手段并承担风险。

在 **EC200A-CNHA（ASR1803S，ARMv7-R）** 上用 Rust 编写 `no_std` 应用。原厂 OSLO 负责启动、ThreadX、蜂窝协议栈和 lwIP，Rust 接管 APP 入口。仓库提供三个底层 crate、五个可运行的示例，以及 Windows 主机工具 `ec200a-cli`。

**适用底座为 BETA0002 发布包中的 BETA0905。** 地址、结构体和调用约定均按该版本核对。打包需要移远提供的 [BETA0002](https://www.quectel.com.cn/wp-content/uploads/2026/03/QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip) 和 [BETA0001](https://developer.quectel.com/wp-content/uploads/2024/09/QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip)。按[原厂文件名与 SHA-256](vendor/README.md#固件包) 核对后原样放入 `vendor/`。BETA0001 仅提供打包布局，禁止使用其中的 BETA0606 镜像。

[首次构建](#首次构建) · [5 分钟新建独立项目](docs/tooling/quickstart.md) · [选择示例](#选择示例) · [主机工具](#主机工具) · [串口命令](#串口命令) · [开发与验证](#开发与验证) · [HAL 路线图](#hal-路线图) · [文档索引](#文档索引)

## 首次构建

下面的命令在仓库根目录用 **PowerShell 7** 执行。构建和离线预检都不需要连接模组。

| 工具 | 要求 |
|---|---|
| Rust 与 Cargo | 支持 edition 2024 的近期稳定版，实测 1.97.1。固件目标由 [.cargo/config.toml](.cargo/config.toml) 固定为 `armv7r-none-eabi` |
| Python 3 | 需要 `capstone` 和标准库 `lzma`，实测 Python 3.12、Capstone 5.0.7。可用 `-Python <python.exe 路径>` 或 `EC200A_PYTHON` 指定解释器 |
| 二进制工具 | PATH 中提供 `llvm-objcopy` 和 `llvm-nm`，或 `arm-none-eabi-objcopy` 和 `arm-none-eabi-nm`。也可用 `EC200A_OBJCOPY`、`EC200A_NM` 指定完整路径 |

首次准备环境时按需安装目标和 Python 包，并缓存固件依赖。已备齐缓存可跳过这一步。

```powershell
rustup target add armv7r-none-eabi
python -m pip install capstone
python -c "import capstone, lzma"
cargo fetch --locked --target armv7r-none-eabi
```

先构建最小心跳应用。将 `bringup` 换成下表中的应用名即可构建其他示例。

```powershell
pwsh -NoProfile -File tools/build.ps1 -App bringup
```

[构建脚本](tools/build.ps1) 完成编译、压缩、镜像检查、打包和原包回环。检查 `dist/bringup/` 中的 `check.txt`、`verify.txt` 和 `verify_orig_roundtrip.txt`，三份报告都应显示 PASS。主机预检需要这三份报告，请保留默认回环步骤。

| `dist/<App>/` 中的产物 | 用途 |
|---|---|
| `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_<App>.zip` | 该应用的全包下载镜像。`*_orig_roundtrip.zip` 仅用于校验原厂包回环 |
| `<App>.elf` | 保留调试符号，须与运行固件配对。**重新构建同名应用会清空该输出目录**，调试前请另存 ELF |
| `<App>.raw.bin`、`app.bin`、`*_<App>_fbf.bin` | 平坦镜像、LZMA 压缩后的 APP、更新 APP 窗口及校验字段的 FBF |
| `SHA256SUMS.txt` | raw、APP、ZIP、FBF 和回环包的摘要。ELF 需单独用 `Get-FileHash` 核对 |

要在自己的仓库开发，按[5 分钟新建独立项目](docs/tooling/quickstart.md)用 `ec200a-cli new` 生成带独立锁文件的零分配工程。用 `ec200a-cli flash --project . --build --dry-run` 完成离线构建、打包和预检。SDK 自动导出链接脚本，打包复用 SDK 本地的两份原厂 ZIP。

## 选择示例

| `-App` | 适合验证 | 上电行为与第一条检查 |
|---|---|---|
| [bringup](apps/bringup/src/main.rs) | 最小启动、USB port 3 | 每秒输出 `pure rust alive #…`。仅轮询，不支持 `PING` |
| [embassy_demo](apps/embassy_demo/src/main.rs) | Embassy 定时器和应用层堆 | 每秒输出心跳与堆统计，`MEM` 查询堆范围及用量 |
| [os_demo](apps/os_demo/src/main.rs) | ThreadX 任务、互斥量、队列及跨线程 `block_on` | `STATS` 查看累加值、接收数与后台执行次数 |
| [periph_demo](apps/periph_demo/src/main.rs) | 外设、文件系统、低功耗与崩溃记录 | 启动时回放记录，每 3 秒输出心跳，不主动驱动外部引脚。可先试 `RTC`、`ADC` |
| [net_demo](apps/net_demo/src/main.rs) | 4G、TCP、HTTPS、短信与网络管理 | 等待驻网后尝试一次 IPv4 PDP 激活，随后启动命令行。先看 `net alive`，再用 `STATUS` 检查 `reg` 和 `online` |

## 主机工具

[ec200a-cli](tools/ec200a-cli/) 是独立的 Windows Cargo 包，拥有自己的锁文件。根工作区通过 `workspace.exclude` 隔离主机依赖。若将仓库放在另一个 Cargo workspace 内，外层配置可能干扰独立 CLI 构建。以下示例沿用刚构建的 `bringup`，只做预检。预检也需要下载引擎。请从 [QPYcom 4.2.0](vendor/README.md#主机工具) 取得 `SWDConsole.exe`，放在 `tools/swdconsole/`，并核对[版本与 SHA-256](docs/tooling/dev_debug_toolchain.md) §1.1。

```powershell
# 仅首次缺少主机依赖缓存时需要联网执行下一行
cargo fetch --manifest-path tools/ec200a-cli/Cargo.toml --target host-tuple --locked
cargo build --manifest-path tools/ec200a-cli/Cargo.toml --target host-tuple --release --offline --locked
$cli = "./tools/ec200a-cli/target/$(rustc --print host-tuple)/release/ec200a-cli.exe"
& $cli flash --app bringup --dry-run
```

看到 `DRY RUN PASS app=bringup` 表示镜像、布局、目录可写性和引擎副本通过检查。`--dry-run` 不枚举 USB、不开串口、不启动下载器。

> **全包下载有擦写风险。** 去掉 `--dry-run` 将启动真实下载流程，`--app` 仅选择固件包。引导区、FS_U、FS_B、WIFI 和 CALW 都可能被改写。先阅读[刷机条件与实测](docs/tooling/dev_debug_toolchain.md) §1.3–1.4，确认备份、独立恢复途径、供电和唯一目标设备。`--probe-console` 也会启动真实引擎。

- **下载**使用本地准备的 SWDConsole 和 Windows ConPTY（Windows 10 1809 起或 Windows 11）。`--repl-port COMx` 指定 REPL 口，`--ping` 在重枚举后最多探测 30 秒，`bringup` 不支持。存活探测失败时先看串口日志，不要自动重刷。
- **监控**用 `& $cli monitor --timestamps --reconnect` 自动选择唯一 REPL。可加 `--port COM19 --baud 115200` 指定端口和速率，`--log <路径>` 追加接收日志。回车发送一行，Ctrl+C 退出。真实下载可加 `--monitor` 在成功后直接接管串口。
- **接收**用 `ramdump` 等待已进入原厂 Dump 模式的 `2C7C:6000` 设备。它会发送协议控制字节，不负责触发断言。实机准备与恢复流程见[工具链 §4.3.4](docs/tooling/dev_debug_toolchain.md)。
- **回放**用 `gdb` 读取私有 Dump 或黑匣子文本。提供配对 ELF 后自动启动 PATH 中的 `arm-none-eabi-gdb`，无需连接模组。将下面的目录和 ELF 换成自己的配对文件。

```powershell
& $cli gdb --ramdump tools/scratch/capture --elf dist/net_demo/net_demo.elf
& $cli gdb --crash tools/scratch/crash.log --elf dist/periph_demo/periph_demo.elf
```

在 GDB 中用 `info threads` 选择任务，执行 `thread N`、`bt`、`info registers`，最后 `detach`。线程号随快照变化。原始内存和串口日志可能包含凭据及设备标识，仅保存在本机忽略目录 `tools/scratch/`。

## 串口命令

连接正常模式 `2C7C:6005` 的 **Quectel USB REPL Port**（port 3 / `MI_20`），选择 115200、8N1、无流控，命令以 CR 或 LF 结束。COM 号以本机枚举为准，请勿将 REPL 命令发往 AT 口。

除 `bringup` 外均支持 `PING`，通常返回 `PONG`，`periph_demo` 返回 `PING: PONG`。所有示例都能通过 `BOOT` 复位进入下载模式，`bringup` 在接收缓冲区中匹配到该子串就会触发。日常连通性测试只看心跳或使用 `PING`。

### net_demo

等待 `net: shell ready` 后再发命令。弱网或无 SIM 卡时，启动阶段可能长于主机的 PING 探测窗口。拨号失败后不会自动重拨。

| 用途 | 命令 | 注意事项 |
|---|---|---|
| 蜂窝诊断 | `STATUS`、`CELL`、`NITZ`、`PWR`、`EVENTS`、`INFO` | `INFO` 输出完整 IMEI、ICCID、IMSI，分享日志前请脱敏 |
| 网络观测 | `USBNET`、`NETSTAT`、`FW DUMP` | 仅读取模式、接口统计和规则。`status=0` 描述 CID/PDP 绑定，不能据此判断 RNDIS 断开 |
| DNS 与 HTTP | `DNS [host]`、`SYNC [host]`、`ASYNC [host]` | 默认访问 `example.com`，会产生网络流量 |
| HTTPS | `HTTPS [host]`、`HTTPS_ASYNC [host]` | TLS 1.2，默认验证证书和主机名。`HTTPS_INSECURE` 仅限手动排障，不自动降级 |
| 监听与转发 | `LISTEN`、`LISTEN LAN [port]`、`PROXY <lan_port> <dst_ipv4:port>` | `LISTEN` 走回环。LAN 默认在 `0.0.0.0:18101` 等待 30 秒，可能对 WAN 可见。代理只接入 `192.168.43.100` 的一条 TCP 连接，见[测试条件](docs/net/net_firewall_abi.md) |
| 短信 | `SMS`、`SMS WATCH`、`SMS WATCH OFF`、`SMS READ <index> [PDU]`、`SMS SEND <number> <text>` | 保留到达事件原始索引，读取可能置已读。发送可能计费，提交成功不代表送达 |
| 配置存储 | `NV READ`、`NV` | 前者只读，后者会写两次 APP 测试槽并校验，重启后可读回序号和 CRC |

`DIAL` 会重建数据会话。`USBNET MODE 1`（ECM）和 `USBNET MODE 3`（RNDIS）会写 NV，需重启生效。`USBNET OPEN` / `USBNET CLOSE` 操作 CID 1，也可能清除自动拨号配置。变更前先阅读[USB 防失联与回退清单](docs/abi/qpy_onchip_abi.md#72-usb-防失联与回退清单)。

### periph_demo

| 用途 | 命令 | 注意事项 |
|---|---|---|
| 只读状态 | `PING`、`STATUS`、`PM` | `STATUS` 显示系统 tick 及开关机原因码。`PM` 核对 BETA0905 指纹后显示总开关、节点数、USB busy、阻睡位、系统许可和浅睡/D2 返回计数 |
| 电压 | `ADC`、`ADC 0`、`ADC 1` | 默认两路。每路单次及另 10 次的平均、最小和最大耗时。ADC0 脚 45、ADC1 脚 44，输入 0…VBAT_BB。未供电时禁止外部输入 |
| 日历与随机序列 | `RTC`、`RNG` | 首次 `RTC` 建基线，至少 10 秒后再查，读取 #111 起止计数、差值和 5 ms 系统 tick 差。拒绝校时。`RNG` 用固定种子输出四个 PCG32 样本 |
| 三线环回 | `LOOP GPIO`、`LOOP PWM`、`LOOP UART`、`LOOP SPI` | 断电按[模组侧接线表](docs/hal/pinout_periph.md#55-汇总接线表)各串 1 kΩ。前两项共用脚 1 → 2，另两项用 63 → 66、38 → 39。每条完整行执行一次 |
| 睡眠投票 | `PM VOTE` | 保持 USB 连接。仅在 USB_BUSY 有效、禁睡且无票时测试，恢复禁睡后核对五帧快照 |
| 软件看门狗 | `WDT` 或 `WDT STALL` | 二选一，每次启动限一次。前者立即喂并停。后者需收到提示后 30 秒内用下一行 `WDT STALL CONFIRM` 确认，**会故意停止喂狗并等待复位**。见[验收判据](docs/hal/power_and_onchip_periph.md#73-单独安排的有副作用试验) |
| 外设 | `GPIO`、`UART1`、`SPI0`、`I2C [addr]` | 先核对 [1.8 V 引脚、回环接线和上拉](docs/hal/pinout_periph.md)。同步对照使用 `SPI0_BLK`、`I2C_BLK [addr]` |
| 文件 | `FS`、`FS_KEEP`、`FS_READ` | `FS` 写入、替换并清理测试文件。用 `FS_KEEP` 留存，重启后用 `FS_READ` 核对 |
| 崩溃记录 | `CRASH`、`CRASH CLR`、`CRASH TEST`、`DBG_MAIN` | 分别回放、清除、写测试记录和切换诊断输出。详见 [port 3 与黑匣子](docs/abi/usb_port3.md) |

## 开发与验证

| 组件 | 职责 |
|---|---|
| [ec200a-sys](crates/ec200a-sys/) | BETA0905 固定地址、C ABI 和动态符号解析 |
| [ec200a-rt](crates/ec200a-rt/) | 启动、链接布局、版本检查、临界区和堆边界。`embassy` 提供 ThreadX 上的执行器与时间驱动，`crash` 启用轻量崩溃记录 |
| [ec200a-hal](crates/ec200a-hal/) | 默认提供 port 3、下载和 OS 原语。`periph` 启用外设、文件和电源管理，`net` 启用蜂窝与 lwIP，`tls` 启用 TLS 客户端，叠加 `embassy` 可用异步接口 |

[HAL 接口与迁移说明](docs/hal/hal_api.md) 列出各类型的 Trait、错误和生命周期。`periph` 可直接接入 `embedded-hal` 1.0 的 GPIO、`DelayNs`、`SpiBus<u8>` 和 7 位 `I2c` 驱动。UART、USB `Port3` 与 TCP 使用 `embedded-io` 0.7，叠加 `embassy` 可用异步接口。应用可用 [`ec200a_hal::prelude::*`](crates/ec200a-hal/src/prelude.rs) 导入常用类型和同步 Trait，示例见 [泛型驱动约束](tools/hal_contracts.rs)。

- [电源与片上外设](docs/hal/hal_api.md#电源与片上外设)中，`periph` 提供只读 `PmSnapshot`、串行化 `SleepLockGuard`、双时基 ADC、32,768 Hz `rtc::Instant` 和 16 槽软件狗监督器。`pwm` 限脚 1 和 4，脚 6 留给网络灯。仅 `periph_demo` 启用此 feature，仅 `LOOP PWM` 驱动 PWM0。
- [兼容旧版驱动](docs/hal/hal_api.md#同一实例接入两版驱动)时，`eh02` 增加 0.2 GPIO、延时和阻塞 SPI / I²C，`eio06` 给已启用的串口和 TCP 增加同步或异步 0.6 接口。新旧版本可使用同一实例。不提供 `nb` 串口读写或 SPI `FullDuplex`。
- [`rng`](docs/hal/hal_api.md#rng-与熵源) 提供显式播种的 PCG32 和 `rand_core` 0.10。`rand-core-06` 和 `rand-core-09` 可同时启用。**仅用于退避、抖动和测试**。未证实硬件熵源，不实现 `CryptoRng`。

同步和异步 `accept(&mut self)` 返回的流独占借用监听器。**先关闭子连接，再接入下一条或关闭监听器**。编译器会拒绝提前释放父监听器，避免 BETA0905 清零子连接的本地端口。用法见 [LAN 监听](apps/net_demo/src/lan.rs) 与 [TCP 转发](apps/net_demo/src/proxy.rs)。

三个底层 crate 均不依赖 Rust `alloc`，只有 `embassy_demo` 安装应用层分配器。OSLO 自行管理 lwIP 和 mbedTLS 的内存。APP 装载地址为 `0x07330000`，RAM 上限为 `0x07470000`。修改底层实现前阅读 [AGENTS.md](AGENTS.md)，特别注意 IRQ1 检查和临界区外唤醒规则。

裸机目标没有 `libtest`。`tools/test_hal.py` 编译 ARM 多版本泛型约束和误用反例，并在主机运行 RNG、外设、TCP 和代理测试。固件还需检查五个应用的构建报告。主机 CLI 集成测试需要五套 `dist/` 产物以及 PATH 中的 `arm-none-eabi-gdb` 和 `arm-none-eabi-readelf`。常规测试不需要连接硬件。独立项目集成测试还需要首次构建所列工具，会在仓库外建临时工程并自动清理。构建示例与 GDB 回放请分开运行，避免同时改写已打开的 ELF。

```powershell
cargo check --workspace --offline --locked
cargo test --manifest-path tools/ec200a-cli/Cargo.toml --target host-tuple --offline --locked
python -B tools/test_hal.py
```

## HAL 路线图

[QuecPython 与 HAL 差距详表](docs/hal/roadmap_and_gaps.md#qpy-gaps)逐项列出 APP 绑定、OSLO 导出和引脚冲突。[核] 表示有源码或 ABI 证据，[推] 表示封装决策，[未] 表示尚待核验。仅有导出不保证当前板可用。

| TODO · 按需补齐 | Won't-Do · 本版明确排除 |
|---|---|
| [核] `ethernet.YT8512H` 有 13 项导出。Audio/PCM 的 #311…317 仅见于 OSLO。[未] 目标板的 PHY 电平与外部 PCM 路由 | [推] 不盲调 #430 探测 PHY，不让 SPI2 抢 RMII，也不开放调试 UART0 和 CNHA 的 I²C1（GRFC） |
| [核] UART2 已有流控开关，待补 RTS/CTS 独占。SPI1 已实现，[未] 脚 24…27 与 PCM 互斥条件下的实板验收 | [推] 不并用 SPI1 与 PCM，不抢网络灯 PWM2，不封装 RTC 闹钟、#140 硬件版本和 #192/193 网络信息空桩 |
| [核] 短信读发、ICCID/IMSI 已有。[推] 按需补短信存储选择、通话事件、SIM 检测和电话簿 | [推] 不封装通话录音桩、不自动解锁 SIM。原厂 C HTTP/MQTT 缺完整命名导出，协议由应用层处理 |
| [核] 厂商 FOTA 有更新路径。[未] 授权包适用范围、单 APP 安装与断电回滚 | [推] 不开放裸 NOR 自刷，不把 QPY 冻结库当作底座接口，不给可重复的 PCG32 标记 `CryptoRng` |

## 文档索引

[全部文档及查阅顺序](docs/README.md)

| 主题 | 文档 |
|---|---|
| 开发环境与调试 | [主机工具、全包擦写边界、原厂 Dump 和 GDB 回放](docs/tooling/dev_debug_toolchain.md) · [原厂固件、QPYcom、QFlash 与校验值](vendor/README.md) |
| 启动与内存 | [OSLO 交接和运行时](docs/abi/boot_abi.md) · [Flash 与 RAM 布局](docs/abi/memory_map.md) · [USB port 3](docs/abi/usb_port3.md) |
| HAL 开发 | [Trait 对照、错误处理、借用边界与离线回归](docs/hal/hal_api.md) |
| 片内能力与外设 | [片上外设、低功耗、选脚与验收](docs/hal/power_and_onchip_periph.md) · [QuecPython 模块、USB、短信和 NV](docs/abi/qpy_onchip_abi.md) · [引脚与总线](docs/hal/pinout_periph.md) · [RMII、低功耗与文件系统](docs/abi/eth_pm_abi.md) |
| 网络 | [蜂窝信号](docs/net/cellular_abi.md) · [PDP、lwIP 和异步调度](docs/net/net_abi.md) · [TLS](docs/net/tls_abi.md) · [RNDIS、转发与防火墙](docs/net/net_firewall_abi.md) |
| OSLO 接口 | [能力评估](docs/abi/oslo_capabilities.md) · [导出表说明](docs/abi/oslo_exports.md) · [导出 CSV](docs/abi/oslo_exports.csv) · [ql 系列符号表](docs/abi/ql_symbols.csv) |

## 许可与第三方材料

本项目原创代码和文档采用 `MIT OR Apache-2.0`，可任选 [MIT](LICENSE-MIT) 或 [Apache License 2.0](LICENSE-APACHE)。依赖及第三方材料仍适用各自条款。示例的公共根证书来源、MPL-2.0 告知和指纹见[信任根说明](docs/net/tls_abi.md#demo-roots)。

公开发布前须排除私有开发副本中的两份原厂 ZIP、`SWDConsole.exe`、带原厂镜像的构建产物及包含它们的历史。下载链接仅供取得原件，不授予再分发权。原包内的 Beta 声明限功能验证，禁止用于批量生产。

## AI 协作致谢

感谢 **Gemini** 与 **GPT** 在项目架构设计、逆向核验、代码实现和文档审计过程中提供的协同辅助。
