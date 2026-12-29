# ec200a-rs

简体中文 · [English](README_EN.md)

ec200a-rs 是面向 **EC200A-CNHA（ASR1803S，ARMv7-R）** 的 `no_std` Rust 开发套件，适配 **BETA0905** 底座。它提供硬件抽象层（HAL）、运行时和主机命令行工具 `ec200a-cli`。你可以从 `#[ec200a_rt::entry]` 标记的 `main` 开始编写 4G 应用，沿用原厂 OSLO 的 ThreadX 和蜂窝协议栈。

> 本项目为非官方独立开源项目，与移远通信（Quectel）和 ASR 无关联，不分发原厂固件或下载工具。刷机可能导致数据丢失或设备变砖，接线错误可能损坏硬件。请自行确认授权并承担风险。
>
> **0.x 阶段的 API 尚未稳定。** 在 `1.0` 之前，随着新板实测推进，公开 API、Trait 签名和 CLI 参数都可能发生破坏性变更。建议生产工程锁定已验证的提交或版本标签。

[快速开始](#快速开始) · [代码预览](#代码预览) · [内置示例](#内置示例) · [文档索引](#文档索引) · [更新日志](CHANGELOG.md)

## 特性一览

| 能力 | 支持范围与开发板验证情况 |
|---|---|
| Rust 驱动生态 | [同一外设可接入两版驱动](docs/hal/hal_api.md#同一实例接入两版驱动)。`embedded-hal` 1.0 / 0.2 通过 ARM 编译测试，`embedded-io` 和 `embedded-io-async` 0.7 / 0.6 均通过 UART1 环回。 |
| Embassy 异步 | 在 ThreadX 上运行执行器，已验证定时唤醒、跨线程 `block_on` 和异步收发。 |
| GPIO 与总线 | [GPIO/EXTI、PWM0、SPI0、UART1](docs/hal/pinout_periph.md#55-汇总接线表) 通过环回测试。I²C0 提供同步和异步接口，外接从机应答与时序待验证。 |
| 引脚互斥 | UART2 硬件流控独占 TX、RX、RTS 和 CTS。SPI1 与 PCM 共用四脚，由[引脚令牌](docs/hal/hal_api.md#pin-ownership)约束。已通过编译测试，实板握手与 PCM 时序待验。 |
| PCM 音频 | 实验性 [`audio` 接口](docs/hal/hal_api.md#audio)支持单声道 8/16 kHz 整块录放和播放事件。仅完成离线验证，外接编解码器需预留 PCM 与 I²C0。 |
| 采样与电源 | 已测双通道 ADC、RTC 走时、软件看门狗（WDT）停喂复位及电源管理（PM）睡眠投票。深睡电流待测。 |
| 4G 网络 | 已验证驻网、拨号、TCP、UDP 数据报收发与超长包清理，以及带证书和主机名校验的 TLS 1.2 客户端。 |
| 蜂窝与短信 | [`net`](docs/hal/hal_api.md#modem-services) 提供设备与 SIM 标识、网络时间、短信到达通知、单条读发和 USB 网络状态。修改 USB 共享配置须显式调用。 |
| 存储与故障记录 | 双槽 NV 支持 128 B、512 B、1 KiB。已验证[两阶段 Panic 记录](docs/hal/hal_api.md#nv-v2-和显式-panic-转存)，故障时写 RAM，热复位后由应用显式转存到 NV。 |
| RMII 以太网 | [`eth` 模块](docs/hal/hal_api.md#rmii)提供 YT8512H 诊断和显式网卡控制。已通过离线测试，目标板链路待验。 |
| 主机 CLI | 一条命令新建、编译并预检独立工程。可检查工具链和镜像内存，支持串口监控、复位重连和 GDB 回放。全包烧录仅支持 Windows。 |

## 快速开始

Windows x64、Linux 和 macOS 均可开发。准备好 rustup 安装的稳定版 Rust、主机链接器和 64 位 Python 3。确保 `cargo` 和 `python`（Linux、macOS 用 `python3`）在 PATH 中。前两步无需连接模组。

### 1. 新建独立项目

**推荐直接安装 CLI。** 在 SDK 仓库外运行以下命令，选择尚不存在的项目目录。安装版内置模板和打包脚本，工程默认通过 Git 获取 HAL 与运行时。

```text
cargo install --git https://github.com/foxxorcat/ec200a-rs.git --locked ec200a-cli
ec200a-cli init ./my-board --name my-board
cd my-board
```

**如需同时开发 SDK**，改用仓内命令，留在仓库根目录。工程默认通过本地 `path` 引用 HAL 和运行时。

```text
git clone https://github.com/foxxorcat/ec200a-rs.git
cd ec200a-rs
cargo ec200a init ../my-board --name my-board
```

`init` 按需联网准备工具链和[原厂材料](vendor/README.md)，生成工程、编译并预检。Linux 和 macOS 自动跳过 Windows 下载引擎。看到 `BUILD PASS` 和 `DRY RUN PASS` 后，试着修改应用 `src/main.rs` 中的 `EC200A ready`。断网前请先[准备缓存](docs/tooling/quickstart.md#离线准备)。

`init` 和 `new` 都支持 [`--template`](docs/tooling/quickstart.md#templates)。默认 `sync` 对应下方示例。`embassy` 提供异步串口与 ThreadX 工作线程，`bringup-eth` 可检查 YT8512H 并准备 D2 测流。后两种模板目前只完成了离线验证。

生产工程请提交应用的 `Cargo.lock`。可用 `--sdk-rev` 锁定提交，或在标签发布后使用 `--sdk-tag v0.1.0`。已有工程可将两条 `path` 替换为 `git = "https://github.com/foxxorcat/ec200a-rs.git", tag = "v0.1.0"`，见[锁定 SDK 版本](docs/tooling/quickstart.md#pin-sdk)。

### 2. 修改后重新编译并预检

安装版在应用目录直接运行。`build` 生成镜像和[检查报告](docs/tooling/quickstart.md#3-修改后重建)，输出到 `dist/my-board/`。**`--dry-run` 在访问设备前结束。**

```text
ec200a-cli doctor
ec200a-cli build
ec200a-cli flash --dry-run
ec200a-cli size --call-graph --top 5
```

仓内开发时在 SDK 根目录运行 `cargo --offline ec200a flash --project ../my-board --build --dry-run`。[`doctor` 和 `size`](docs/tooling/dev_debug_toolchain.md#diagnostics) 分别检查本地依赖和镜像内存。`size --call-graph` 给出直接调用链的静态栈深下界。有配对的转储与 ELF 时，用 [`stacks`](docs/tooling/dev_debug_toolchain.md#stacks) 对照 ThreadX 各线程的栈高水位。

### 3. 烧录并进入串口监控

> **以下命令会真实擦写整包，可能覆盖引导区、文件系统和校准数据。** 先核对[烧录条件与恢复方案](docs/tooling/dev_debug_toolchain.md#13-一键刷机的实施条件)，备份数据，确保供电稳定，只连接一个目标并关闭其他串口工具。原厂 Beta 包仅限功能验证，禁止批量生产。

下例要求 Windows 10 1809 或更新版本，且板上当前应用能通过 USB REPL 响应 `BOOT`。**`--offline` 只限制 Cargo 联网，不能阻止烧录。**

```text
ec200a-cli flash --ping --monitor
```

上例使用安装版。仓内对应命令为 `cargo --offline ec200a flash --project ../my-board --ping --monitor`。CLI 烧录已预检的包，等待 USB 重新枚举，然后用 `PING` 探测应用，最长等待 30 秒。看到 `PING PASS` 后即可在监控终端输入 `PING` 并回车，模板会回复 `PONG`。按 `Ctrl+C` 退出。探测超时请保留日志并排查启动状态，避免重复烧录。

以后只需查看串口时，运行 `ec200a-cli monitor --timestamps --reconnect`。

## 代码预览

这是[项目模板](tools/ec200a-cli/template/main.rs)的开头。在无参数、永不返回的 `main` 上加 `#[ec200a_rt::entry]` 即可，运行时默认提供这个宏。

```rust
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use ec200a_hal::{console::Console, prelude::*};

// The runtime starts this task only after checking the BETA0905 hand-off.
#[ec200a_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let Ok(mut repl) = Port3::open(p.port3) else {
        loop {
            let _ = Task::sleep_ms(1000);
        }
    };
    let _ = repl.write_all(b"EC200A ready\r\n");
    serve(repl)
}
```

`Port3::open` 检查运行环境并打开 USB 串口，也接受已打开的端口。`serve` 按行处理命令，请保留显式 `BOOT` 分支以便再次进入下载模式。

需要并发时，可用 `spawn_task!` 启动独立的 ThreadX 线程，也可用 `#[embassy_executor::main(...)]` 启动异步执行器。见[入口与线程示例](docs/hal/hal_api.md#入口与线程)。

## 内置示例

`--example` 需要源码仓库。在已初始化的 SDK 根目录运行 `cargo --offline ec200a build --example bringup`，将 `bringup` 换成下表的示例名即可切换构建目标。

| 示例 | 演示内容 |
|---|---|
| [bringup](examples/bringup/src/main.rs) | 最小启动和 USB 串口，每秒打印一行心跳。 |
| [embassy_demo](examples/embassy_demo/src/main.rs) | 用 Embassy 定时器调度异步任务，查看应用堆用量。 |
| [os_demo](examples/os_demo/src/main.rs) | 用 ThreadX 任务、互斥量和队列协作。 |
| [periph_demo](examples/periph_demo/src/main.rs) | 读取 ADC 和 RTC，测试总线环回、文件系统与电源管理。 |
| [net_demo](examples/net_demo/src/main.rs) | 启动后尝试一次 4G 拨号，演示 TCP、HTTPS、短信与网络诊断。 |

串口选 **Quectel USB REPL Port**（port 3，`MI_20`），115200 8N1、无流控。除 `bringup` 外均支持 `PING`。**`BOOT` 会复位进入下载模式**，勿用它测试连通性。详见[示例串口命令与接线要求](docs/tooling/demo_commands.md)。

## 路线图与已知限制

**计划按需支持（TODO）**

- 在目标板验证 YT8512H 的供电、时钟、收发和与 4G 共存时的路由。实测 UART2 流控与 SPI1 环回。核对[音频通路](docs/abi/audio_pcm_abi.md)、PCM 时钟、录放数据和关闭后的迟到事件。
- 按应用需求补充通话事件、SIM 检测和短信存储选择。
- [核] 当前开发版提供[官方差分包工具](docs/tooling/dev_debug_toolchain.md#fota-cli)和 [HAL 本地提交接口](docs/hal/hal_api.md#fota)。[旧板 A → B](docs/abi/fota_abi.md#ab-board) 已验证版本切换和一条 NV 配置保留。[未] 新 CLI 实机推送、仅擦写 APP、完整用户数据保留与断电恢复。

**明确不做（Won't-Do）**

- UART0 留给底座调试，I²C1 引脚已用于射频控制，两者均不作为通用外设开放。RTC 闹钟和硬件版本查询在本版底座上是空实现，HAL 不提供这些接口。
- HAL 不绑定原厂 C HTTP/MQTT 客户端，不提供直接擦写 NOR 的自升级接口。PCG32 序列可复现，不实现 `CryptoRng`，不能用来生成密钥。

[HAL 路线图与能力差距](docs/hal/roadmap_and_gaps.md#qpy-gaps)列出各项依据、引脚冲突和待验证条件。

## 开发与测试

[ec200a-sys](crates/ec200a-sys/) 对接底座 ABI，[ec200a-rt](crates/ec200a-rt/) 提供运行时，[ec200a-hal](crates/ec200a-hal/) 封装外设与网络。三个 crate 均为 `no_std`、零 `alloc`。[入口宏](crates/ec200a-macros/)只在主机编译时运行。[示例](examples/)中只有 `embassy_demo` 安装应用层分配器。主机 CLI 和离线测试位于 [tools/](tools/README.md)。

准备好 Rust 的 `armv7r-none-eabi` 目标和依赖缓存即可运行以下[公开检查](.github/workflows/ci.yml)，无需原厂包或私有 Dump。完整 CLI 回归另加 `-- --include-ignored`，需本地固件、五个示例的构建产物、配对的 Dump 和 ELF，以及 PATH 中的 `arm-none-eabi-gdb` 和 `arm-none-eabi-readelf`。详见 [HAL 接口与测试方法](docs/hal/hal_api.md)和[仓库开发约定](AGENTS.md)。

```text
cargo clippy --workspace --all-targets --offline --locked -- -D warnings
cargo test --manifest-path tools/ec200a-cli/Cargo.toml --target host-tuple --offline --locked
python -B tools/tests/test_hal.py
python -B tools/tests/test_vendor_inputs.py
python -B tools/tests/check_docs.py
```

## 文档索引

[全部文档及查阅顺序](docs/README.md)

| 主题 | 文档 |
|---|---|
| 开发环境与调试 | [主机工具、全包擦写边界、原厂 Dump 和 GDB 回放](docs/tooling/dev_debug_toolchain.md) · [原厂固件、QPYcom、QFlash 与校验值](vendor/README.md) |
| 启动与内存 | [OSLO 交接和运行时](docs/abi/boot_abi.md) · [Flash 与 RAM 布局](docs/abi/memory_map.md) · [USB port 3](docs/abi/usb_port3.md) |
| HAL 开发 | [Trait 对照、错误处理、借用边界与离线回归](docs/hal/hal_api.md) |
| 片内能力与外设 | [片上外设、低功耗、选脚与验收](docs/hal/power_and_onchip_periph.md) · [QuecPython 模块、USB、短信和 NV](docs/abi/qpy_onchip_abi.md) · [引脚与总线](docs/hal/pinout_periph.md) · [RMII、低功耗与文件系统](docs/abi/eth_pm_abi.md) · [音频、PCM 与 UART2](docs/abi/audio_pcm_abi.md) |
| 网络 | [蜂窝信号](docs/net/cellular_abi.md) · [PDP、lwIP 和异步调度](docs/net/net_abi.md) · [TLS](docs/net/tls_abi.md) · [RNDIS、转发与防火墙](docs/net/net_firewall_abi.md) |
| OSLO 接口 | [能力评估](docs/abi/oslo_capabilities.md) · [导出表说明](docs/abi/oslo_exports.md) · [导出 CSV](docs/abi/oslo_exports.csv) · [ql 系列符号表](docs/abi/ql_symbols.csv) |

## 许可与第三方材料

本项目原创代码和文档采用 `MIT OR Apache-2.0`，可任选 [MIT](LICENSE-MIT) 或 [Apache License 2.0](LICENSE-APACHE)。依赖及第三方材料仍适用各自条款。示例的公共根证书来源、MPL-2.0 告知和指纹见[信任根说明](docs/net/tls_abi.md#demo-roots)。

厂商 ZIP、`SWDConsole.exe` 和带原厂镜像的构建产物只保存在本机，不得提交或打入源码发布包。下载链接仅供取得原件，不授予再分发权。原包内的 Beta 声明限功能验证，禁止用于批量生产。

## AI 协作致谢

感谢 **Gemini** 与 **GPT** 在项目架构设计、逆向核验、代码实现和文档审计过程中提供的协同辅助。
