# BETA0905 工业物联网 HAL 能力与缺口

适用范围为 EC200A-CNHA、BETA0002 包的 BETA0905 底座、[ec200a-hal](../../crates/ec200a-hal/src/lib.rs)。[核] 指可复查的指令、源码、手册或既有样本，注明证据来源。[推] 指工程判断、拟议接口和验收设计。[未] 指尚无证据支持的能力。在线结果限于注明的实板、配置和测试窗口。

**[核] P0 至 P3 已完成离线实现与回归。** P2 的整机控制和受限蜂窝恢复都需显式调用，由应用授权。P3 包括同步和异步软件片选、512 B / 1 KiB 双槽记录，以及运行时可选的两阶段 Panic 摘要。[核] 2026-12-28，[外部工程 `accept-demo`](../tooling/dev_debug_toolchain.md#accept-demo) 在 BETA0905 EVB 验证了只读诊断、CID 1 激活后的同步 UDP、两档 NV v2 和一次 Panic 热复位转存。[核] 旧板另测了[双线程诊断与一次 #92 复位](../abi/oslo_capabilities.md#health-board)和[阻塞播放反复开关](../abi/audio_pcm_abi.md#blocking-board)。[未] P2 受控停拨、恢复、射频及关机和 P3 软件片选时序仍待单独验收。

[核] HAL 已将示例里的身份分项查询、短信通知索引、编码选择、NITZ 文本检查和 USB 共享查询整理成 [`net` 接口](hal_api.md#modem-services)。修改 USB 共享需显式调用控制方法。P4 提供 [UART2 流控和 SPI1 / PCM 共脚约束](hal_api.md#pin-ownership)与[实验性整块录放](hal_api.md#audio)，新板可从 [`bringup-eth` 模板](../tooling/quickstart.md#bringup-eth)开始。[未] 模板的 MDIO、全局路由、持久配置和拔 USB 后 D2 电流须分项验收。

| 分类 | [推] 范围与交付条件 |
|---|---|
| ① 近期封装 | 已实现 [APN 读取](#cellular)、[UDP 包边界](#udp)、[小区视图](#服务小区与邻区)、[只读 sys](#sys)。已提供[受控 PDP](../net/cellular_abi.md#recovery)、[软件 CS](#spi-device)、[分档 NV 和下次启动转存的崩溃摘要](#nv-扩容与跨复位记录)。射频与整机控制单独授权 |
| ② 随板选配 | [UART 和备用总线](#board)先验证端口归属。[RMII](#rmii-和-phy) 已提供可选诊断与控制，待新板验收。[PCM](#audio-与-pcm) 已有录放和事件隔离，待验路由与时钟。UART0 和 I²C1 留作板型约束 |
| ③ 不提供安全封装 | [裸 NOR 自更新](#fota)、[原厂 C HTTP/MQTT、空桩和非真熵 CryptoRng](#其余红线)、故障现场直接写文件、隐藏的持久写和自动切射频 |

[核] [475 项 OSLO 清单](../abi/oslo_inventory.md)按原始编号区分 185 项 HAL/RT 调用、123 项明确拒绝、46 项高价值候选和 121 项低优先级或平台无关能力。只在 sys 声明的 11 项归入后三类。[推] 优先复用现有缓存与调用方缓冲。新增入口须先排除无界等待、共享回调失控及隐式持久写。

[QuecPython 与 HAL 差距表](#qpy-gaps)区分待封装、仅待实测和明确排除的能力。[分阶段验收清单](#分阶段验收清单)列出各项主机测试与最小实板验证。

## 核对口径

- [核] 将原包 `FALCON_CP_MIFI_TX_lzma.bin`（6,111,232 B，SHA-256 `06e5d5963ae19e43ee8b9da9cfe9ef394b138f0f76f83a00868477d0e40b82bc`）六流离线解压，与 IDA 输入 p0…p5 逐段比对相同。按序拼接 SHA-256 为 `fa51c4e6b3f143699481728a433ca448701cc6d52a69dd252b8570f9ea66b8c2`。只读查看已有 IDA 工作副本，用 Thumb 原始指令复核参数寄存器、栈、跳板和返回值。下文 `#n` 指 [OSLO CSV](../abi/oslo_exports.csv) 的 idx，代码地址取偶地址，函数指针保留 Thumb 位。
- [核] `0x06BF4898` 起 474 对小端 `(hash,fn)`，`0x06BF5768` 另有一对。`u16[0x06BF41B4]` 从文件的 0 变为运行态 1。按[查表规则](../abi/oslo_exports.md)复算 439 个已知名全部匹配，余 36 个未命名。[QPY CSV](../abi/ql_symbols.csv) 的 idx 是 APP 懒绑定序号，其 `oslo_addr` 为奇地址。逐名、逐指针对上 271/271。小表未引用的导出也可有真实实现，如 PCM。
- [核] 样本 A、B 依次为已有 `real_ramdump_20261227`、`rust_ramdump_20261227`。DDR 基址 `0x06000000`，33,554,428 B，DTCM 基址 `0xB0020000`，32,768 B。对运行期已排序的表按**含重复次数**的二元组核对，各 475/475 相同，逐个入口前 32 B 也各 475/475 相同。p0、p1、p2、p4 全段相同。p3 每份各有 36 B 差异，位于 `0x06985DC9..0x06986ADE` 内。p5 的低地址复制源前 `0xD6BC` B 相同，表和可写状态另核。[未] 入口吻合不能证明路径已运行、外设引出或未来版本兼容。
- [推] RAM 地址只用于复核证据。产品走已核实的版本和导出，拒绝未知底座。遵守 `no_std`、APP 零 `alloc` 和 [IRQ1](../../AGENTS.md) 约束，可能调度的 FFI 仅在开中断的普通任务调用。短临界区只搬移本地状态。OSLO 堆、线程栈、网络缓冲仍要单独计量。已实现的接口以 [HAL 指南](hal_api.md) 为准，其余拟议接口仍为草案。默认提供同步 API，异步仅需 `embassy`。

<a id="qpy-gaps"></a>

## QuecPython 与 HAL 差距表

[核] 下表对照 [QuecPython 原生注册表](../abi/qpy_onchip_abi.md#12-原生方法总表)、[冻结模块](../abi/qpy_onchip_abi.md#14-冻结库和字节码体)、[APP 懒绑定](../abi/ql_symbols.csv)和 [OSLO 导出](../abi/oslo_exports.csv)。`Qn` 表示 APP 的 `idx`，`#n` 表示 OSLO 的 `idx`。成组列出的编号按符号名和函数指针核对，组内顺序可能不同。替换 APP 后不能调用原来的 Python 方法地址。**仅 OSLO** 表示有命名导出，在这份 APP 懒绑定表中找不到同名项。仅凭导出名不能认定参数布局、硬件路由或产品可用性。

[推] 左栏按需求选做，写明已有接口和剩余工作。右栏列出本版 HAL 拒绝提供的接口或用法。两栏独立阅读。封装取舍均为 [推]，每项另标 [核] 依据和 [未] 边界。脚号均为 EC200A-CNHA 模组脚号。

| TODO · BETA0905 已提供的能力与剩余工作 | Won't-Do · 明确不封装的接口或用法 |
|---|---|
| **RMII 以太网**　[核] `ethernet.YT8512H` 的 Q258…270 对应 #430…442。[`eth`](hal_api.md#rmii) 已接入诊断和部分控制。PHYAD 固定 0，脚 75 时钟输入、119 复位、120 中断。[推] 另留脚 62，先核对完整 ID 和[底座就绪状态](#rmii-和-phy)。[未] 目标板电平和链路。 | **盲调注册或占用 SPI2**　[核] `InitTask` 受 6 B 配置门控，#430 在判空前访问 PHY，配置可写 NV。SPI2 对应 ql port 1，pad 4…7 与 EMAC 重叠。不靠注册试探，不把后级 `0x118/0x11A` 当作首级可用 ID。 |
| **Audio / PCM**　[核] [实验性 HAL](hal_api.md#audio) 提供 8/16 kHz 单声道整块录放、音量和通路只读查询，以及[按代际隔离的播放事件](#audio-与-pcm)。[未] 实板音频质量、外部时钟和停流时间。 | **PCM 与 SPI1 同占四脚**　[核] 24 DIN/MISO、25 DOUT/MOSI、26 SYNC/CS、27 CLK/CLK 共用。不能靠释放 Rust 借用推定已恢复复用，也不能把 PCM 导出当作原厂通话录音可用的证明。 |
| **UART2 硬件流控**　[核] #42…48，[同步和异步构造](../../crates/ec200a-hal/src/uart.rs)独占 TX 67、RX 68、RTS 65、CTS 64，已开返回 −2 时拒绝接管。[未] AT 释放和背压时序。 | **UART0 通用串口**　[核] [调试口](../abi/uart_debug_abi.md) RX 11、TX 12，打开 port 0 只能屏蔽部分日志，异常路径仍可写 TX。不分配通用令牌。UART2 的 DTR 66 也不能与 UART1 RX 同用。 |
| **外接 WLAN**　[核] `network.ASR5803W` 和 #448…471 覆盖外接驱动与 AP 配置。先核对[脚 118、127、129…136](pinout_periph.md#41-按功能分组的模块脚)及 GPIO22/6/7 占用。[未] 实装器件、供电和唤醒时序。 | **片内 Wi-Fi 扫描**　[核] [本机注册表和冻结名](../abi/qpy_onchip_abi.md#11-重点存在性与官网差异)未见 `wifiScan`。外接 WLAN 不作为片内扫描接口。#454 指向 AP 密码查询，不提供通用凭据转储。 |
| **SPI1 仅待验收**　[核] Q200…203 对应 #292…295，已有 [`Spi1` 和 `PcmPins`](../../crates/ec200a-hal/src/peripherals.rs)，ql port **2**，SSP1，双向借用冲突编译反例已通过。[未] 目标板 25↔24 环回、26/27 片选与时钟时序，须先排除 PCM 占用。 | **CNHA 的 I²C1**　[核] #296…300 覆盖底层 I²C 族，第二控制器存在，CNHA 143/144 为 GRFC2/1。拒绝创建 I²C1 或探测射频引脚。[I²C0](#board) 用 41/42 和外部 1.8 V 上拉。 |
| **可移除存储**　[核] `uos.VfsSd`、`VfsEmmc` 已注册，#63…81 有 FAT 文件、目录、容量及设备选择导出。现有 [`fs`](../../crates/ec200a-hal/src/fs.rs) 访问 FDI。#81 会改全局设备选择并可重配控制器，不能用于探测卡在位。先核 SD 的 23、28…34 脚，23 与 GPIO47 共用。[未] 对应卷、挂载契约及热拔时序。 | **非真熵 `CryptoRng`**　[核] 原 APP 注册了 `urandom`。HAL 的 [`rng`](hal_api.md#rng-与熵源) 使用显式种子的 PCG32，可重复。[未] 硬件真熵来源。[推] 不实现 `CryptoRng`，不用于密钥或认证挑战。 |
| **短信配置**　[核] [`net::sms`](../../crates/ec200a-hal/src/net/sms.rs) 已有就绪、SMSC/CPMS 查询、索引读删、PDU 解码和文本发送。`sms_arrival()` 保留两类原始通知，`me_index()` 仅给出普通 ME 的候选索引。待评估 #222（Q176）的读删、写发、接收三组存储选择及恢复。#221（Q175）改中心号码时可能切字符集。[未] VoLTE 索引与异常恢复。 | **原始 PDU 直发和伪索引**　[核] [两种 QPY 发送方法](../abi/qpy_onchip_abi.md#32-发送路径布局与读删边界)最终都调 #218。#228 直接取字符串长度，[未] TPDU 长度语义。#227 取第三组已用数，不能充当最新短信索引。不自动重发或批量删除。 |
| **语音与 CSD**　[核] QPY 注册 `voiceCall`、`csd`。OSLO 提供 #171…174、#176…180 及静音 #321，#176 仅 OSLO。CSD 有 #202…212、#214。先核通话事件 #178 与释放顺序。[未] 卡、运营商承载、VoLTE、音频路由及实际通话。 | **五项通话录音桩**　[核] `setAutoRecord`、`startRecord`、`stopRecord`、`startRecordStream`、`readRecordStream` 均走 [`NOT SUPPORT`](../abi/qpy_onchip_abi.md#11-重点存在性与官网差异)。不开放录音或用静音控制代替。 |
| **SIM 进阶**　[核] [`Modem`](../../crates/ec200a-hal/src/net/cellular.rs) 已有 IMSI #148、ICCID #149、卡状态 #156，事件层已接 #161。插拔事件不启用 DET。#156 的 0 也可能源于底座未填输出。[DET 查询 #160](../abi/oslo_inventory.md#射频邻区sim-与-cfun) 失败时可能只更新首项。#160、频段 #182、DRX #194 都走[共享 AT 管道 #119](../abi/oslo_inventory.md#radio-queries)，清空队列的循环没有次数上限，三项均不开放。[未] 整体等待上界、脚 13 极性和热插拔。 | **自动解锁或改卡**　[核] #151…155 是 PIN 操作，#159 会下发检测配置。禁止隐式操作或自动重试。#163…166 为仅 OSLO 的 eSIM 项，[未] 本机硬件与配置契约，不从普通 SIM 推定可用。 |
| **PowerKey 与 USB 事件**　[核] 脚 21 的 [#98 已接入只读轮询](hal_api.md#低功耗观测和投票)，#99/100 为[单槽无参回调](../abi/qpy_onchip_abi.md#52-powerkey-的参数和执行环境)。USB 已有 #308 查询，#309/310 仅能操作共享槽。[未] 撤销时在途回调的生命周期、独立的额外 CDC 端点和每次 D2 唤醒原因。 | **静默接管长按**　[核] 注册 PowerKey 回调会改变默认长按关机处理。不得在启动路径安装，也不把 USB 接入事件等同于网卡在线、AT 或 REPL 就绪。 |
| **RTOS 定时器**　[核] `machine.Timer` 和 `osTimer` 走 #82…85，#83 拒绝小于 5 ms 的值，其余按 5 ms 整除。[未] 停止或删除时对已到期回调的排空保证。 | **RTC 闹钟和微秒硬件定时承诺**　[核] [三处闹钟后端](power_and_onchip_periph.md) `0x0738EC54/58/5C` 直接返回 0。RTOS 计时不证明有四个独占硬件通道，不承诺定时冷启动。 |
| **设备与网络诊断**　[核] `sys` 已有 #135…137。`modem.getDevProductId` 对应 #142，仅复制 `Quectel`，截断也返回 0。原 APP 的 `net.getConfig` 绑定 #182 `ql_nw_get_config`，查询 `AT*BAND?`。[未] 频段编码和总等待上界。 | **硬件版本和网络信息空桩**　[核] [#140](#sys) 不填缓冲，[#192/193](../abi/oslo_capabilities.md) 也是返回 0 的桩。拒绝将这些返回码当作有效数据，也不以 #142 识别 SKU 或硅片 UID。#187 查询先发 `COPS=3,2`，不作为只读接口。 |
| **套接字选项**　[核] 已有 TCP、UDP、DNS、TLS。#244/245 可设置或读取部分[套接字选项](#udp)，待按类型限制选项及长度。[未] 广播、接收缓冲等选项的实网行为。 | **厂商 C HTTP/MQTT**　[核] `request.py`、`umqtt.py` 属原 APP 冻结库，两表已知名称中未见完整 C 客户端族。应用可在 Rust TCP/TLS 上实现协议，HAL 不绑定原 APP 代码。 |
| **网络灯**　[核] QPY 有 `misc.net_light`，Q114/115 对应 #290/291。[网络灯任务](power_and_onchip_periph.md)占用脚 5/6，#290 涉及持久配置。[核] #291 读配置文件中的一字节，不能证明引脚电平。[未] 启停对各脚的具体影响。 | **抢占 NET_STATUS**　[核] 脚 6 与 GPIO46、PWM2 复用。不提供 PWM2，避免与底座网络指示冲突。 |
| **厂商 FOTA**　[核] `fota` 已注册，#101…105、#107 有[真实更新链](../abi/fota_abi.md)，#106 为 SSL 配置。[核] 已提供[本地官方包校验与显式提交](hal_api.md#fota)，未接入厂商下载任务。[核] [同底座 A → B 实测](../abi/fota_abi.md#ab-board)通过版本与单条 NV 复核。[未] 单分区擦写及断电回滚。 | **裸 APP 自刷**　[核] `app_fota*.py` 属冻结模块，#105 可擦写升级标志。不用 #335…338 自划 NOR 槽，不开放刷写探针。#104 不能代替发布认证。 |

## ① 近期高价值原语

<a id="udp"></a>

### UDP 已有同步和异步实现

[核] [sync::UdpSocket](../../crates/ec200a-hal/src/net/sync.rs) 在 `net`，[async_io::AsyncUdpSocket](../../crates/ec200a-hal/src/net/async_io.rs) 在 `net + embassy`。两者都有 `bind(port)`（任意本地 IPv4）、`bind_addr(SocketAddrV4)`、`send_to`、`recv_from`。共用 [lwip.rs](../../crates/ec200a-hal/src/net/lwip.rs) 与 [网络 ABI](../net/net_abi.md)。

| [核] 调用链 | BETA0905 约束 |
|---|---|
| #251 `0x065FD884` → #257 `0x06600892` → #238 `0x065FBBBA` | `socket(2,2,0)`，`fcntl(fd,4,1)`，`bind(fd,&sa,16)`。BSD 结构偏移 0 长度、1 family、2 端口、4 地址，后两项网络序。`0x065FBC8E…BCA0`、`0x065FD446…D45E` 有长度、地址族及 4 B 对齐检查，IPv4 取 16 B、family 2 |
| #250 `0x065FD358`，#248 `0x065FC6B4` | `sendto(fd,data,len,0,&sa,16)`，`recvfrom(fd,buf,cap,0,&from,&fromlen)`，`fromlen` 为初值 16 的 u32。HAL 使用 `#[repr(C, align(4))]` 的 `SockAddr`，接收核返回长度、`sin_len` 与地址族，拒绝无效来源 |
| #269 `0x06AD9C50`，#252 `0x065FDF5C` | errno 来自 `0x06B521F0` 的共享半字。HAL 在 lwIP 互斥锁内紧跟失败调用取值。11 为 EAGAIN，4 为 EINTR。select 使用 32 B 集合，当前 fd 范围 0…127。APP 锁覆盖本 HAL 调用，[未] 无法保证底座其他任务也持此锁 |
| #244 `0x06600344`，#245 `0x065FF2E6` | `SOL_SOCKET=0xFFF`。设置分派 `0x06600468…04EC` 识别 `0x04` 复用地址、`0x20` 广播及 `0x1002` 接收缓冲等整数项，发送/接收超时 `0x1005/6` 的 4 B 整数直接赋值，8 B 结构按 `秒×1000 + 微秒/1000` 转成毫秒（`0x065FFD06…FD86`）。`SO_ERROR=0x1007` 有读清语义 |

[核] 同步 EAGAIN 按读写各自的超时选择，`None` 一直等、`Some(0)` 返回 `WouldBlock`、正数按最初起点和最多 20 ms 的 select 切片等待。异步用同一 `net_reactor` 的 8 个槽，与 TCP 流、监听器共享。EAGAIN 等待该槽读或写就绪后重试，UDP 的 `ReadyFuture` 无内建截止，取消撤 waker，Drop 先退槽再关 fd。两种路径均重试 EINTR。[推] 复用该 reactor，在业务层设总截止，槽数与 OSLO 能创建的 socket 数分别预算。

[核] 设置回调在 `0x065FFC4E…FCB8` 对复用和广播置/清 PCB 标志。`0x065FFB42…FB4E` 把 `0x1002` 的值写入 `conn+0x28`。初始化 `0x0669707C…70EA` 对 UDP 建 `lwipMbox`，参数为每项 4 B、深度 256，经 `0x06694F38 → 0x0675EB92 → 0x068394C4`，`0x068394F8` 请求 `(4+4)×256 = 2048` B 队列存储。默认接收限额字段为 `0x7FFFFFFF`。A、B 样本按 `0x06EEA4F8 + fd×44` 各找到 3 个类型高半字节为 2 的连接，`+0x20/+0x24/+0x28/+0x2C` 均为 `0/0/0x7FFFFFFF/0`。[推] 该限额不等于已分配 2 GiB，队列存的是引用。[未] 不保证能缓存 256 个满长包。

**单包边界**

1. [核] 普通发送在 `0x065FD420…D43C` 检查长度小于 65536 并取低 16 位，检查失败可返回 −6。经 `0x06698CC0` 建 netbuf 引用，`0x066947DE` 交 TCP/IP。此前另有本地 UDP 分支 `0x065FD3C6 → 0x065FD0F8`，长度处理宽度不一致。HAL 在 FFI 前统一限制为 65,507 B，拒绝短发。超界只做主机拒绝测试。
2. [推] IPv4 无选项的协议上限为 `65535 − 20 − 8 = 65507` B。若路径 MTU 1500，免分片上限为 1472 B。产品可先用 1200 B 策略值。[未] 实网 MTU、分片重组、pbuf 池、积压包数和丢包阈值均未标定。
3. [核] 普通接收在 `0x065FCB8E…CBB2` 按 `min(总长 − u16[sock+8], cap)` 从偏移复制。`0x065FCE44…CE5E` 对类型高半字节 1 **和 2** 在有剩余时累加偏移，保留 `sock+4` 的对象。耗尽才走 `0x065FCEAA` 清理及 `0x06698C6C` 释放。直接用小缓冲读取会保留同一数据报的余部。`n == cap` 不能判定完整，空缓冲可能无进展，零长数据报不能按 TCP EOF 处理。[未] 不同来源连续两包的实机行为。

[核] #254 `lwip_ioctl` 的 `FIONREAD (0x4004667F)` 在 `0x065FF860…F8A2` 对非 TCP 有两路。若已缓存就返回 pbuf 总长，未减 `sock+8`。否则可先取一包存入 `sock+4`，这一路只写输出低 16 位。`0x065FCE38…CE3C` 的 flags bit0 为 `MSG_PEEK`，为 1 时跳过推进与释放。`0x065FCF54` 返回实际拷贝量，未发现 `MSG_TRUNC` 返回原长的路径。

[核] [P0 数据报实现](../../crates/ec200a-hal/src/net/datagram.rs) 在独占 fd 的条件下先 PEEK 1 B，再对清零 u32 做 FIONREAD。空包与 EAGAIN 分开，接收成功只交付完整包。超长包按原长用 128 B 暂存逐块耗尽，返回 `DatagramTooLarge(n)`。清理中途失败或来源、长度不一致则返回 `DatagramDesync` 并拒绝再次接收，须重新绑定。异步挂起只发生在消费之前。详见[网络 ABI](../net/net_abi.md#43-udp-收发)。

[推] 下一步先验证 `broadcast(bool)`、绑定前 `reuse_addr(bool)` 的 set/get 往返，不暴露任意 opt 指针。产品在应用层校验来源、序号和协议长度。

<a id="cellular"></a>

### 蜂窝控制先分清默认 APN、PDP 和射频

**[核] P0 已隔离默认 APN 输出缓冲。** #201 `ql_nw_get_apn(out,index)` 在 `0x06AB3960` 接受 0/1，发 `AT*CGDFLT?`。#122 `0x06AB1260` 在内部 100 B 临时区取字段 1，最多 99 B 加尾零。`0x06AB39AA…39BA` 对外只复制 `strlen` 个字节，**没有容量参数，也不复制尾零**。

[核] [Modem::read_apn](../../crates/ec200a-hal/src/net/cellular.rs) 始终使用栈上预清零的 `[u8; 100]`，按首个 NUL 截定后再拷贝，短缓冲返回 `BufferTooSmall`。成功清除输出余部，失败不改目标。`net_demo` 区分查询失败和成功空值，前者不拨号，也不先停已有连接。未添加 #200 写接口。

| 用途 | [核] 实际路径 | [推] 接口边界 |
|---|---|---|
| PDP APN 查询 | #132 `0x06AB608C`，`(src,index,out,cid)`。index 0/1。src 2 查询 `CGDCONT?` 字段 2，src 3 按 `0x06F11B74 + 436*(cid−1)` 查 `+0x198 == 1`，取 `+16`。同样无 out 容量，缓存路径未见 CID 范围检查 | 区分默认、上下文和缓存来源。先核两条路径的最大写长，CID 只收 1…8，不沿用 #201 的长度假设 |
| 改默认 APN | #200 `0x06AB3898` 的 `(apn,index)` 先读 20 字段，换字段 1，在 200 B 目标区连续拼接，`0x06AB394E` 调 #119 送 `AT*CGDFLT=1,...`。index 仅见 0/1 门控，未见总长防护 | 不在查询、开机或自动恢复时调用，拒绝把 index 当成双卡写选择器 |
| 手动拨号 | #123 `0x06AB59A4`，`(cid,ip,apn,user,pass,auth)`，CID 1…8，IP 0/1/2 对应 v4/v6/双栈，认证 0…3。队列消息 2 经 `0x06AB54C0 → 0x06AB4EF8 → 0x06AB496E`，通常同步等待 | HAL 的 `sim_id` 在此索引数据 profile，不代表八个 SIM 卡槽。恢复仅使用已批准的无认证 IPv4 profile，CID 及多族策略由调用者管理。凭据不进日志或 Debug |
| 停止、查询 | #124 `0x06AB5E5E` 的 `(cid,ip)` 投递消息 3。`0x06AB5EB8` 分配失败时 `0x06AB5F08 → 0x06AB5FB8` 可未投递却返回 0。#126 `0x06AB587E` 的 `(cid,ip,out84)` 返回两族状态与地址 | `stop_data_call_confirmed(ip_version, timeout_ms)` 用原 CID 和族，必须回查目标族 inactive。超时保留“状态未知”，不可凭返回码就立即重拨 |
| 自动连接与事件 | #125 `0x06AB5FBC` 写上述 RAM 槽首字节，`0xff` 在此遍历全部八槽。#127 只有一个回调位置，#129 改全局异步模式 | 禁用通配 CID，复用现有事件入口。单一管理任务决定用 OSLO 自动重连还是 APP 退避，不能两者抢跑 |
| 飞行模式 | #141 `0x06AC9F80`，`get_modem_fun(&mut u32)` 发 `AT+CFUN?`。#143 `0x06AC9FE0`，`set_modem_fun(fun,rst)` 发 `AT+CFUN=%d,%d`，超时参数 120，0 成功、1 失败。手册定义 0 最小功能并关 SIM、1 全功能、4 关 RF 保留 SIM | `Modem::radio_state()` 保留原值，`set_cfun` 限 1 或 4、`rst=0`。调用前准备独立本地恢复路径。[未] `rst=1` 的复位范围、配置留存和无网络恢复时间 |

**[核] 默认 APN 的 #200 成功配置路径会请求写 NVRAM。** [未] #123 的 profile 变更是否以同一方式持久化。两条路径需独立验收。

- [核] #200 在 `0x06AB38CE…38D4` 固定拷 11 B 前缀 `AT*CGDFLT=1`。描述表 `0x06B235E0 → 0x065B084C`，`0x065B08D0…08DC` 从第一个参数取模式到结构首字节，`0x065B0980` 解析 APN 时传 99。`0x065B0D08 → 0x066113F4` 搬移 `0x90` B，经 `0x0662BA9E → 0x067900A6` 送组 7 的 `0xAA`，读侧为 `0xAC`。A/B 的组句柄 `u32[0x06CD0FA4]` 均为 `0x10000007`。
- [核] 请求表 `0x06B2FC84` 把 `0xAA` 指到 `0x06827728`。它在 `0x06827766…7772` 保留首字节，在 `0x068277C8…77E0` 搬移 APN，`0x06827B60…7B84` 发 `0x90F3B`（149 B）。消息分派从 `0x06865944` 依次减 `0x90253、0x3FB、0x2EF、0x4DE、0x117、2`，余 7。`0x06866A38` 的 TBH 第 7 项（从 0 起）转 `0x068678F8 → 0x060231CE`。
- [核] `0x0602334C…3360` 处理 APN。`0x06023420` 更新运行副本后，`0x06023424…3444` **仅在模式为 1** 时设待确认位 `+0xF9`、更新 `0x06C42AEC` 并调用 `0x0601E90A`。后者封装消息 `0x90A03`，记录号 `0x2D10`，复制 `0x384` B。名称表 `0x06BF4500/4504` 可见 `NRAM2_APN_PDN_LIST_DATA / ApnPdnConfigNvm_ts`。
- [核] 写确认 `0x0601FCD0` 检查 status 与 wasWrittenOk，断言串 `0x0624CCB0` 明示 `anrmWriteDataCnf_p`、`NVRAM_OK`。`0x0601FD06…FD2E` 按 `0x2D10` 和待确认位回调 `0x0601F9B0`，发 `0x90F3C`。表 `0x06B2FEB4` 指向 `0x06827DA6`，核对原请求 `0xAA` 并回 `0xAB`。`0x06610A30` 的“相同则不保存”日志属于另一条 PPP 判同分支，不能据此把 #200 当作 RAM 开关。
- [核] A、B 均可复核上述请求表、确认表及名称指针，运行副本 `0x06C42768` 和待写副本 `0x06C42AEC` 在各自快照内的 900 B 相同。[未] 不能用两段 RAM 相同证明已成功落盘。
- [核] 即便未主动调 #200，#123 也有配置副作用。`0x06AB420E` 比对配置成功后，栈内标志 `+0x1B0` 为 1 或 2 可经 `0x06AB4C88` 设置 `QICSGP`。CID 1 且该标志为 1 时，`0x06AB4CA6…4CB2` 置另一个标志 `+0x1B6`。后者和注册状态检查通过时，`0x06AB4D12/4D72` 可先后请求 **CFUN 4、1**，中间 `0x06AB4D54…4D62` 循环等待退网。固件日志格式可包含 APN、用户名和密码。
- [核] `QICSGP` 描述表 `0x06B25660 → 0x06A16BB4`，`0x06A16CFC…6D0C` 有 APN 长度 64 和逗号检查。`0x06A16E3A → 0x06A89576 → 0x06A692E6` 入队，消息 1 经 `0x06A690DA → 0x06A8B246 → 0x06A89BF8` 处理 `CGDCONT`、`AUTHREQ` 并更新缓存。当前 HAL 拷贝上限 127/63/63 B，未覆盖该语法。
- [推] 将 #200 列为显式持久写。#123 按可能持久化、可能中断共享链路处理。默认只读，参数逐字段限长、限制字符集，拒绝内嵌 NUL、CR/LF、引号、逗号。只允许审批过的 profile，不能默认把空 APN 当“原配置不动”。[未] 物理 NV 文件、介质提交时刻、同值写抑制及冷启动保持。写请求与确认协议不能证明每次都有物理擦写。

[核] 当前 `start_data_call_auth` 以 v4 active 判断成功，首查后最多再查 20 次、每次间隔 50 ms，`DataCall::stop(self)` 固定传 IPv4。该轮询时长不含同步拨号本身。[核] [P2 控制层](../net/cellular_abi.md#recovery) 新增带回查的停拨和 `recover_ipv4`。每次尝试先确认目标族离线，再退避、重拨并核对 CID 和地址。停止超时拒绝重拨，次数耗尽保留最后错误。限 1…8 次，等待参数最多 60 秒。[推] 先确认 RNDIS、默认路由和 CID 1 的归属，停新请求、排空并释放 socket，再停止 PDP 并回查。重连前看 SIM、注册和 profile，限定退避、总次数与恢复窗口。上线后重新取地址、DNS 并重建 TLS。回调只入已有事件环，丢事件后主动查询。阻塞 FFI 放独立任务，外层 deadline 不能取消已在运行的底座调用。[未] 纯 IPv6 及多 CID 并发恢复。

### 服务小区与邻区

[核] `Modem::signal_strength()` 的同一份 #188 样本提供 RSRP、RSRQ、`sinr_raw()` 和 [`lte_rssi_dbm()`](hal_api.md#modem-services)。独立查询 PCI 和 EARFCN 时用 `cell_info_into` 复用 1 KiB 缓冲。[未] #188 与 #189 的采样时刻及对应小区，不能把整机信号套到各个邻区。

[核] [现有诊断](../../crates/ec200a-hal/src/net/cellular/diagnostics.rs) 已提供 `operator_name`、`cell_info`、`lte()`、`serving_lte()`。#184 `0x06AB1F40` 读 74 B 缓存，十进制偏移 0/33/66/70 为长名、短名、MCC、MNC。#189 `0x06AB217E` 清双缓存和 `0x06BDF27C` 完成位，发 `QCELL?` 并等待，拷 `0x06F11374 + 1024*s`。两者各只收一个输出指针，s 由底座选。查询要串行，使用 4 B 对齐的 1024 B 输出，不能传 QPY 缩减视图。详见[片内接口 第 4 节](../abi/qpy_onchip_abi.md)。

| [核] 制式 | present/count/data，十六进制 | 条长 | 记录内偏移，十六进制 |
|---|---|---|---|
| GSM | 000/004/008 | 32 B | 00 flag、04 CID、08 MCC、0C MNC、10 LAC、14 ARFCN、18 BSIC、1C RSSI |
| UMTS | 148/14C/150 | 36 B | 00 flag、04 CID、08 LICD、0C MCC、10 MNC、14 LAC、18 UARFCN、1C PSC、20 RSSI |
| LTE | 2B8/2BC/2C0 | 32 B | 00 flag、04 ECI、08 MCC、0C MNC、10 TAC、14 PCI、18 EARFCN、1C strength i32 |

[核] 每段最多 10 条。`0x06AB31D0…325E` 写 LTE 服务项，`0x06AB3268…33DA` 写邻区。flag 0 表示服务项，手册将 1/2/3 分为邻区、同频、异频。A、B 样本的 s=0 缓存 LTE present/count 分别是 **1/6、1/3**，所有 flag 都是 0，各份内 ECI 至 EARFCN 的身份字段只有一组。`serving_lte()` 兼容返回首条 flag 0。QPY 的末列 RSRQ 从强度推算，独立信号走 [#188](../net/cellular_abi.md)。

[核] P1 的 [LTE 视图](../net/cellular_abi.md#lte-服务项与邻区的计数口径) 在校验 present/count 后，以 ECI、MCC、MNC、TAC、PCI、EARFCN 判重。`serving_cells_lte()` 枚举服务身份，`neighbors_lte()` 仅收 flag 1…3 且排除全部服务身份，`lte()` 保留原始项与未知 flag。`CELL` 显示原始 LTE 数量及去重后的已知邻区数，不使用 `count−1`。

[推] MCC/MNC 用 #184 核对进制和前导零，LTE 的 TAC 与 2G/3G LAC 分列，位置数据默认脱敏。[核] `accept-demo` 两次在线查询均只见 1 条服务项。[未] 两份缓存及本次实测均不能证明非零邻区覆盖或本机支持 GSM/UMTS 接入，缓存采样时点也未确认。

<a id="sys"></a>

### sys 先做只读诊断，隔离复位和关机操作

[核] P1 的 [`sys`](../../crates/ec200a-hal/src/sys.rs) 直接提供 `power_on_reason()` 和 `power_down_reason()`，返回 `PowerOnReason` 和 `PowerDownReason`。`Pm` 兼容方法和 `periph_demo STATUS` 使用 `raw()` 保留原始数值。原因名称沿用[原厂 Power 对照](../abi/qpy_onchip_abi.md)，按各自入口的实际返回集合列全。

| 原始值 | [核] #93 `0x06AB64EC` 本次开机 | [核] #94 `0x06AB655E` 上次关机 |
|---|---|---|
| 0 | Unknown 未知 | Unknown 未知 |
| 1 | PowerKey 按键 | Normal 正常 |
| 2 | Reset 复位 | OverVoltage 过压 |
| 3 | Vbat 主电源 | UnderVoltage 欠压 |
| 4 | Rtc 实时时钟 | OverTemperature 过温 |
| 5 | WatchdogOrException 看门狗或异常 | Watchdog 看门狗 |
| 6 | Vbus USB 供电 | LowVrtc 备份电源低 |

[核] 令 a…d 为 `0x06B215C8…CB` 四字节，位号从 0 开始。#93 先判 a.bit1，通常为 1，唯 b=c=0 且 d.bit7 时为 2。再判 a.bit6，通常为 6，唯 b=4、c=0 且 a.bit5 时为 2。再判 a.bit5 且 c=0、b 属于 {0,4} 时为 2。余下依次 a.bit3→3、bit4→4、bit5→5，否则 0。#94 先判 b.bit2 且 c=0→1，再依次 b.bit0→4、bit1→3、bit4→5、bit6→2、bit7→6，否则 0。没有 7…9 的返回分支。

[核] A、B 都是 `20 00 00 00`（十六进制），按上述路径均为 **2/0**。[既有软件 WDT 实测](power_and_onchip_periph.md)也得到 2/0。兼容的 `sys` 两套枚举保留 `Unknown(i32)`，包括 `Unknown(0)`。新 [`pm::boot_reason()`](hal_api.md#runtime-health) 先核对底座指纹，再调用同一个 #93，将未知码的 32 位原样保留为 `Unknown(u32)`。整机开机原因不表示 D2 唤醒源。[推] 结合启动序号、心跳和上次故障记录判因。[未] 不能仅凭 2/0 区分 WDT、主动软件复位和其他复位源。

**[核] OSLO 堆余量可以独立复算。** #23 `ql_rtos_get_free_heap_size() -> u32` 经 `0x06A53F10 → 0x06A72950 → 0x1211`。结合[p5 低地址复制](../net/net_firewall_abi.md)，运行偶地址 `0x1210` 对应源 `0x06B04168`，转 `0x06B0414E`。读 DTCM 的 `u32[0xB00200F0]`，空或对象首字不等于 `0x48287997` 时返回 0，否则读取总长和已用量作差。

[核] [运行时诊断](hal_api.md#runtime-health)另核对 `+0x734` 的占用峰值。两份样本用保存的寄存器及内存回放同一套诊断逻辑，池首址均为 `0x06FD5000`。以下均为字节，最低余量按固定总长减去峰值估算。

| [核] 样本 | 总长 +0x72C | 已用 +0x730 | 剩余 | 峰值 +0x734 | 最低余量 |
|---|---:|---:|---:|---:|---:|
| A | 3,518,460 | 1,777,500 | 1,740,960 | 1,969,692 | 1,548,768 |
| B | 3,518,460 | 1,943,068 | 1,575,392 | 1,950,780 | 1,567,680 |

[核] `sys::heap_free()` 通过 #23 取读数，保留原始 0 的歧义。`net::tls::oslo_free_heap()` 兼容转调。[推] 限于该池当前计数，不能用作最大连续分配量、线程栈余量、APP 链接区空闲或泄漏诊断的唯一依据。不同快照间的差额不能直接归到某个 APP。

[核] 两份快照各有 187 个 ThreadX 任务。将 EE 保存的当前 SP 作为输入，[当前线程诊断](../abi/oslo_capabilities.md#runtime-diagnostics)与 [CLI 离线分析](../tooling/dev_debug_toolchain.md#stacks)一致，两份均得到栈长 19,260 B、当前占用 10,680 B、估计峰值 16,176 B 和连续填充余量 3,084 B。这是底座线程的历史读数，仅用于离线交叉核对。

[核] [旧板在线样本](../abi/oslo_capabilities.md#health-board)覆盖主线程和独立工作线程。两者各自读取任务摘要、栈水位和共享池统计。压测返回后分别在 16,380 B 和 12,284 B 的栈上观测到 1,384 B 和 2,116 B 的填充峰值。烧写后首次启动和一次 #92 复位后，`pm::boot_reason()` 均为 `Ok(Reset)`，原码 2。该枚举不能区分具体复位发起者，也不表示 D2 唤醒源。

[推] 不开放 `list_tasks_into`。内核查询单个节点时只在短暂保护下取字段，放开后不能保证下一个节点及名称仍有效。跨整环关 IRQ 也没有可接受的最坏延迟证明。在线用 `current_task_info()` 观察自身和任务总数，禁止将外部任务句柄当作长期有效的 TCB 指针。

| [核] 标识查询 | 输出契约与局限 |
|---|---|
| #135 `0x06AC9EEA`、#136 `0x06AC9F0C`、#137 `0x06AC9F34` | `(dst,cap)`，容量须严格大于字符串长度，成功返回 0，只复制内容。分别为固件、型号 `EC200A`、SN。A/B 的 `0x06B39A00` 均为 `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905` |
| #142 `0x06AC9FC0`、#140 `0x06AC9F7C` | product ID 复制 `Quectel`，截断也返回 0。HW version 为 `00 20 70 47`，直接返回 0，不填输出 |
| #134、#137 | IMEI 和 SN 属于设备身份。已知导出里未定位到独立的硅片 UID 读取契约。[未] 不以串号、产品名或 HW version 桩代替芯片唯一标识 |

[核] `sys` 默认可用，按引用链接。`firmware_version()`、`model()`、`serial_number()` 返回 `Result<DeviceText, sys::Error>`。内部预清零 64 B，空或无尾零则拒绝。只通过 `as_bytes()` 暴露内容。SN 属敏感数据，按需查询，不自动记录。编译反例检查 #140 缺席及 `DeviceText` 不支持直接 Debug 输出。

[核] #91 `ql_power_down(mode: u32)` 在 `0x06AB6450` 通知事件 14，0 直达 `0x0683FE14`，非零时有条件先做 CFUN0，再 `0x06A8644E(1)` 后关机。#92 `ql_power_reset()` 在 `0x06AB64A2` 通知事件 15，有条件做 CFUN0，再经 `0x06666580 → 0x06A8644E(1) → 0x0683FD6A`，无 mode 参数。两条入口均尾跳到底层电源路径。HAL FFI 按 void 处理，不读取 r0 作为结果。[未] 无法确认任何可供调用者依赖的返回状态。

[核] 整机控制提供 `sys::reboot(ShutdownReady::Drained)`、`sys::power_down(ShutdownReady::Drained)`，关机限模式 1。仅在普通任务、IRQ 开启时显式调用，不自动写 APP NV 或关闭 RNDIS。凭证由应用在停止新事务、持久化读回、关闭文件、排空通信后交出。调用后不依赖返回，异常返回进入安全等待。与[下载入口](../../crates/ec200a-hal/src/download.rs)隔离，不写下载标记。没有物理重新供电路径时禁用关机。

<a id="spi-device"></a>

### 同步和异步 SpiDevice 与软件片选

[核] HAL 已有 [SpiBus](../../crates/ec200a-hal/src/spi.rs)、[Output](../../crates/ec200a-hal/src/gpio.rs)、[DelayNs](../../crates/ec200a-hal/src/delay.rs)。`Spi0` 消耗 CLK 40、MOSI 38、MISO 39 和 **CS 37 / GPIO11** 四个令牌。#292 port 0 进入 `0x06ADC5DA` 配置整组复用。#293…295 是阻塞读写。HAL 同步 transfer 和原地交换分 32 B，纯读写可直接交 FFI，异步 [worker](../../crates/ec200a-hal/src/worker.rs) 分 256 B，底座默认 DMA 还有 1024 B 分块。未见独立的硬件 CS 禁用、跨调用保持或 release 导出。已有 SPI0 环回只验数据和取消后排空，CS、CLK 未接仪器。

- [推] **可以另用 GPIO 作主动低软件 CS，脚 37 仍随总线占用并在板上悬空。** 每颗从设备单独接已核准的空闲输出，外部上拉到匹配的 IO 域，上电默认不选中。37 不得并联软件 CS、接另一个有效从机或重新发放为 GPIO。已有板若将 37 接从机，先查原理图和分块间的 CS 波形。
- [核] HAL 自带 [`ExclusiveDevice<BUS, CS, D>`](../../crates/ec200a-hal/src/spi/device.rs)。独占总线，无需额外依赖。默认实现同步 `SpiDevice<u8>`，叠加 `embassy` 提供异步版本。支持五种 Operation，延时前和最后排空。总线失败仍尝试拉高片选，双错误保留。没有将整个事务放到关中断区。
- [核] 异步取消立即尝试释放 CS，下一笔非空事务先等待 worker 排空。[推] 从机必须允许截断传输，单独处理复位与协议恢复。见[接线要求](pinout_periph.md#soft-cs)。[未] 实板片选保持、停钟和取消时序。5 ms 粒度延时不能保证微秒精度。

### NV 扩容与跨复位记录

[核] [NvStore](../../crates/ec200a-hal/src/fs/nv.rs) 由 `p.fs` 独占借用，键限 1…16 个小写 ASCII 字母、数字和下划线，构成 `rust_<key>_a` 和 `rust_<key>_b`。`RAB1` 为 16 B 头、128 B 载荷、CRC32 与 `DONE` 各 4 B。**写入只用 `bytes[6] = len as u8`，读取要求第 7 字节为 0**。线格式预留两字节，当前实现只支持低字节。直接把常量改成 512 会截断长度。

[核] [NV ABI 第 6 节](../abi/qpy_onchip_abi.md) 的 #444…447 为存在、读、写、删。#445 `0x06A622E2` 按磁盘 24 位长度先分配 `16+stored_len`，校验后拷 `min(capacity,stored_len)`，不返回实长。#446 `0x06A6208A` 可判同跳写，否则覆盖。#447 返回 0 也要复查。另一个**未导出**的 `0x06A6228E` 有 1…4096 B 限制和自己的双文件名。该上限不能直接套给 #446。

| [推] 载荷 N，沿用相同开销 | APP 正文 N+24 | 每文件含原厂头 N+40 | 双槽逻辑字节 |
|---:|---:|---:|---:|
| 128 | 152 | 168 | 336 |
| 512 | 536 | 552 | 1,104 |
| 1,024 | 1,048 | 1,064 | 2,128 |
| 2,048 | 2,072 | 2,088 | 4,176 |
| 4,096 | 4,120 | 4,136 | 8,272 |

- [核] [文件系统取证 第 7 节](../abi/eth_pm_abi.md) 中 FS_U、FS_B 原包 littlefs 超级块分别是 4096 × 176、4096 × 112，即 704、448 KiB。#445/#446 走 `ql_fopen` 的 FDI 路径，普通文件名不含斜杠。`ql_fat_getfree` #74 属于 SD 路径。[既有全包记录](../tooling/dev_debug_toolchain.md) 中刷前后同一测试键均读到 `slot=B seq=2`。
- [核] [扇区追踪](../abi/fota_abi.md#ota-storage)确认 FDI 数据窗口与 QPY `FS_U` 分开，NV 与 FOTA 共用 FDI。[未] 文件对应的物理块、`U:\` 盘符语义、剩余可写字节、文件元数据与回收开销、耐久度、断电时两槽是否独立均未闭合。原厂头高字节 `0x55` 和一次刷后保留都不能证明卷归属。不能将 704 KiB 当作可用配额，也不能把 #74 当作内置 NV 空间查询。
- [核] [FDI 余量审计](../abi/eth_pm_abi.md#fdi-space)找到内部逐簇统计路径，外层先以 `0xFFFF_FFFF` 等待卷锁。#74/#75 查询另一套 FAT 卷。[推] 不开放 `Fs::space_info()`，不绕锁读取缓存，不调用 #81。OTA 和日志写入仍须检查短写、空间耗尽和关闭失败，不凭分区总长承诺写入成功。
- [核] [`Fs::nv_v2::<CAP>`](../../crates/ec200a-hal/src/fs/nv/v2.rs) 仅接受 512 和 1024，沿用 v1 的键字符和长度限制，名称前缀分别为 `rv2s_`、`rv2k_`，后缀 `_a` / `_b`。`RAB2` 的头依次为魔数 4 B、版本 2（u16）、长度（u16）和从 1 起不回绕的序号（u64）。数值小端，载荷尾部补零至 CAP，CRC-32/ISO-HDLC 覆盖头与整段载荷，最后为 `DONE`。不自动迁移，旧文件保留。
- [核] `NvWorkspace<CAP>` 是两块各 `CAP+25` 的独占静态工作区，额外一字节用于探测超长。#445 分别使用 0 和 0xff 预填，比较两读、尾哨兵、头尾格式、长度、补零和 CRC。扫 B 只保留 A 的序号，A 胜出则重读。同序异文报冲突。写入仅替换非活动槽，再双读逐字节比对。读取允许回退有效副本，写入时未知 I/O 直接退出。`save_if_changed` 在最新内容相同时跳过写入。见[接口与 ARM 栈帧](hal_api.md#如何验证)。
- [未] OSLO 仍可能按损坏的原厂长度头分配内存。两槽损坏、断电、卷级损坏或介质耗尽后的提交无法保证。2 KiB 和 4 KiB 档未开放，4096 B 载荷加头尾已超过一块。

**两阶段 Rust Panic 摘要**

[核] [默认 panic handler](../../crates/ec200a-rt/src/lib.rs) 为 `bkpt` 循环。[可选 crash](../../crates/ec200a-rt/src/crash.rs) 处理底座异常与 ASSERT，在 `[0x07C7F200,0x07C7F3A4)` 使用 420 B。格式含 `CRSH`、长度、旋转异或校验、generation、19 字帧、文本长度、256 B 文本、16 个栈字和有效标志，完成后清 14 条缓存线并 DSB。A、B 样本该段逐字节相同，校验有效、generation 2、文本长 75 B，未带 `PAN1` 标记，不能触发新转存。[未] 不能归因于这两次采集或某次 Rust panic。[热复位记录](../tooling/dev_debug_toolchain.md)不覆盖所有复位方式和掉电。

[核] [`ec200a_rt::enable_panic_record()`](../../crates/ec200a-rt/src/lib.rs) 显式启用本次启动的记录，复用 `crash` 的外层布局。底座校验后才允许 panic 写入。故障路径原子抢占一次，记录区繁忙、待处理首因仍有效或有效代次已达 u32 上限时不覆盖。故障现场不等待、不格式化 panic 参数、不经串口、OSLO、FS 或分配器。随后仍走 BKPT。不会伪造寄存器或栈，也不会自行安装 OSLO 钩子。

| 相对 `text`（外层偏移 96）的区间 | [核] 内容 |
|---|---|
| 0…227 | 可打印前缀 `PANIC 文件名:0x行:0x列`，可选构建时 `EC200A_BUILD_ID`（最多 40 B），其余清零。外层 `text_len` 仅含可打印部分 |
| 228…239 | `PAN1`、u16 版本 1、u16 文本长度、u32 代次，与外层对应字段交叉校验 |
| 240…251 | u32 行号、u32 列号、u32 消费标志（0 待处理、1 已消费），数值小端 |
| 252…255 | `text[0..252]` 的 CRC-32/ISO-HDLC，外层 420 B 仍用原校验 |

[核] 正常启动任务调用 [`persist_pending` 与 `Fs::panic_journal()`](hal_api.md#nv-v2-和显式-panic-转存)。只转存有效的待处理 256 B，专用 `rflt_panic_a/b` 采用 512 B v2 格式。临界区外写入并完整读回。回到 RAM 后复核内外校验、代次及全部字节，再设置已消费并重算两层校验。失败保留，重复启动时最新 NV 若已相同则免写。常规黑匣子记录不会触发转存。

[未] 单槽 RAM 无法保证断电、嵌套异常、栈用尽或提交中再次复位时的生存性。显式清除或无效记录会重启代次，冷启动后完全相同的摘要可能与上一条去重。无连续性证明的代次不能用作全局事件编号。保留区以外无新增地址，短摘要无法代替[原厂完整 Dump](../tooling/dev_debug_toolchain.md)。

<a id="soak-nv"></a>

#### 旧板 NV 轮转、单槽损坏与 Panic 转存

[核] `SOAKLAB-1` 使用此前不存在的独立测试键和静态 `NvWorkspace<512>`，连续执行 300 次 `save`。每次核对回读的 512 B 载荷、递增代次和交替槽位，从 A:1 到 B:300 共 16.095 s。每槽共 552 B，含 16 B 原厂头。下表从同一启动周期的 `heap_stats()` 取样，单位为 B。第 0 轮前 2 s 的空闲样本与第 0 轮一致。

| [核] 轮次 | 0 | 50 | 100 | 150 | 200 | 250 | 300 | 静置 2 s | 静置 10 s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| OSLO 空闲 | 1,597,760 | 1,597,760 | 1,597,760 | 1,763,136 | 1,763,104 | 1,763,136 | 1,763,072 | 1,763,136 | 1,763,136 |

[核] 各点 `min_free_bytes` 都是 1,593,024 B。第 150 轮至静置结束的余量极差 64 B，未见逐轮持续下降。主线程填充峰值从 1,804 B 到 3,628 B。[未] 共享堆空闲量中途增加的 165,376 B 无法单独归因。300 次保存包含多次底层文件操作，不能据此证明每次打开和关闭均零泄漏。

[核] 确认 B:300 是有效最新槽，并核对 A:299 与 B:300 的文件头和载荷序号。只将 B 文件偏移 32 的载荷首字节最低位翻转，关闭后读回核对两槽前 40 B，再显式 #92 软复位。两文件仍各 552 B，独立 `load` 自动选 A:299，512 B 与预期逐字节相同。随后 [Panic 和软件 WDT 复位](../abi/eth_pm_abi.md#soak-reset)后均读回 A:299。[未] 这项试验未在写入时断电，也没有破坏另一槽或原厂长度头。

[核] 触发 `panic!("soaklab_fault_check")` 前，专用日志最新为 `rflt_panic_a` 的 A:1，无待处理记录。热复位后启动任务用 `persist_pending` 转存本探针的第 2 代摘要。`rflt_panic_b` 为 B:2，独立读回的 256 B 中 `PAN1` 版本为 1，文本长 46 B，构建标识为 `SOAKLAB-1`，位置与临时探针 `main.rs` 第 537 行第 5 列的触发点一致。主机复算 CRC-32 通过。落盘副本消费位为 0，RAM 为 1，`has_pending() == Some(false)`。再经一次 WDT 复位，未重复转存，B:2 全部 256 B 不变。本轮保留记录，未执行清除。

[核] `ec200a-cli gdb --crash … --stdio` 回放 Port3 的 `CRASH` 文本，核对代次、长度和摘要并完成 RSP 寄存器读取与脱离。PC、LR、SP 均为 0，无栈快照，无法据此展开调用栈。CLI 解析的是文本，二进制 `PAN1` 和 CRC 由本次主机探针独立核对。

<a id="board"></a>

## ② 按板型和物料启用的外设

[核] 下表脚号为**模组物理脚**，GPIO 号为 [HAL 令牌](../../crates/ec200a-hal/src/peripherals.rs) 对应的逻辑号。参见[引脚与总线](pinout_periph.md)。同一个控制器可有不同的 QPY 编号、ql 端口号和硬件实例。

| 通道 | [核] 导出和物理冲突 | [推] 画板及 API 决策 |
|---|---|---|
| UART0 | #42…48 提供 open/close、DCB、读写和回调，#49/50 为 FIFO、扩展回调，#52 查 RX 长度。port 0 是调试口，RX 11、TX 12。[核] [#332/333](../abi/uart_debug_abi.md) 不能隔离异常写入，#45 还可能改写运行表 | 预留调试测试点，不做通用串口令牌，不接生产总线或回环。[未] D2 下单向 Rust 日志的有界发送和功耗 |
| UART2 | HAL 已有 `Uart2`，port 2 主 UART/AT，TX 67 GPIO14、RX 68 GPIO8。RTS 65 GPIO18 输入、CTS 64 GPIO19 输出。[流控配置和引脚复用](../abi/audio_pcm_abi.md)分开设置。DTR 66 与 UART1 RX 共脚。已移除仅凭布尔值启用流控的入口 | [核] `new_with_rts_cts` 和 `new_async_with_rts_cts` 要求四脚令牌。先完成 AT 通道交接。[未] 当前板 AT 释放、流控方向实测与 DTR 行为 |
| I²C1 | #296 `0x06AD953A` 在检查端口前先索引 `0x06BF4134`，两项 `0xD4011000 / 0xD4010800`。port 1 写 pad 10/11。#297/298 读写族、#299/300 扩展写和延迟读。CNHA 手册脚 143/144 为 GRFC2/1，V1 表才列 I²C1 | 本 SKU 不发 I²C1 令牌，不探测 GRFC。用 I²C0 SCL 41、SDA 42 和外部 1.8 V 上拉。新 SKU 须先证实引出 |
| SPI1 | HAL 已有 `Spi1`。#292 `0x06AD9E74` 的 port **2** 转 `0x06ADC7E4`，SSP1 `0xD401B800`。port 1 另转 SSP2。#293…295 沿用全双工、写、读。26 CS / GPIO2 / PCM_SYNC，27 CLK / GPIO1 / PCM_CLK，25 MOSI / GPIO4 / PCM_DOUT，24 MISO / GPIO3 / PCM_DIN | [核] `PcmPins::reserve` 与 SPI1 互斥消费四脚。不能用只释放 Rust 借用来保证 OSLO 还原复用。GNSS 衍生板还要复查 26/27 |

[核] **UART1/2 的基址有运行期交叉证据。** #46 `0x06A55292` 在 `0x06A55298` 保存 port，`0x06A55308…530A` 按 `0x06C03C10 + 4*port` 取数，p3 `0x06839B4C` 也引用此表。A、B 的前三个字依次为 `0xD4017000 / 0xD4018000 / 0xD4036000`，对应 UART0/1/2。UART1 TX 63、RX 66 已有环回实测。USB Port3 是虚拟通道。[推] 只用导出驱动，不以基址表代替设备所有权。

### RMII 和 PHY

[核] P4 的 [`net::eth`](hal_api.md#rmii) 两种模式都可用，已完成离线封装。对照 [13 项导出](../abi/eth_pm_abi.md)，HAL 调用 #430…435、#437、#439，直接复制 #436 对应的 IP 和 DNS 字段。#433/434 投递后会等 TCP/IP 任务，不能在该任务里调用。#437 可以改变蜂窝默认出口及 DNS。#438 销毁、#440 趋势、#441 节点表、#442 PHY 睡眠未封装。

- [核] **先判定底座是否启用。** [启动链](../abi/eth_pm_abi.md#emac-boot)由 `InitTask` 读取 `quec_sgmii_config_params.bin` 的 6 B 配置，`u8[0x06CE6430]` 非零才尝试建任务。样本 A、B 均未启用，MDIO、PHY 指针和 MMIO 基址槽均为零。#430 `0x06ADB0DE` 在后续判空前已于 `0x06858ACA` 读取 `phydev+0x38`，配置路径还可写 NV。**禁止用注册探测是否就绪。**
- [核] **按[两级探测](../abi/eth_pm_abi.md#phy-id)选料。** 固定 PHYAD=0，稳定读数首级仅放行 `0x00000128` 或 `(id & 0x00000FF0) == 0x20`（JL1101 分支）。`0x118`、`0x11A` 仅在后级出现，正常首探会超时。YT8522/H 的 `0x4F51E928` 也不通过。
- [核] [11 线接线表](../abi/eth_pm_abi.md#rmii-pins)中 75 是时钟输入，119 固定 1.8 V 且启动成功前禁上拉。EMAC 还改写脚 62 的 MFPR。驱动配置 LDO4 并清 `0xD401E804` bit2，复位用 CPU 忙等。[推] 首板优先核实 YT8512H 的完整 ID，按 3.3 V 目标数据域预留调整位，接出 120 中断。[未] 见[器件与测量清单](../abi/eth_pm_abi.md#rmii-bom)，具体 VDDIO、MDIO/MDC 电平、时钟模式和复位脉宽待确认。
- [核] 先用 `snapshot()` 检查 RAM，再用 `EthNetif::take()?.probe()` 有界读取 ID 和 BMCR/BMSR。中断状态 `0x13` 单独请求。注册只接受就绪的 YT8512H。`boot_config()` 核对主备记录且不触发自动修复，`set_boot_enabled` 与 `register` 均须按持久写操作管理。
- [核] HAL 令牌仅约束 HAL 调用者，其他 OSLO 任务和复用脚仍需板级协调。[推] 接线前隔离 GPIO36、GPIO43 和 SPI2。保留现有 4G/RNDIS 默认出口，在隔离 LAN 上先验静态地址、再验 DHCP 客户端，另行授权验证持久配置和全局切换。不据此宣称支持自动转发、NAT 或安全断电。

### Audio 与 PCM

[核] [音轨与外接总线取证](../abi/audio_pcm_abi.md)区分 #311…317 与四线 PCM。#311 取三字配置，flags bit2 选择录音。#312 需整块缓冲，#313 写入按 `len & !1` 取偶。#314 播放关闭读取第二参数，发事件并释放外层对象，不等待底层处理结束。#315/316 控制音量，#317 播放回调收到内层音轨指针和事件字。录音和播放有各自任务。两份 DDR 快照均选择内置 codec。外接探测还涉及 I²C0 和系统配置写入。

[核] [HAL](hal_api.md#audio) 对 #313 只允许整块同步复制。`playback_blocking` 不注册用户回调，反复开关不消耗事件名额。`playback` 用 16 项静态事件队列，关闭前变更代际。#317 的静态回调入口每次启动最多分配 64 个，不跨代复用。录音沿用底座固定回调。外接路径永久消费 PCM 四脚和 I²C0 资源。只检查已有路由，不调用可能写配置的初始化。

[核] 旧板使用内置 Codec，在单独的 ThreadX 任务上[成功完成 200 轮阻塞播放开关](../abi/audio_pcm_abi.md#blocking-board)，每轮提交 5 个 8 kHz 静音块。快速重开累计 7 次 `OpenFailed`，等待 160 ms 仍有失败，退避到 320 ms 后连续完成剩余 188 轮。第 20 至 200 轮每 20 轮的堆余量均为 1,759,424 B。末轮后 320 ms 至约 33.5 s 的各次采样均为 1,764,256 B，比首开前少 18,368 B。系统任务数从 185 增至 186。

[推] 首次使用后仍占用的共享池空间应计入运行预算。相同负载可先按 320 ms 安排重开，保留有限退避。[未] 最短可靠间隔、常驻开销的精确归属和停流后可安全进入 D2 的时间。

[核] 手册列出短帧主模式 8/16 kHz 组合，从模式标为开发中。两份快照的[内置音频路由](../abi/audio_pcm_abi.md#spk)均为模式 0、设备 1、校准 ID 0。[音量写入](../abi/audio_pcm_abi.md#volume)涉及共享缓冲与关中断等待，HAL 仅提供读取。[未] 外部 PCM 四线的实际驱动条件、模拟输出选择、PA、通话抢占、队列排空及录放质量。[推] 在独立工作线程试验阻塞读写。记录停流到硬件静止的时间，不能用关闭返回或某个事件代替。

[核] [#318 和 #319](../abi/audio_pcm_abi.md#tone) 有本地双频路径，共享状态和回调，取锁可能无限等待。#175 使用通话 AT 路径。[未] 安全可用的 AMR、MP3 或本地 TTS 导出。[推] 短提示音可先用[纯主机参考](../../tools/tests/fota_ab_probe/audio.rs)验证 8 kHz、320 B 单声道 S16LE 块。实板另验 SPK 路由、声压、关闭排空和睡眠电流。

## ③ 不封装的红线

<a id="fota"></a>

### 官方 FOTA 本地提交与 APP 独立安装边界

[核] 大表和小表都有下列六个跳板。#106 `0x06AD9C74` 是 `ql_ssl_ctx_set_opt`，不要按序号连续性计入升级。详见 [FOTA 与 APP 升级核查](../abi/fota_abi.md)，对照 [OSLO 能力第 7 节](../abi/oslo_capabilities.md) 与[启动 ABI](../abi/boot_abi.md)。

| [核] 导出 → 实现 | 行为 |
|---|---|
| #101 `ql_set_download_para` `0x06AD9C5C → 0x06A3A91C` | 拷贝 `0x13C` B 参数至全局，使用 `+0x12A` 字节作除数，不能用零填充参数探测 |
| #102 `ql_fota_init` `0x06AD9C60 → 0x06A3A26E` | 可建栈 `0x2000`、优先级 `0x61` 的任务 |
| #103 `ql_get_report_process` `0x06AD9C64 → 0x06A38B94` | 将 R0 存入全局 `0x06B3C310`，不可作无参进度查询 |
| #104 `ql_fota_image_verify` `0x06AD9C68 → 0x06A3A1DE` | 读 `QUEC_fota_pkg.bin` 的 `0x808` B 头，检查偏移 8 的 `0x464F5441`，遍历最多 32 项并读旧镜像比对 |
| #105 `ql_updater_fota_param` `0x06AD9C6C → 0x06A90BDA` | 可进入验签和参数写入。`ASROTA-F` 与两页 `WFRT` 位于 `[0xF50000,0xF53000)`，TRFU 描述项另在 `0xB60000`。请求重启是独立动作 |
| #107 `ql_fota_set_public_key` `0x06AD9C70 → 0x06A904B2` | 释放旧缓冲并把新公钥复制到全局，改变校验上下文 |

[核] 原包 `updater.bin`（162,417 B）含 `BSDIFF40`、`System_Adiff_Update_Image`、`DFOTA upgrade adiff`、`QUEC_fota_pkg.bin` 和 `ASROTA-F`。原 APP 的 [app_fota.py 与 app_fota_updater.py](../abi/qpy_onchip_abi.md) 是冻结模块，替换 QPY APP 后不可当作 OSLO 导出。已命名项未见 `app_fota`、独立 APP 安装、切槽、健康确认或回滚入口。#335…338 为共享 NOR 读、写、擦除与 4K 擦除。已核 APP 装载窗口是 Flash `[0xE70000,0xF00000)`，FBF 容器相邻块约束另为 `0x60000` B，`[0x8F0000,0xE70000)` 含保留分区和 TRFU。

[核] 实验性 [`fota`](hal_api.md#fota) 只实现 FDI 固定文件暂存、清理、#104 校验、#105 显式提交和独立的 #92 请求。两次回读比对可信清单 SHA-256，#104 与 #105 各限每次启动一次。[同底座差分输入](../abi/fota_abi.md#rust-dfota) 仅 APP 和对应 FBF 元数据变化。

[核] [独立 A/B 探针](../../tools/tests/fota_ab_probe/README.md)将版本与 NV 验收放进同一套固件，A 和 B 是两次构建标识。`bringup` 到 `os_demo` 的样本与这对构建不匹配。[旧板实测](../abi/fota_abi.md#ab-board)使用 5,216 B、8 B 对齐的 A → B 官方工具差分包。传输 16.328 s，校验 0.515 s、提交 0.484 s，#104 和 #105 均返回 0。以复位请求为起点，120 s 内未恢复 Port3，208.576 s 后重新枚举，229.610 s 后首次观测到 `PONG`。B 启动及再次软复位后，底座均为 BETA0905，NV 槽 A、代次 1 和哨兵原值均保留。

[推] 只在可独立恢复的授权样机上评估匹配的官方包。超时后保留现场，不自动重提。[未] UPTE 纯安装耗时、实际擦写分区、签名策略、其他 NV 与文件、崩溃槽和网口配置保留、冷启动、断电恢复及回滚。

[推] 不开放 #101…#103，仍缺任务退出、迟到报告及同名文件写入的同步保证。#104 不能代替发布认证。未取得对应 SKU 的授权包、目标分区清单与厂商恢复契约前，生产设备保持安装禁用。不用裸 `app.bin`、写标志、直接覆盖 APP 或自划 A/B 槽作能力探测。

### 其余红线

| [核] 依据 | [推] 决策 |
|---|---|
| 两表已知名称中无完整 HTTP/MQTT 客户端族。已有 [TCP 与 TLS](../net/tls_abi.md) | 不引入原厂 C HTTP/MQTT。应用层选有界缓冲的 Rust 协议实现，证书校验默认开启 |
| [RTC 闹钟后端](power_and_onchip_periph.md) `0x0738EC54/58/5C` 直接返回 0。#140 硬件版本、#192/193 网络信息也有返回 0 的桩 | 不发布假成功 API，不抢占内部 RTC 比较器，不宣称 RTC 定时冷启动 |
| [现有 rng](hal_api.md) 使用可重复的 PCG，硬件真熵来源[未] | 不实现 `CryptoRng`，不能用于密钥、认证挑战或安全随机数 |
| OSLO 总线、文件和网络调用可能调度或使用内部堆 | 不从 IRQ/HISR、关中断区或 panic 路径调用。禁止自动改默认 APN、写系统 NV、切 CFUN 或修改升级标志 |

## 分阶段验收清单

[核] 表中各项在线结果以对应试验的固件及负载为准。`DIAGLAB-1` 覆盖双线程诊断、#92 复位和阻塞播放。`SOAKLAB-1` 覆盖 NV 轮转、三种复位路径和 HTTPS。[推] 未覆盖项按以下条件补测。每个改动先过 [HAL 回归](hal_api.md)、feature 组合、五应用镜像检查和 IRQ1，比较各应用的镜像体积。真机逐项授权，记录底座、板号、起止状态和恢复结果。涉及断网、写介质、断电或复位的实验只用可本地恢复的测试板，失败不自动重试。标识、坐标、APN 和凭据不进仓库。

| 顺序与项目 | 离线结果或待验项 | 真机实测与后续条件 |
|---|---|---|
| 0A APN 读取 | [核] 模拟空、短、99 B、异常满 100 B、无尾零、NUL 后脏数据、旧缓冲和哨兵。写入语法与 profile 限制留给后续控制项 | [核] [激活前后](../net/net_abi.md#qiact-cid1)均返回 5 B，余部 95 B 全零。短切片只测试 Rust 拷贝层，不传给底座 |
| 0B UDP | [核] 对齐、端序、长度拒绝、短发、空包、残包清理与中途失败、EAGAIN/EINTR、超时、异步取消恢复、拒绝第 9 槽及释放后复用 | [核] [同步 DNS 三轮](../net/net_abi.md#43-udp-收发)为 61 B → `DatagramTooLarge(61)` → 61 B，第三包 ID、来源、问题均匹配。[未] 多块清理、异步取消后再收、空包、多来源、选项回读及负载下的丢包和堆余量 |
| 1A sys 只读 | [核] 两套 0…6 和未知值、固定字符串边界、#140 与 SN 编译反例、两份堆快照复算 | [核] [两次 SYS](hal_api.md#只读系统诊断) 的固件、型号、SN 长度 17 B、开关机原码 2/0 一致，堆余量 1,795,040 / 1,919,648 B。[核] [同一启动周期内 20 轮 TLS 的堆变化](../abi/oslo_capabilities.md#soak-tls)已记录。[未] 共享堆差额的来源 |
| 1A 在线健康诊断 | [核] 最小离线 ARM Release 探针实链四个入口，最大单帧 192 B，镜像 28/28（含 IRQ1、SDK1），ZIP 23/23，原包回环 22/22。主机覆盖指纹不匹配、非法上下文、栈界、填充值、堆计数变化和未知开机码 | [核] [两线程在线采样](../abi/oslo_capabilities.md#health-board)和 #92 复位后的开机判因通过。[核] [20 轮 TLS](../abi/oslo_capabilities.md#soak-tls) 中 `net_bg` 和主线程填充峰值为 3,556、3,740 B。[未] 并发高负载时的读数和中断延迟 |
| 1B 小区 | [核] 合成空、3、6、10、11 条，缺服务项、重复项、非零与未知 flag、服务优先和六个身份字段分别变化 | [核] `accept-demo` 两次 LTE 均为原始 1、flag 0 一条、服务 1、邻区 0、未知 0。[核] [SOAKLAB-1](../abi/oslo_capabilities.md#soak-tls) 同样只见一个服务项，LTE RSSI 为 −87 dBm。[未] 当前板未捕获重复服务项或非零 flag，邻区身份与去重仍需实测 |
| 2A PDP | [核] 模拟停止假成功、跨 tick 回绕、双栈仅一族在线、确认后激活和耗尽。[未] 多方共享 CID 的管理策略 | [核] COM15 单次激活已有 CID 1 后，APP #126 可见 IPv4 并完成 UDP 收发。[核] 本次独立探针用默认 APN 激活 IPv4 后完成 20 轮 HTTPS。[未] 未调用受控恢复接口。仍须独占测试 profile，核停拨确认、退避、重拨后地址与 DNS 及 TLS 恢复 |
| 2B APN 变更与 CFUN | [核] 核对 #200 的 NVRAM 请求及确认，模拟拒绝非法 APN 与两种射频模式。[未] #123 和 #143 的配置留存 | 分开测。先只读 CFUN。获准后仅在本地恢复就绪时测 4→1，确认重新注册。另用可恢复测试卡和厂商认可流程逐个改变配置，对比即时、热复位及冷启动读回并还原。不能恢复则不写 |
| 2C 复位和关机 | [核] 两种模式都通过整机控制入口编译，已核 ARM 跳板和外部 X1。[推] 应用须先确认落盘 | [核] [#92、Panic 和软件 WDT](../abi/eth_pm_abi.md#soak-reset) 后 Port3 均恢复，开机原因均为 2 `Reset`。[未] 具备物理上电条件后另测关机、电流及重新上电原因 |
| 3A 软件 CS | [核] 两版 Trait 绑定、操作顺序、空操作、引脚与总线错误、异步取消及再次选通前排空 | 接一颗已知只读 ID 的 SPI 器件，逻辑分析仪同时看脚 37、软件 CS 和 SCK。跨 32/256/1024 B 分块确认整笔只有一次有效选通，失败后 CS 恢复高 |
| 3B NV | [核] 版本与容量隔离、两档满载、坏头、断尾、超长、CRC、回退、同序冲突与写后验证，核对 ARM 函数栈帧 | [核] [独立键 `accp23`](hal_api.md#nv-v2-和显式-panic-转存) 两档满载 A:1 → B:2，四次保存含回读为 10.131…15.838 ms，同值未增长序号。[核] [512 B 满载 300 轮](#soak-nv)后破坏最新槽，重启回退至 A:299。[未] 卷余量及写前、写中、回读后断电恢复 |
| 3C 崩溃摘要 | [核] 防重入、坏 CRC、写后数据不符、存储失败、确认前复位、转存时原记录改变、重复调用和代次上限。ARM 镜像通过 P1 和 IRQ1 | [核] 一次受控 Rust Panic 后 `PAN1` 第 1 代跨热复位保留。专用 A:1 回读成功后标记已消费，第二次查询无待处理记录。[核] [第 2 代转存与回放](#soak-nv)通过，再经 WDT 复位仍保留 B:2。[未] NV 失败重试与确认前再次复位只做了主机模拟，不保证断电保留 |
| 4A UART 与 I²C | [核] UART2 正向构造、流控脚复借反例与已开拒绝模拟通过。CNHA 不构造 UART0 和 I²C1 | [未] UART2 确认 AT 不占用后用匹配电平的对端验 TX/RX、RTS 输入背压和 CTS 输出。UART0 只保留日志。CNHA 不驱动 143/144，其他板有明确 I²C1 引脚证明后才接已知器件只读 ID |
| 4B SPI1 与 PCM | [核] [共享引脚、录放队列和关闭行为](../abi/audio_pcm_abi.md)已核对。已验证外接录放排他占用四脚和 I²C0、句柄不可跨线程、整块检查、迟到回调和异步取消 | [未] 分板或分配置。SPI1 先验 25↔24 再测 26/27。PCM 先量同步、位时钟和方向，再接 codec 做短帧录放，记录停流和迟到回调的时序。无时序资料不接负载 |
| 4C RMII | [核] [主机模拟](../../tools/tests/eth_host.rs)覆盖禁用、指针、ID、忙和超时、注册与路由、主备校验。[ARM 探针](../../tools/tests/eth_entry.rs)保留控制路径，独立构建和预检 | [未] 核实启动配置后测电平、复位与 REF_CLK，解码 PHYAD 和 ID。隔离 LAN 验证中断、拔插、静态地址、双向收发及 4G/RNDIS 路由 |
| 4D 内置 Codec | [核] 实板所用独立固件最大单帧 296 B，镜像 28/28（含 IRQ1、SDK1、X1），ZIP 23/23，原包回环 22/22 | [核] [200 轮静音写块与开关](../abi/audio_pcm_abi.md#blocking-board)，未见堆余量持续下降。[未] 实际出声、尾音排空、D2、电流和通话抢占 |
| 5 更新与其余红线 | [核] [本地提交](../abi/fota_abi.md#local-fota) 已覆盖主机模拟、ARM 契约和独立镜像。[推] 审核厂商包、SKU、恢复协议与拒绝条件 | [未] 当前不做安装、擦写或空桩探测。厂商文档和救援链闭合后另立专项，在专用板验证正常升级、断电恢复、旧版拒绝与失败回退。其余红线无在线验收入口 |
