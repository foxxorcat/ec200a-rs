# 更新日志

按 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 整理面向使用者的变化。[核] 标明已核对的源码、离线检查或实板记录，[推] 表示工程建议，[未] 表示仍待验证。

## [Unreleased]

### 新增

- [核] [CLI 输出](docs/tooling/dev_debug_toolchain.md#cli-output)支持 `EC200A_OUTPUT`。`build` 和 `flash --build` 默认汇总审计，`-v` 恢复实时日志。`build`、`flash`、`init`、`new` 支持单文档 JSON，`size` 补齐最大单帧、超阈值函数和静态调用链下界。构建失败按阶段报告并在已确认归属的产物目录保存 `build.log`。
- [核] [`ec200a-cli fota`](docs/tooling/dev_debug_toolchain.md#fota-cli) 支持同底座 QFlash 包检查、本机官方工具差分、清单核验、只读 HTTP 和 A/B 探针 Port3 推送。`doctor` 增加可选差分工具路径检查。`flash` 区分下载器明确报错与退出码为 0 但缺少成功标记的情况。Windows 离线复现两份原样本，模拟推送与回环 HTTP 验证通过。[未] 新 CLI 的实机推送。
- [核] [`os_diag` 和 `pm::boot_reason()`](docs/hal/hal_api.md#runtime-health) 支持当前 ThreadX 任务摘要、系统任务计数、当前线程栈水位、OSLO 共享堆占用及峰值、整机开机或复位原因。未知栈水位保留 `None`。通过主机模拟、既有转储回放与独立 ARM 镜像检查。[核] [旧板实测](docs/abi/oslo_capabilities.md#soak-tls) 20 轮 HTTPS 均通过认证并返回 HTTP 200，工作线程填充峰值 3,556 B。静置约 5 分钟，OSLO 空闲堆较基线少 1,440 B。[未] 差额归属、长期回收和中断延迟。
- [核] [`Pm::power_key_pressed`](docs/hal/hal_api.md#低功耗观测和投票) 在检查底座指纹后读取按键缓存，保留默认长按行为。[`SignalStrength::lte_rssi_dbm`](docs/hal/hal_api.md#modem-services) 从同一份 LTE 样本提取 RSSI，测量字段无效时返回 `None`。
- [核] [FOTA A/B 验收探针](tools/tests/fota_ab_probe/README.md)离线生成两份完整 QFlash 包，比较包成员和 FBF。固件支持版本查询、NV 哨兵、分块暂存和独立确认的提交与复位。另附纯主机 PCM 提示音与 IMA-ADPCM 参考。[核] [旧板实测](docs/abi/fota_abi.md#ab-board)从 A 升级到 B，再次软复位后仍为 B，BETA0905 底座版本、NV 槽 A、代次 1 及测试哨兵均保持一致。
- [核] 实验性 [`ec200a_hal::fota`](docs/hal/hal_api.md#fota) 支持官方包分块暂存、可信摘要回读、旧镜像检查和显式持久化提交。提交与复位独立，每次启动最多调用一次 #104 和一次 #105。未开放厂商 HTTP 下载或裸 NOR 擦写。[核] 本次 5,216 B 差分包满足 8 B 对齐，传输、校验、提交分别用时 16.328、0.515、0.484 s。120 s 验收超时，复位后 208.576 s 才重见 Port3，229.610 s 首次观测到 PONG。[未] UPTE 独立耗时、断电恢复与回滚。
- [核] 实验性 [`ec200a_hal::audio`](docs/hal/hal_api.md#audio) 支持 8/16 kHz 单声道 PCM 整块录放、只读音量与路由查询。`Audio::playback_blocking` 可反复开关，不消耗回调名额。`Audio::playback` 事件按代际隔离，每次启动最多注册 64 次，`embassy` 可异步等待。关闭不保证队列排空。[未] 实板音频质量、外部时钟和关闭时序。
- [核] [`ec200a-cli stacks`](docs/tooling/dev_debug_toolchain.md#stacks) 离线扫描 ThreadX 栈，区分可测水位、零余量风险与未知值。可用配对 ELF 标记应用线程，并与 `size --call-graph` 对照。

### 文档

- [核] [UART0 调试日志与 UART2 归属](docs/abi/uart_debug_abi.md)核对引导期接收、普通日志门控、异常输出与 AT 通道占用。UART0 屏蔽普通日志后仍可能发出异常信息。[推] 预留 TX 12 供高阻监听，避免将调试口接入生产总线。[未] 无 USB 时的输出时序和测流影响。
- [核] [旧板 NV 和 Panic 试验](docs/hal/roadmap_and_gaps.md#soak-nv)完成 300 轮 512 B 写入与回读。破坏 B:300 后重启回退至 A:299，Panic 摘要转存后再经软件 WDT 复位仍逐字节一致。[三种复位路径](docs/abi/eth_pm_abi.md#soak-reset)均读到原码 2 `Reset`。[未] 真实断电恢复。
- [核] [公开 CI](docs/tooling/dev_debug_toolchain.md) 对纯文档分支推送和 PR 只检查链接、锚点和双语 README 预览。代码、ABI 测试数据、标签与手动触发保留双平台检查。
- [核] 补充[全任务遍历的并发限制](docs/abi/oslo_capabilities.md#runtime-diagnostics)、[FDI 余量查询](docs/abi/eth_pm_abi.md#fdi-space)及 [DRX、频段、SIMDET 的共享 AT 路径](docs/abi/oslo_inventory.md#radio-queries)。这些路径未开放为在线诊断 API。
- [核] [475 项 OSLO 导出清单](docs/abi/oslo_inventory.md)区分实际调用、明确拒绝、候选和低优先级项。补充匿名双频音接口的共享状态与无期限等待证据。
- [核] [厂商 FOTA 核查](docs/abi/fota_abi.md) 区分 TRFU 描述项与升级参数区，补充 FDI 本地提交、下载任务生命周期和同底座示例的差分输入对照。[未] 是否只擦写 APP、能否保留其余用户文件。

## [0.1.0]

EC200A-CNHA（ASR1803S，ARMv7-R）的首个公开源码版本，适配 BETA0905，沿用原厂 OSLO 的 ThreadX 和蜂窝栈。非官方独立项目，与 Quectel 和 ASR 无关联。

### 新增

- [核] `no_std`、零 `alloc` 的运行时与 HAL，提供 `#[ec200a_rt::entry]`、Embassy 执行器、`spawn_task!`、类型化引脚、同步和异步外设与网络接口。五个内置示例中仅 `embassy_demo` 演示应用层分配器。
- [核] [主机 CLI](docs/tooling/dev_debug_toolchain.md) 支持独立建项、ARM 构建、镜像与 ZIP 校验、离线预检、串口监控和 GDB 回放。原厂全包下载仅支持 Windows。
- [核] [`cargo ec200a doctor`](docs/tooling/dev_debug_toolchain.md#diagnostics) 离线检查工具链和本地构建材料。`cargo ec200a size` 查看 ELF 静态内存、APP 余量及单函数栈帧下界。两者均支持 `--json`。
- [核] `size --call-graph` 列出线程入口和最深静态调用链。`--entry` 可指定符号或地址。区分普通调用与尾跳，标出间接调用、OSLO、递归环及未解析目标。结果不含底座内部与中断用栈。[未] 实际高水位待测。
- [核] 新增 `Modem::cell_info_into` 和 `netmgr::netstat_into`，小栈任务可复用大快照，保留按值返回的接口。
- [核] `new` 与 `init` 的 [`--template`](docs/tooling/quickstart.md#templates) 支持 `sync`、`embassy` 和 `bringup-eth`。新增 [工业节点集成探针](tools/tests/industrial_node.rs)，通过[独立工程测试](tools/tests/test_industrial.py)组合故障记录、双槽配置、双任务监督、SPI 软件片选、蜂窝恢复、UDP、TLS 和以太网快照。[未] 尚未在目标板联调。
- [核] HAL 提供设备与 SIM 标识的分项结果、短信到达索引、网络时间和 USB 共享查询。`Port3::open` 返回独占控制台，显式请求软下载时消耗该句柄。
- [核] 新增 [`StaticCell<T>`](docs/hal/hal_api.md#一次性静态槽)，支持一次性取得静态工作区。`Console::available` 和 `try_read` 支持轮询，`console::write_all` 可供心跳与命令任务共享发送端。

### 示例与诊断

- [核] 五个内置示例位于 [examples/](examples/)，各自保留独立的 Cargo 包。仓内 `build`、`flash` 和 `size` 统一使用 `--example <name>`。独立工程仍可在项目目录直接运行命令或指定 `--project`。
- [核] 五个内置应用和三套模板统一使用入口宏与安全控制台。四个零分配应用整包禁止 `unsafe`。`embassy_demo` 仅在 [堆初始化](examples/embassy_demo/src/alloc_setup.rs) 中保留一处，两个后台线程示例改用 `spawn_task!`。异常钩子写入前核对三处完整指令与重放字面量。
- [核] 镜像检查新增 S4，跟踪宏生成的启动路径。`size --call-graph` 单列异步主任务的 `poll`，保留间接调用标记。[未] 新镜像尚未在板上复测串口、堆、线程和异常捕获。

### 栈占用

- [核] `net_demo` 和 `periph_demo` 复用输出缓冲，分离大对象与格式化。相比 `4d002f8`，最大单帧分别由 3,576 降至 976 B、由 1,992 降至 888 B。五应用、三套模板与工业探针均通过离线镜像检查，见[九个目标的静态分析](docs/tooling/dev_debug_toolchain.md#diagnostics)和[镜像摘要](docs/hal/hal_api.md#如何验证)。

### 早期开发版迁移

- [核] HAL 和运行时默认提供同步接口，异步工程为两者启用 `embassy` 即可。删除旧清单中的其他 SDK feature，包括 `periph`、`net`、`tls`、`eth`、`cellular-control`、`power-control`、`crash` 和 `panic-record`。需要保留 Rust Panic 摘要时，在入口显式调用 `ec200a_rt::enable_panic_record()`。写入 NV 仍需应用主动转存。控制操作由应用显式授权，见[迁移指南](docs/hal/hal_api.md#选择功能和-trait)。
- [核] UART2 硬件流控改用 `new_with_rts_cts` 或 `new_async_with_rts_cts`，独占 TX、RX、RTS 和 CTS。无流控用 `new_blocking` 或 `new_async`。`PcmPins::reserve` 可预留与 SPI1 共用的四个引脚。

### 开发板验证

以下实测来自首发前的开发板和独立工程。入口迁移后的镜像已完成离线回归，仍待上板复测。

- [核] [EVB 环回](docs/hal/pinout_periph.md#55-汇总接线表)覆盖 GPIO / EXTI、PWM0、SPI0 和 UART1。另测 ADC、RTC、看门狗停喂复位及睡眠投票。
- [核] 已实测 4G 拨号、TCP、[UDP 超长包清理和下一包接收](docs/net/net_abi.md#qiact-cid1)，以及带证书和主机名校验的 TLS 1.2 客户端。
- [核] [独立工程实测](docs/tooling/dev_debug_toolchain.md#accept-demo)覆盖 512 B / 1 KiB 双槽 NV 回读、Panic 摘要跨热复位保留与幂等转存，以及监控自动重连。[未] 未验证断电原子性。

### 硬件限制

- [核] 按[模组物理脚号](docs/hal/pinout_periph.md)接线。普通 GPIO、UART 和 SPI 使用 1.8 V 域。脚 115（USB_BOOT）开机前禁止上拉，脚 119（RMII_RST_N）开机成功前禁止上拉。保留脚 43、47 悬空。EMAC 会改写脚 62 的复用。
- [核] [RMII 驱动](docs/abi/eth_pm_abi.md#rmii-pins)固定 PHYAD 0，YT8512H 路径要求完整 ID `0x00000128`。[推] 首板按 3.3 V 数据域预留调整位，脚 119 固定为 1.8 V。[未] RMII 实际电平与链路、D2 深睡电流、UART2 流控和 SPI1 / PCM 共脚时序均待新板验证。

### 许可与原厂材料

原创代码和文档采用 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE)，第三方材料按各自条款使用。仓库不分发原厂固件或下载工具。通过 `ec200a-cli init`、仓内 `cargo ec200a init` 或[移远产品页](https://www.quectel.com.cn/product/ec200a-series)取得原件，参阅[版本及校验值](vendor/README.md)。原厂 Beta 包限功能验证，禁止用于批量生产。烧录可能丢失数据或损坏设备，请自行确认授权与风险。
