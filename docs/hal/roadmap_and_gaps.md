# BETA0905 工业物联网 HAL 能力与缺口

适用范围为 EC200A-CNHA、BETA0002 包的 BETA0905 底座、[ec200a-hal](../../crates/ec200a-hal/src/lib.rs)。[核] 指可复查的指令、源码、手册或既有样本，注明证据来源。[推] 指工程判断、拟议接口和验收设计。[未] 指尚无证据支持的能力。以下没有新增实机调用。

**[核] P0 的默认 APN 安全读取和 UDP 整包边界、P1 的只读系统诊断和 LTE 去重视图已实现并通过离线测试。** [未] 新接口的实网行为和标识读回仍待实板验证。[推] 断网恢复前先采集复位原因、堆余量和小区快照。配置掉电恢复和 APP 安装分开立项。

| 分类 | [推] 范围与交付条件 |
|---|---|
| ① 近期封装 | 已实现 [APN 读取](#cellular)、[UDP 包边界](#udp)、[小区视图](#服务小区与邻区)、[只读 sys](#sys)。PDP 控制另行评估。按需增加[同步软件 CS](#spi-device)、[分档 NV 和下次启动导出的崩溃摘要](#nv-扩容与跨复位记录)。射频与整机控制单独授权 |
| ② 随板选配 | [UART 和备用总线](#board)先验证端口归属。仅为确定的 PHY 或音频设计引入 [RMII](#rmii-和-phy)、[PCM](#audio-与-pcm)。UART0 和 I²C1 留作板型约束 |
| ③ 不提供安全封装 | [裸 NOR 自更新](#fota)、[原厂 C HTTP/MQTT、空桩和非真熵 CryptoRng](#其余红线)、故障现场直接写文件、隐藏的持久写和自动切射频 |

[分阶段验收清单](#分阶段验收清单)按风险和依赖顺序列出每项的主机测试与最小实板验证。

## 核对口径

- [核] 将原包 `FALCON_CP_MIFI_TX_lzma.bin`（6,111,232 B，SHA-256 `06e5d5963ae19e43ee8b9da9cfe9ef394b138f0f76f83a00868477d0e40b82bc`）六流离线解压，与 IDA 输入 p0…p5 逐段比对相同。按序拼接 SHA-256 为 `fa51c4e6b3f143699481728a433ca448701cc6d52a69dd252b8570f9ea66b8c2`。只读查看已有 IDA 工作副本，用 Thumb 原始指令复核参数寄存器、栈、跳板和返回值。下文 `#n` 指 [OSLO CSV](../abi/oslo_exports.csv) 的 idx，代码地址取偶地址，函数指针保留 Thumb 位。
- [核] `0x06BF4898` 起 474 对小端 `(hash,fn)`，`0x06BF5768` 另有一对。`u16[0x06BF41B4]` 从文件的 0 变为运行态 1。按[查表规则](../abi/oslo_exports.md)复算 439 个已知名全部匹配，余 36 个未命名。[QPY CSV](../abi/ql_symbols.csv) 的 idx 是 APP 懒绑定序号，其 `oslo_addr` 为奇地址。逐名、逐指针对上 271/271。小表未引用的导出也可有真实实现，如 PCM。
- [核] 样本 A、B 依次为已有 `real_ramdump_20261227`、`rust_ramdump_20261227`。DDR 基址 `0x06000000`，33,554,428 B，DTCM 基址 `0xB0020000`，32,768 B。对运行期已排序的表按**含重复次数**的二元组核对，各 475/475 相同，逐个入口前 32 B 也各 475/475 相同。p0、p1、p2、p4 全段相同。p3 每份各有 36 B 差异，位于 `0x06985DC9..0x06986ADE` 内。p5 的低地址复制源前 `0xD6BC` B 相同，表和可写状态另核。[未] 入口吻合不能证明路径已运行、外设引出或未来版本兼容。
- [推] RAM 地址只用于复核证据。产品走已核实的版本和导出，拒绝未知底座。遵守 `no_std`、APP 零 `alloc` 和 [IRQ1](../../AGENTS.md) 约束，可能调度的 FFI 仅在开中断的普通任务调用。短临界区只搬移本地状态。OSLO 堆、线程栈、网络缓冲仍要单独计量。已实现的接口以 [HAL 指南](hal_api.md) 为准，其余拟议接口仍为草案。默认 feature 保持空。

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
| 手动拨号 | #123 `0x06AB59A4`，`(cid,ip,apn,user,pass,auth)`，CID 1…8，IP 0/1/2 对应 v4/v6/双栈，认证 0…3。队列消息 2 经 `0x06AB54C0 → 0x06AB4EF8 → 0x06AB496E`，通常同步等待 | HAL 的 `sim_id` 在此索引数据 profile，不代表八个 SIM 卡槽。引入 `Cid`、`IpFamily` 和验证过的 `Profile`。凭据不进日志或 Debug |
| 停止、查询 | #124 `0x06AB5E5E` 的 `(cid,ip)` 投递消息 3。`0x06AB5EB8` 分配失败时 `0x06AB5F08 → 0x06AB5FB8` 可未投递却返回 0。#126 `0x06AB587E` 的 `(cid,ip,out84)` 返回两族状态与地址 | `stop_checked(self,deadline)` 用原 CID 和族，必须回查目标族 inactive。超时保留“状态未知”，不可凭返回码就立即重拨 |
| 自动连接与事件 | #125 `0x06AB5FBC` 写上述 RAM 槽首字节，`0xff` 在此遍历全部八槽。#127 只有一个回调位置，#129 改全局异步模式 | 禁用通配 CID，复用现有事件入口。单一管理任务决定用 OSLO 自动重连还是 APP 退避，不能两者抢跑 |
| 飞行模式 | #141 `0x06AC9F80`，`get_modem_fun(&mut u32)` 发 `AT+CFUN?`。#143 `0x06AC9FE0`，`set_modem_fun(fun,rst)` 发 `AT+CFUN=%d,%d`，超时参数 120，0 成功、1 失败。手册定义 0 最小功能并关 SIM、1 全功能、4 关 RF 保留 SIM | `net` 先给 `radio_state()`，未知值原样保留。拟设 `radio-control` 仅允许有本地恢复定时器的 `4 → 1`，限制 `rst=0`。[未] `rst=1` 的复位范围、配置留存和无网络恢复时间 |

**[核] 默认 APN 的 #200 成功配置路径会请求写 NVRAM。** [未] #123 的 profile 变更是否以同一方式持久化。两条路径需独立验收。

- [核] #200 在 `0x06AB38CE…38D4` 固定拷 11 B 前缀 `AT*CGDFLT=1`。描述表 `0x06B235E0 → 0x065B084C`，`0x065B08D0…08DC` 从第一个参数取模式到结构首字节，`0x065B0980` 解析 APN 时传 99。`0x065B0D08 → 0x066113F4` 搬移 `0x90` B，经 `0x0662BA9E → 0x067900A6` 送组 7 的 `0xAA`，读侧为 `0xAC`。A/B 的组句柄 `u32[0x06CD0FA4]` 均为 `0x10000007`。
- [核] 请求表 `0x06B2FC84` 把 `0xAA` 指到 `0x06827728`。它在 `0x06827766…7772` 保留首字节，在 `0x068277C8…77E0` 搬移 APN，`0x06827B60…7B84` 发 `0x90F3B`（149 B）。消息分派从 `0x06865944` 依次减 `0x90253、0x3FB、0x2EF、0x4DE、0x117、2`，余 7。`0x06866A38` 的 TBH 第 7 项（从 0 起）转 `0x068678F8 → 0x060231CE`。
- [核] `0x0602334C…3360` 处理 APN。`0x06023420` 更新运行副本后，`0x06023424…3444` **仅在模式为 1** 时设待确认位 `+0xF9`、更新 `0x06C42AEC` 并调用 `0x0601E90A`。后者封装消息 `0x90A03`，记录号 `0x2D10`，复制 `0x384` B。名称表 `0x06BF4500/4504` 可见 `NRAM2_APN_PDN_LIST_DATA / ApnPdnConfigNvm_ts`。
- [核] 写确认 `0x0601FCD0` 检查 status 与 wasWrittenOk，断言串 `0x0624CCB0` 明示 `anrmWriteDataCnf_p`、`NVRAM_OK`。`0x0601FD06…FD2E` 按 `0x2D10` 和待确认位回调 `0x0601F9B0`，发 `0x90F3C`。表 `0x06B2FEB4` 指向 `0x06827DA6`，核对原请求 `0xAA` 并回 `0xAB`。`0x06610A30` 的“相同则不保存”日志属于另一条 PPP 判同分支，不能据此把 #200 当作 RAM 开关。
- [核] A、B 均可复核上述请求表、确认表及名称指针，运行副本 `0x06C42768` 和待写副本 `0x06C42AEC` 在各自快照内的 900 B 相同。[未] 不能用两段 RAM 相同证明已成功落盘。
- [核] 即便未主动调 #200，#123 也有配置副作用。`0x06AB420E` 比对配置成功后，栈内标志 `+0x1B0` 为 1 或 2 可经 `0x06AB4C88` 设置 `QICSGP`。CID 1 且该标志为 1 时，`0x06AB4CA6…4CB2` 置另一个标志 `+0x1B6`。后者和注册状态检查通过时，`0x06AB4D12/4D72` 可先后请求 **CFUN 4、1**，中间 `0x06AB4D54…4D62` 循环等待退网。固件日志格式可包含 APN、用户名和密码。
- [核] `QICSGP` 描述表 `0x06B25660 → 0x06A16BB4`，`0x06A16CFC…6D0C` 有 APN 长度 64 和逗号检查。`0x06A16E3A → 0x06A89576 → 0x06A692E6` 入队，消息 1 经 `0x06A690DA → 0x06A8B246 → 0x06A89BF8` 处理 `CGDCONT`、`AUTHREQ` 并更新缓存。当前 HAL 拷贝上限 127/63/63 B，未覆盖该语法。
- [推] 将 #200 列为显式持久写。#123 按可能持久化、可能中断共享链路处理。默认只读，参数逐字段限长、限制字符集，拒绝内嵌 NUL、CR/LF、引号、逗号。只允许审批过的 profile，不能默认把空 APN 当“原配置不动”。[未] 物理 NV 文件、介质提交时刻、同值写抑制及冷启动保持。写请求与确认协议不能证明每次都有物理擦写。

[核] 当前 `start_data_call_auth` 以 v4 active 判断成功，首查后最多再查 20 次、每次间隔 50 ms，`DataCall::stop(self)` 固定传 IPv4。该轮询时长不含同步拨号本身。[推] `net` 先实现 `PdpState`、`query(cid,family)` 与经确认的手动停启。先确认 RNDIS、默认路由和 CID 1 的归属，停新请求、排空并释放 socket，再停止 PDP 并回查。重连前看 SIM、注册和 profile，限定退避、总次数与恢复窗口。上线后重新取地址、DNS 并重建 TLS。回调只入已有事件环，丢事件后主动查询。阻塞 FFI 放独立任务，外层 deadline 不能取消已在运行的底座调用。[未] 纯 IPv6 及多 CID 并发恢复。

### 服务小区与邻区

[核] [现有诊断](../../crates/ec200a-hal/src/net/cellular/diagnostics.rs) 已提供 `operator_name`、`cell_info`、`lte()`、`serving_lte()`。#184 `0x06AB1F40` 读 74 B 缓存，十进制偏移 0/33/66/70 为长名、短名、MCC、MNC。#189 `0x06AB217E` 清双缓存和 `0x06BDF27C` 完成位，发 `QCELL?` 并等待，拷 `0x06F11374 + 1024*s`。两者各只收一个输出指针，s 由底座选。查询要串行，使用 4 B 对齐的 1024 B 输出，不能传 QPY 缩减视图。详见[片内接口 第 4 节](../abi/qpy_onchip_abi.md)。

| [核] 制式 | present/count/data，十六进制 | 条长 | 记录内偏移，十六进制 |
|---|---|---|---|
| GSM | 000/004/008 | 32 B | 00 flag、04 CID、08 MCC、0C MNC、10 LAC、14 ARFCN、18 BSIC、1C RSSI |
| UMTS | 148/14C/150 | 36 B | 00 flag、04 CID、08 LICD、0C MCC、10 MNC、14 LAC、18 UARFCN、1C PSC、20 RSSI |
| LTE | 2B8/2BC/2C0 | 32 B | 00 flag、04 ECI、08 MCC、0C MNC、10 TAC、14 PCI、18 EARFCN、1C strength i32 |

[核] 每段最多 10 条。`0x06AB31D0…325E` 写 LTE 服务项，`0x06AB3268…33DA` 写邻区。flag 0 表示服务项，手册将 1/2/3 分为邻区、同频、异频。A、B 样本的 s=0 缓存 LTE present/count 分别是 **1/6、1/3**，所有 flag 都是 0，各份内 ECI 至 EARFCN 的身份字段只有一组。`serving_lte()` 兼容返回首条 flag 0。QPY 的末列 RSRQ 从强度推算，独立信号走 [#188](../net/cellular_abi.md)。

[核] P1 的 [LTE 视图](../net/cellular_abi.md#lte-服务项与邻区的计数口径) 在校验 present/count 后，以 ECI、MCC、MNC、TAC、PCI、EARFCN 判重。`serving_cells_lte()` 枚举服务身份，`neighbors_lte()` 仅收 flag 1…3 且排除全部服务身份，`lte()` 保留原始项与未知 flag。`CELL` 显示原始 LTE 数量及去重后的已知邻区数，不使用 `count−1`。

[推] MCC/MNC 用 #184 核对进制和前导零，LTE 的 TAC 与 2G/3G LAC 分列，位置数据默认脱敏。[未] 两份缓存不能证明采样时间、非零邻区覆盖或本机支持 GSM/UMTS 接入。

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

[核] A、B 都是 `20 00 00 00`（十六进制），按上述路径均为 **2/0**。[既有软件 WDT 实测](power_and_onchip_periph.md)也得到 2/0。两套枚举均保留 `Unknown(i32)`，包括 `Unknown(0)`。[推] 结合启动序号、心跳和上次故障记录判因。[未] 不能仅凭 2/0 区分 WDT、主动软件复位和其他复位源。

**[核] OSLO 堆余量可以独立复算。** #23 `ql_rtos_get_free_heap_size() -> u32` 经 `0x06A53F10 → 0x06A72950 → 0x1211`。结合[p5 低地址复制](../net/net_firewall_abi.md)，运行偶地址 `0x1210` 对应源 `0x06B04168`，转 `0x06B0414E`。读 DTCM 的 `u32[0xB00200F0]`，空或对象首字不等于 `0x48287997` 时返回 0，否则读取下表两字段作差。

| [核] 既有快照 | 对象地址，首字匹配 | +0x72C | +0x730 | 复算剩余 B |
|---|---|---:|---:|---:|
| A | `0x06FD5000` | 3,518,460 | 1,777,500 | 1,740,960 |
| B | `0x06FD5000` | 3,518,460 | 1,943,068 | 1,575,392 |

[核] `sys::heap_free()` 通过 #23 取读数，保留原始 0 的歧义。`net::tls::oslo_free_heap()` 兼容转调。[推] 限于该池当前计数，不能用作最大连续分配量、线程栈余量、APP 链接区空闲或泄漏诊断的唯一依据。不同快照间的差额不能直接归到某个 APP。

| [核] 标识查询 | 输出契约与局限 |
|---|---|
| #135 `0x06AC9EEA`、#136 `0x06AC9F0C`、#137 `0x06AC9F34` | `(dst,cap)`，容量须严格大于字符串长度，成功返回 0，只复制内容。分别为固件、型号 `EC200A`、SN。A/B 的 `0x06B39A00` 均为 `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905` |
| #142 `0x06AC9FC0`、#140 `0x06AC9F7C` | product ID 复制 `Quectel`，截断也返回 0。HW version 为 `00 20 70 47`，直接返回 0，不填输出 |
| #134、#137 | IMEI 和 SN 属于设备身份。已知导出里未定位到独立的硅片 UID 读取契约。[未] 不以串号、产品名或 HW version 桩代替芯片唯一标识 |

[核] `sys` 默认可用，按引用链接。`firmware_version()`、`model()`、`serial_number()` 返回 `Result<DeviceText, sys::Error>`。内部预清零 64 B，空或无尾零则拒绝。只通过 `as_bytes()` 暴露内容。SN 属敏感数据，按需查询，不自动记录。编译反例检查 #140 缺席及 `DeviceText` 不支持直接 Debug 输出。

[核] #91 `ql_power_down(mode: u32)` 在 `0x06AB6450` 通知事件 14，0 直达 `0x0683FE14`，非零时有条件先做 CFUN0，再 `0x06A8644E(1)` 后关机。#92 `ql_power_reset()` 在 `0x06AB64A2` 通知事件 15，有条件做 CFUN0，再经 `0x06666580 → 0x06A8644E(1) → 0x0683FD6A`，无 mode 参数。[推] 拟增 `power-control`，仅显式 `reset(ShutdownReady)`、`power_off(ShutdownReady)`，关机限原厂默认模式 1。凭证由应用在停止新事务、持久化读回、关闭文件、排空通信后交出。调用后不依赖返回，异常返回进入安全等待。与[下载入口](../../crates/ec200a-hal/src/download.rs)隔离，不写下载标记。没有物理重新供电路径时禁用关机。

<a id="spi-device"></a>

### 同步 SpiDevice 与软件片选

[核] `periph` 已有 [SpiBus](../../crates/ec200a-hal/src/spi.rs)、[Output](../../crates/ec200a-hal/src/gpio.rs)、[DelayNs](../../crates/ec200a-hal/src/delay.rs)。`Spi0` 消耗 CLK 40、MOSI 38、MISO 39 和 **CS 37 / GPIO11** 四个令牌。#292 port 0 进入 `0x06ADC5DA` 配置整组复用。#293…295 是阻塞读写。HAL 同步 transfer 和原地交换分 32 B，纯读写可直接交 FFI，异步 [worker](../../crates/ec200a-hal/src/worker.rs) 分 256 B，底座默认 DMA 还有 1024 B 分块。未见独立的硬件 CS 禁用、跨调用保持或 release 导出。已有 SPI0 环回只验数据和取消后排空，CS、CLK 未接仪器。

- [推] **可以另用 GPIO 作主动低软件 CS，脚 37 仍随总线占用并在板上悬空。** 每颗从设备单独接已核准的空闲输出，外部上拉到匹配的 IO 域，上电默认不选中。37 不得并联软件 CS、接另一个有效从机或重新发放为 GPIO。已有板若将 37 接从机，先查原理图和分块间的 CS 波形。
- [推] 首选在应用验证 `embedded-hal-bus::spi::ExclusiveDevice::new(bus,cs,delay)` 与 `embedded_hal::spi::SpiDevice<u8>`。本地未缓存该包，本轮未加依赖。多设备单任务可评估 `RefCellDevice`，跨任务用普通互斥锁覆盖整笔事务。禁用会将整个 OSLO 调用放入关中断区的 `CriticalSectionDevice`。
- [推] 若需自带适配器，`periph` 下 `SoftCsDevice<B,CS,D>` 在总线锁内拉低 CS，逐项执行 Operation，延时前先 flush，最后 flush，任何可返回错误均尝试拉高并解锁，保留总线和片选错误。`Delay` 以 5 ms tick 向上取整，失败会 panic。[未] 微秒级时序、期间允许的最长停钟、panic 后 CS 状态均无保证。异步 future 取消后 worker 仍可能在跑，先解决排空与 CS 所有权再做异步 Device。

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
- [未] FDI 到 FS_U 的物理映射、`U:\` 盘符语义、剩余可写字节、文件元数据与回收开销、耐久度、断电时两槽是否独立均未闭合。原厂头高字节 `0x55` 和一次刷后保留都不能证明卷归属。不能将 704 KiB 当作可用配额，也不能把 #74 当作内置 NV 空间查询。
- [推] 保持 `periph` feature 下的 `fs` 模块，保留 v1 读写和 128 B 默认值。设计 `NvStore<'fs, const N: usize = 128>`，v2 用完整小端 u16 长度、独立键和版本，明确每键的容量。先放行 512/1024，2 KiB 和 4 KiB 按板上余量再验证。4096 B 载荷的正文已超过私有包装的 4096 B，单文件也超过一块，不能声称单块原子提交。
- [推] `load_into(out, scratch)`、`save_from(data, scratch)` 传入独占静态工作区，显式验长。按 `N+25` 留探测区，另留 `N+24` 比较区，4 KiB 档至少 8241 B 暂存，另计输出和 OSLO 分配。避免多个大 Record 同时压栈，也避免依赖未稳定的泛型数组长度运算。损坏头触发的 OSLO 分配不受调用端小缓冲约束，需核同一路径的长度预检能力。
- [推] 沿用两种预填值、尾哨兵、完整 CRC、序号不回绕和同序冲突拒写。只覆盖非活动槽，写后复读逐字节比对，未知 I/O 错误停止，下一次先重扫。迁移读回 v2 后继续保留 v1 供回退。合并频繁更新，限写频率。A/B 能容忍单槽损坏，[未] 尚不能保证断电、卷级损坏或介质耗尽后的提交。

**[推] panic 时只留短摘要，下次启动再持久化。**

[核] [当前 panic handler](../../crates/ec200a-rt/src/lib.rs) 为 `bkpt` 循环，不调用 OSLO。[可选 crash](../../crates/ec200a-rt/src/crash.rs) 处理底座异常与 ASSERT，在 `[0x07C7F200,0x07C7F3A4)` 使用 420 B。格式含 `CRSH`、长度、旋转异或校验、generation、19 字帧、文本长度、256 B 文本、16 个栈字和有效标志，完成后清 14 条缓存线并 DSB。A、B 样本该段逐字节相同，校验有效、generation 2、文本长 75 B。[未] 不能归因于这两次采集或某次 Rust panic。[热复位记录](../tooling/dev_debug_toolchain.md)不覆盖所有复位方式和掉电。

[推] 由 `ec200a-rt` 可选 `panic-record` 复用已划定范围和记录读写规则，与现有 `crash` 共用单一写者协议。用一次原子抢占防重入，固定字段保存来源、构建标识、文件标识和行号，先使旧记录无效，再完成校验与缓存同步。不得伪造异常帧。防止后续 BKPT/ASSERT 覆盖首因。故障路径不格式化任意对象，不分配、不等待、不拿锁、不调 RTOS、FS、串口或复位 FFI。可能已关中断、栈耗尽或持有 FS 锁。下次正常任务用 `last_fault()` 查验，按构建标识与代次去重，仅在显式启用持久化且写后复读成功时 `ack_fault()`。失败保留 RAM，限制重启循环写放大。[未] 立即掉电不保，邻接 RAM 无分配保证，不能替代[原厂完整 Dump](../tooling/dev_debug_toolchain.md)。

<a id="board"></a>

## ② 按板型和物料启用的外设

[核] 下表脚号为**模组物理脚**，GPIO 号为 [HAL 令牌](../../crates/ec200a-hal/src/peripherals.rs) 对应的逻辑号。参见[引脚与总线](pinout_periph.md)。同一个控制器可有不同的 QPY 编号、ql 端口号和硬件实例。

| 通道 | [核] 导出和物理冲突 | [推] 画板及 API 决策 |
|---|---|---|
| UART0 | #42…48 提供 open/close、DCB、读写和回调，#49/50 为 FIFO、扩展回调，#52 查 RX 长度。port 0 是调试口，RX 11、TX 12。open 特判关底座日志，close 恢复，另有 #332/333 日志开关 | 预留调试测试点，不做通用串口令牌，不接生产总线或回环 |
| UART2 | `periph` 已有 `Uart2`，port 2 主 UART/AT，TX 67 GPIO14、RX 68 GPIO8。RTS 65 GPIO18、CTS 64 GPIO19。DTR 66 与 UART1 RX 共脚。`new_with_flow` 只多接一个 bool，未占有流控脚 | 先明确 AT 归属，再用 `Uart::new_with_rts_cts(bus,tx,rx,rts,cts,baud)` 消耗额外令牌。禁用无流控脚的 flow=true 路径。[未] 当前板 AT 释放、流控方向实测与 DTR 行为 |
| I²C1 | #296 `0x06AD953A` 在检查端口前先索引 `0x06BF4134`，两项 `0xD4011000 / 0xD4010800`。port 1 写 pad 10/11。#297/298 读写族、#299/300 扩展写和延迟读。CNHA 手册脚 143/144 为 GRFC2/1，V1 表才列 I²C1 | 本 SKU 不发 I²C1 令牌，不探测 GRFC。用 I²C0 SCL 41、SDA 42 和外部 1.8 V 上拉。新 SKU 须先证实引出 |
| SPI1 | `periph` 已有 `Spi1`。#292 `0x06AD9E74` 的 port **2** 转 `0x06ADC7E4`，SSP1 `0xD401B800`。port 1 另转 SSP2。#293…295 沿用全双工、写、读。26 CS / GPIO2 / PCM_SYNC，27 CLK / GPIO1 / PCM_CLK，25 MOSI / GPIO4 / PCM_DOUT，24 MISO / GPIO3 / PCM_DIN | 固定 SPI1 或外部 PCM，互斥消费四脚。不能用只释放 Rust 借用来保证 OSLO 还原复用。GNSS 衍生板还要复查 26/27 |

[核] **UART1/2 的基址有运行期交叉证据。** #46 `0x06A55292` 在 `0x06A55298` 保存 port，`0x06A55308…530A` 按 `0x06C03C10 + 4*port` 取数，p3 `0x06839B4C` 也引用此表。A、B 的前三个字依次为 `0xD4017000 / 0xD4018000 / 0xD4036000`，对应 UART0/1/2。UART1 TX 63、RX 66 已有环回实测。USB Port3 是虚拟通道。[推] 只用导出驱动，不以基址表代替设备所有权。

### RMII 和 PHY

[核] [以太网 ABI](../abi/eth_pm_abi.md) 的 #430…442 在两张 CSV 都有对应项。#430 `0x06ADB0DE` 注册 MAC、IP、掩码和网关，涉及 PHY 配置和默认路由。#431…436 为地址、DNS、up/down、DHCP、IP 快照，#437 会改默认网卡及 profile 关联，#438 销毁，#439 查链路。#440 给字节计数，#441 节点表语义[未]。#442 调 `0x06858F0E` 修改 PHY 扩展寄存器 `0x2027` bit15，与 OSLO 睡眠投票独立。netif 变更经 TCP/IP 回调投递，调用返回后要另查状态。

- [核] 脚 73 RX1、74 RX_CTL、75 REF_CLK、76 RX0、77 TX0、78 TX1、81 TX_CTL、120 INT、121 MDIO、122 MDC。**119 RST_N 固定 1.8 V，启动成功前禁上拉**。`0x06858618` 设 PHY 地址 0，`0x068589DA` 检查 ID 低 12 位，MotorComm 分支接收 `0x118/0x11A/0x128`，另有 JL1101 家族判断。YT8522H 的 `0x928` 不匹配。
- [推] 有线网板优先 YT8512H、PHYAD=0，复核时钟方向、MDIO 上拉和复位时序。底座清 `0xD401E804` bit2，按手册默认推测数据域 3.3 V。[未] 具体位编码、实板电压和启动时 netif 生命周期仍需测量。暂拟 `ethernet = [net,periph]`，独占 `RmiiPins`，先做 `link()`、`ip_config()`，确认已注册再查询。`register`、默认路由、DHCP、NAT 分开评审，隔离现有 4G/RNDIS。

### Audio 与 PCM

[核] #311…317 均在大表，未出现在 QPY 的 271 项中。#311 `ql_pcm_open(cfg,flags)` 在 `0x06ADA9E2` 申请清零的 32 B 对象，读三字配置。flags bit2 选择 `0x067806EE` 录音路径，否则到 `0x06782AD6` 播放路径，失败可返回空指针。#312 `0x06ADAB2C` 读回实际长度，#313 `0x06ADAAEE` 写入取 `len & !1`，错误可返回 −1。#314 `0x06ADAA92` 关闭释放。#317 `0x06ADAB6C` 要求已打开且 bit3 有效才转交播放回调。#315/316 调音量，#321 管通话静音，另有独立的语音呼叫导出。

[未] 内部音频路径能否驱动外部 PCM 四线、cfg 三字的全部枚举、采样率、声道、回调执行环境与撤销同步、通话抢占和模拟音频脚 123…126/140 的实际路由均未闭合。[推] 外接 codec 板先预留相应资源。拟设 `audio`，区分 `Capture`、`Playback` 句柄，拒绝奇长度，静态缓冲和回调在 close 确认排空后才能复用。外部 PCM 必须与 SPI1 共用同一组排他令牌。在生命周期查清前不发布安全回调接口。

## ③ 不封装的红线

<a id="fota"></a>

### FOTA 有真实更新路径，APP 独立安装仍缺契约

[核] 大表和小表都有下列六个跳板。#106 `0x06AD9C74` 是 `ql_ssl_ctx_set_opt`，不要按序号连续性计入升级。对照 [OSLO 能力第 7 节](../abi/oslo_capabilities.md) 与[启动 ABI](../abi/boot_abi.md)。

| [核] 导出 → 实现 | 行为 |
|---|---|
| #101 `ql_set_download_para` `0x06AD9C5C → 0x06A3A91C` | 拷贝 `0x13C` B 参数至全局，使用 `+0x12A` 字节作除数，不能用零填充参数探测 |
| #102 `ql_fota_init` `0x06AD9C60 → 0x06A3A26E` | 可建栈 `0x2000`、优先级 `0x61` 的任务 |
| #103 `ql_get_report_process` `0x06AD9C64 → 0x06A38B94` | 将 R0 存入全局 `0x06B3C310`，不可作无参进度查询 |
| #104 `ql_fota_image_verify` `0x06AD9C68 → 0x06A3A1DE` | 读 `QUEC_fota_pkg.bin` 的 `0x808` B 头，检查偏移 8 的 `0x464F5441`，遍历最多 32 项并读旧镜像比对 |
| #105 `ql_updater_fota_param` `0x06AD9C6C → 0x06A90BDA` | 可进入验签及 `ASROTA-F` 标志流程。TRFU 在 Flash 偏移 `0xB60000`，工作区 `0x3000` B。`0x06A91128/114A/1176` 有擦、写、读回 |
| #107 `ql_fota_set_public_key` `0x06AD9C70 → 0x06A904B2` | 释放旧缓冲并把新公钥复制到全局，改变校验上下文 |

[核] 原包 `updater.bin`（162,417 B）含 `BSDIFF40`、`System_Adiff_Update_Image`、`DFOTA upgrade adiff`、`QUEC_fota_pkg.bin` 和 `ASROTA-F`。原 APP 的 [app_fota.py 与 app_fota_updater.py](../abi/qpy_onchip_abi.md) 是冻结模块，替换 QPY APP 后不可当作 OSLO 导出。已命名项未见 `app_fota`、独立 APP 安装、切槽、健康确认或回滚入口。#335…338 为共享 NOR 读、写、擦除与 4K 擦除。已核 APP 装载窗口是 Flash `[0xE70000,0xF00000)`，FBF 容器相邻块约束另为 `0x60000` B，`[0x8F0000,0xE70000)` 含保留分区和 TRFU。

[推] 厂商差分更新有实际执行代码，#104 只做包和旧镜像检查不能替代发布认证。产品层可先做限长下载、机型/版本核对、发布认证和防回滚策略，安装保持禁用。[未] 没有证据限定只能升级主固件，也没有证据支持裸 `app.bin`、单 APP 官方包、第二可启动槽或断电恢复。须先取得对应 SKU 的授权包、目标分区清单与厂商恢复契约。禁止以写标志、直接覆盖 APP 或自划 A/B 槽作能力探测。

### 其余红线

| [核] 依据 | [推] 决策 |
|---|---|
| 两表已知名称中无完整 HTTP/MQTT 客户端族。已有 [TCP 与 TLS](../net/tls_abi.md) | 不引入原厂 C HTTP/MQTT。应用层选有界缓冲的 Rust 协议实现，证书校验默认开启 |
| [RTC 闹钟后端](power_and_onchip_periph.md) `0x0738EC54/58/5C` 直接返回 0。#140 硬件版本、#192/193 网络信息也有返回 0 的桩 | 不发布假成功 API，不抢占内部 RTC 比较器，不宣称 RTC 定时冷启动 |
| [现有 rng](hal_api.md) 使用可重复的 PCG，硬件真熵来源[未] | 不实现 `CryptoRng`，不能用于密钥、认证挑战或安全随机数 |
| OSLO 总线、文件和网络调用可能调度或使用内部堆 | 不从 IRQ/HISR、关中断区或 panic 路径调用。禁止自动改默认 APN、写系统 NV、切 CFUN 或修改升级标志 |

## 分阶段验收清单

[推] 以下是后续准入条件，**本轮未执行任何在线项目**。每个改动先过 [HAL 回归](hal_api.md)、feature 组合、五应用镜像检查和 IRQ1，比较未启用 feature 的镜像体积。真机逐项授权，记录底座、板号、起止状态和恢复结果。涉及断网、写介质、断电或复位的实验只用可本地恢复的测试板，失败不自动重试。标识、坐标、APN 和凭据不进仓库。

| 顺序与项目 | 离线结果或待验项 | [推] 最小真机验收和通过条件 |
|---|---|---|
| 0A APN 读取 | [核] 模拟空、短、99 B、异常满 100 B、无尾零、NUL 后脏数据、旧缓冲和哨兵。写入语法与 profile 限制留给后续控制项 | 只读查询两次，用固定内部缓冲复核长度与尾部。短切片只测试已修复的 Rust 拷贝层，不把它传给底座 |
| 0B UDP | [核] 对齐、端序、长度拒绝、短发、空包、残包清理与中途失败、EAGAIN/EINTR、超时、异步取消恢复、拒绝第 9 槽及释放后复用 | 受控对端同步/异步各发带序号的两包，含等长、略超接收缓冲、零长及不同来源。比较首次 FIONREAD、读后剩余与第二包来源。验证选项回读、取消后再收、限速递增的丢包和堆余量。禁止发送越过 ABI 上限的包 |
| 1A sys 只读 | [核] 两套 0…6 和未知值、固定字符串边界、#140 与 SN 编译反例、两份堆快照复算 | 对照启动日志、版本、型号和原因，观察建立与释放一次连接前后的堆计数，SN 默认不输出 |
| 1B 小区 | [核] 合成空、3、6、10、11 条，缺服务项、重复项、非零与未知 flag、服务优先和六个身份字段分别变化 | 串行查运营商、注册、信号和两次小区快照。对照服务 ECI/TAC/PCI，只有实收非零 flag 才验相应邻区分支 |
| 2A PDP | 模拟停止假成功、状态迟到、双栈仅一族在线、掉事件、退避到期和共享 CID 拒绝 | 独占测试 profile，先原配置回查，停业务后只做一次停启，确认 inactive → active、地址/DNS 和受控 TLS 连接均恢复 |
| 2B APN 变更与 CFUN | 核对 #200 的 NVRAM 请求及确认，另查 #123 的持久化边界。模拟拒绝隐式改 profile、恢复定时器不可用及失败退出 | 分开测。先只读 CFUN。获准后仅在本地恢复就绪时测 4→1，确认重新注册。另用可恢复测试卡和厂商认可流程逐个改变配置，对比即时、热复位及冷启动读回并还原。不能恢复则不写 |
| 2C 复位和关机 | 编译反例验证缺少授权凭证不可调用，检查没有下载标记写入，模拟落盘失败阻止关机 | 单独测普通复位，核重新启动及记录。具备物理上电条件后再单独关机、测电流、重新上电并读原因 |
| 3A 软件 CS | 模拟操作次序、每一步失败和错误优先级，编译反例覆盖 CS 令牌复用 | 接一颗已知只读 ID 的 SPI 器件，逻辑分析仪同时看脚 37、软件 CS 和 SCK。跨 32/256/1024 B 分块确认整笔只有一次有效选通，失败后 CS 恢复高 |
| 3B NV | v1/v2 互读或明确拒绝，覆盖 255/256、各档满载、坏头、写中断、断尾、无空间、同序冲突与迁移回退，测静态区和栈峰值 | 用独立测试键从 512 B 逐档双写读回，核余量和重启选槽。有供电控制的试验板再分写前、写中、读回后断电，验证恢复旧值或完整新值。未证实容量的档位保持关闭 |
| 3C 崩溃摘要 | 模拟半写、重入、ASSERT 覆盖、坏校验、旧代次和持久化失败，反汇编确认故障路径无 FFI | 先做合成记录热复位回读。之后单独授权一次测试 panic，核首因、去重、确认后清除和无启动循环。冷掉电不作为 RAM 保留验收 |
| 4A UART 与 I²C | 令牌冲突编译反例，CNHA 不构造 UART0 和 I²C1 | UART2 确认 AT 不占用后用匹配电平的对端验 TX/RX、CTS 背压和 RTS。UART0 只保留日志。CNHA 不驱动 143/144，其他板有明确 I²C1 引脚证明后才接已知器件只读 ID |
| 4B SPI1 与 PCM | 互斥令牌、端口映射、偶长度、关闭后迟到回调的模型测试 | 分板或分配置。SPI1 先验 25↔24 再测 26/27。PCM 先量同步、位时钟和方向，再接 codec 做短帧录放，停流后确认无回调。无时序资料不接负载 |
| 4C RMII | 核 PHY ID、地址、引脚域和复位时序，模拟重复注册、掉链和路由恢复 | 先测电平、复位、REF_CLK，再读 PHY ID。隔离 LAN 上验证 link、静态地址、单次收发和拔插，确认默认 4G 路由未被意外替换 |
| 5 更新与其余红线 | 审核厂商包、SKU、分区、恢复协议与拒绝条件。负向编译和镜像检查防止引入禁用 API | 当前不做安装、擦写或空桩探测。厂商文档和救援链闭合后另立专项，在专用板验证正常升级、断电恢复、旧版拒绝与失败回退。其余红线无在线验收入口 |
