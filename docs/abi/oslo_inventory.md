# BETA0905 OSLO 导出清单与 HAL 接入判断

[核] 对照 EC200A-CNHA、BETA0002 包内的 [OSLO 导出表](oslo_exports.csv) 和[六段镜像摘要](oslo_capabilities.md#coverage)，**475 个表项中，185 个有 HAL 或 RT 使用点，另有 11 个只在 sys 声明。** 439 项名称可复算匹配，35 项静态记录及编号 474 的预置记录无名称。本文按底座原始顺序逐项给出 [接入判断](#entries)。

| 分类 | 项数 | 口径 |
|---|---:|---|
| 已封装进 HAL/RT | 185 | [核] 至少有一个实际使用点，包括内部调用、作为函数指针传入底座和可选的 Embassy 路径。保留现有调用的等待与副作用说明 |
| 明确拒绝封装 | 123 | [推] 当前契约不能满足安全、所有权或持久化边界，也包括无法兑现接口语义的空桩 |
| 高价值可封装候选 | 46 | [推] 有具体用途，仍需补足该行指出的条件。当前没有可依赖的安全入口 |
| 低优先级/与本平台无关 | 121 | [推] 功能重复、依赖额外硬件或业务，或缺少可归属的用途 |

## 如何复核

- [核] p5 的 `0x06BF4898 + 8×编号` 是小端 `(hash, fn)`。编号 0…473 为静态记录，474 位于 `0x06BF5768`。与 CSV 逐行比对后，所有指针均有 Thumb 位。Capstone 以 ARM Thumb 小端从 `fn & ~1` 解码，跳板继续跟到实际处理代码。编号不对应[启动排序后](oslo_exports.md)的内存次序。符号列的 `—` 代表 CSV 名称为空，证据栏保留原始哈希，行为线索不作命名依据。匿名项的指令和数据详见[逐项核对](oslo_capabilities.md#unknown)。
- [核] [离线测试](../../tools/tests/test_hal.py)逐行对照 CSV 的编号、名称、Thumb 指针、匿名项哈希与四类合计。此检查无需厂商镜像，不能代替原始段校验和反汇编。
- [核] 对照 [sys 绑定](../../crates/ec200a-sys/src/ffi.rs)、[地址常量](../../crates/ec200a-sys/src/addr.rs)、[HAL](../../crates/ec200a-hal/src/lib.rs) 和 [RT](../../crates/ec200a-rt/src/lib.rs)。182 个具名导出有 sys 声明，171 个用于 HAL 或 RT。仅 FFI 的 **#25…28、#45、#200、#244、#280、#282、#309、#310** 已在相应行标明。另有 [音频](../../crates/ec200a-hal/src/audio/raw.rs) 6 个和 [RMII](../../crates/ec200a-hal/src/net/eth/raw.rs) 8 个通过模块私有的固定地址调用。7 个 RT 使用点 #0、#3、#6、#8、#9、#10、#24 与 HAL 重合，每个导出只计一次。#378、#379 作为回调传入也计入。仅有名称、常量、注释、底座内部转调或同名功能均不计入。
- [核] 标记指对应的代码、指令或数据事实。[推] 是基于这些事实或符号用途作出的接入建议。[未] 标记仍待验证的条件。每行的分类是工程判断，核对表项不等于穷尽了 475 项的全部 C 原型、板级接线和运行时行为。以下为离线核对，无新增实机结论。硬件实测与各业务接口的限制参见[运行时](boot_abi.md)、[蜂窝与套接字](../net/net_abi.md)、[TLS](../net/tls_abi.md)、[外设](../hal/pinout_periph.md)、[以太网和文件](eth_pm_abi.md)、[FOTA](fota_abi.md)。

## 重点路径及限制

### 电源键、唤醒与时钟

[核] **#98** 的调用形式为 `u32 ql_get_pwrkey_status(void)`。`0x06AB623E` 直接跳 `0x067E1840`，后者仅用 PC 相对字面量 `0x067E1860` 取地址，再以 `LDRB` 读 `0x06B33FA8` 后返回。无入参、锁、循环、分配、回调、NV 或启动操作。`0x067E1A96…98` 在 `EXTON1_ASSERTED` 非零时写 1 并记起始 tick，松键时按 `pwrkey long press` 和 `pwrkey short press` 两分支在 `0x067E1AEE` 或 `0x067E1B14` 写 0。[电源管理](../../crates/ec200a-hal/src/pm.rs) 的 `Pm::power_key_pressed(&self) -> Result<bool, SnapshotError>` 先核对覆盖尾跳的两个对齐字、读取函数的两个字、字面量和 resolver 槽，再调一次 #98。指纹不符或值超出 0/1 返回 `Unsupported`。1 表示按下，0 表示松开或尚未报告按下（p5 初值 0）。[未] 板端实际电平及处理延迟。这里只读 PMIC 任务缓存，可能错过短按。[核] #99 和 #100 另管共享回调槽，注册会改变[默认长按处理](qpy_onchip_abi.md#52-powerkey-的参数和执行环境)，本接口不注册也不清槽。

[核] **#287/#288** 检查芯片号小于 129 后，分别将触发参数和固定 3 传给 `0x0676582A/0x0676599C`。[ExtiInput](../../crates/ec200a-hal/src/gpio.rs) 使用静态通知，GPIO27（芯片 37）走 #285/286，其他受支持脚走 #287/288，任务重新使能并在取消时清理。[未] 各种 D2 组合的有效唤醒源和实际延迟。#86…88、#96 管睡眠许可。#93 是开机原因，不能充当每次 D2 返回原因。

[核] **#83** 的寄存器与栈参数为 `(handle, ms, repeat, cb, arg)`。`0x06A87128…3E` 对小于 5 的值返回 37，其他值按无符号除 5，非零 repeat 重载同一 tick 数。[未] #84/85 能否排空已到期回调。**#111** 经 `0x0683D760` 传 1 到 ROM 跳板。`rtc::Instant::micros_since` 按标称 32768 Hz 换算单位，每个 tick 约 30.5 μs。**#112** 在 `0x06AB67B0…BC` 只在低字变小时加一次软件高字，无法发现漏过的整圈。[未] 未确认独占的硬件微秒定时导出，计数跨 D2 的连续性也待测。

### 射频、邻区、SIM 与 CFUN

[核] **#187** 在 `0x06AB2102` 清空 16 B 输出，`0x06AB212A` 引用 `0x06AB22A0` 的 `AT+COPS=3,2;+COPS?`，#119 成功才复制所选缓存的四个字。空指针或 AT 出错返回 1，成功返回 0。[推] #187 会请求切换运营商表示格式，不能把它当作无副作用的查询。[未] 格式保持时间、NV 影响、失败后全局状态及 AT 锁等待上界。

[核] **#188** 在 `0x06AB2150` 接收一个输出指针，空指针返回 1，非空时选当前缓存，用 `0x068096A0` 同步复制九个字到对齐的 36 B 输出后返回 0。没有保留调用者指针或发起 AT 操作。`0x06AB2BEA…FA` 把输入字节 0 在 0…96 时减 111 写到 `+0x10`，越界保留原字节。有效 BER 或 RSCP 在 `0x06AB2C12/2C` 将此槽置 99。有效 RSRQ 则在 `0x06AB2C5C` 将首字置 99。两处 RSSI 不能混用。[推] [SignalStrength](../../crates/ec200a-hal/src/net/cellular.rs) 的 `lte_rssi_dbm(&self) -> Option<i32>` 仅读已取得的样本，要求 RSRP 为 −141…−44、RSRQ 为 −20…−3、字 4 为 −111…−15。无额外 FFI、等待或分配。SINR 保留有符号原值。详见[九字布局](../net/cellular_abi.md)。[未] 缓存是否新鲜、原子、与物理测量一致。

[核] **#189** 发 QCELL 查询，调用者提供 4 字节对齐的 1024 B 输出。全局完成标志未置位时 `0x06AB22C4…DA` 每次传 200 等待，第 10 次后直接失败，成功分支再等一次才复制。宜用 `cell_info_into` 和可复用存储。LTE 从 `+0x2C0` 起每项 32 B，最多十条。flag 0 表示服务项，1…3 选入邻区候选，按六字段身份去重并排除服务项。最后一个强度槽不能额外给出每个邻区的实测 RSRQ。详见[小区和事件布局](qpy_onchip_abi.md)。

[核] **#156** 根据两个状态字节生成卡状态，返回码为 0，#148/149 还要求状态为 1。`0x06A5623C…42` 存在不改输出的分支，现有 HAL 将输出预置为 −1 并把负值映射为 0，故 0 本身不能证明卡已移除。**#161** 写回调和上下文到 `0x06B3C664/0x06B3C660`。事件任务在 `0x06A56BA6` 调 `cb(flag, ctx)` 后释放信封，1 表示插入，2 表示移除。它不负责使能检测，也不代表卡已可用。

[核] **#159** 两个 0/1 参数写 QSIMDET。[未] 目标板 DET 极性和断电保存行为。[核] **#141/#143** 分别查询和设置 CFUN，传给 #119 的超时参数是 5 和 120。只保留[显式射频控制](../net/cellular_abi.md#recovery)的现有 1/4、rst=0 路径，不自动配置 DET 或切射频。

<a id="radio-queries"></a>

#### DRX、频段与 SIMDET 的共用路径

[核] 以下三个调用点向 #119 `ql_atcmd_send_sync` 传入各自的栈响应区、空过滤器和超时参数 5。检查到的命令均为查询，没有 #187 的组合设置命令。三个包装层均只在函数内写调用方输出，未见向异步任务发布该输出指针。三者的成功返回值都是 0，错误均折成 1。

| 入口与指令 | [核] 命令、布局及错误处理 |
|---|---|
| #194，`0x06AB374C` | `AT+QCFG="DRX"`。32 B 响应区，另有 32 B 字段缓冲。取第 0 行字段 1，忽略 #122 的解析状态，经 `0x069379C8` 转整数，`0x06AB376A` 写入 R0 入参指向的整个字。未检查空指针，不能用输出 0 区分解析失败与真实配置 |
| #182，`0x06AB1DF2` | `AT*BAND?`。空指针返回 1。先清空 4 字节对齐的 8 B 输出，64 B 响应区。两次 #122 共用 8 B 临时区，均不查解析结果。`0x06AB1E28/2A` 分别存字段 0 的低字节及字段 5 的整字，偏移 0 和 4 |
| #160，`0x06A56188` | `AT+QSIMDET?`。20 B 响应区，依次取第 0 行字段 0 和 1。两次 #122 均传容量 5 并检查 −1。`0x06A561C0/61F0` 各写一个 `u32`，两个指针均未判空。第二次解析失败时第一个输出已写入 |

[核] #119 会改变共享运行状态，以下证据适用于这三个调用点。

1. `0x06AB14CC → 0x06AB13A0` 可懒建响应队列和同步对象，句柄分别位于 `0x06BDF270` 和 `0x06BDF278`。命令副本与 `0x800` B 响应缓冲在 `0x06AB14F8/159E` 从 OSLO 堆申请，后者失败会进入断言路径。
2. `0x06AB1590 → 0x0693C130 → 0x0680AE54` 使用剩余预算等待。`0x06AB151A…56` 将参数乘 200 并在前两轮就绪等待中递减预算。随后 `0x06AB15C0…DC` 循环取出并释放旧消息，退出依赖队列接收返回非零，未限制取出次数。`0x06AB15E0` 置共享标志，通道 30 的回调 `0x06AB13F8` 依此选择是否投递响应。
3. `0x06AB161C` 发送失败时，`0x06AB1624…40` 释放非空命令副本后直接返回，未经过 `0x06AB1912` 清标志、`0x06AB193A` 释放同步对象和 `0x06AB1988` 释放响应缓冲的正常分支。发送成功后，`0x06AB1946` 可回跳 `0x06AB164A`，按同一剩余预算再次等消息。参数 5 不能作为整次操作的超时承诺。

[推] 仅在 Rust 侧串行化不能消除底座的共享状态、失败清理和等待风险。拒绝将这三项用作在线只读诊断。[未] 设备侧 AT 处理的全部 NV 行为、迟到消息归属、等待总时长和 #182 频段编码。

### 串口、USB 与 TF

[核] **#42…54** 对应串口及 [USB port 3](usb_port3.md) 共用接口。`0x06A54E22…52` 说明 #48 与 #50 分别设置 `+4` 或 `+12/+16` 并清掉另一种回调。#52 从 `0x06CE6C10 + 32×port + 24` 取环指针，非空时跳 `0x06A5485C` 取写读计数差。#53 无逐次发送标识。UART0 保留给调试，UART2 须完成 AT 归属交接。**#308** 取连接状态时经过互斥量。#309 仅在空槽且回调非空时设置 `0x06B37E74`，#310 在 `0x069F5A5A` 清槽即返回。[未] 无在途事件排空证明，未确认可独占的额外 CDC 端点导出。

[核] **#45** 在 `0x06A54F1C` 接收 `(port, out)`。端口大于 3 返回 −4，3 直接返回 0 且不填输出。其余端口要求非空、4 字节对齐的 8 B 缓冲，空指针返回 −6。`0x06A54F66…78` 发现波特率为零时先将 24 B 模板写入运行表，再取一个字和四个字节。**#48/#50/#53** 分别接收 `(port, cb)`、`(port, cb, ctx)`、`(port, cb)`，登记地址而不复制上下文。**#52** 和 **#54** 直接按 R0 索引，后者将 R1 低字节写到共享接收控制区，入口未见范围检查。[未] #45 与正在开关的串口并发时的结果及回调清除屏障。

[核] **#63…81** 是独立 FAT 路径。#74/75 在 `0x067E82CE/8324` 调共同例程 `0x0680ED96`，首参为卷字符串，取 32 位乘积后左移 9 位，R0/R1 返回字节数，失败也可返回 0。**#81** 接受 0 或 1，其他返回 −1。选择改变或未就绪时 `0x06813EC6` 写全局 `0x06B32FA4` 再转 `0x06813E3A`。可见反复等待、`0xD4280000` 控制器和 `SDIO MMC Device Remove/Reinit` 日志。[未] 两值对应介质、挂载归属、热拔后未结事务以及所有底层等待时间。不能从 FAT 包装推定通用 SDIO 主机、TF 安全挂载或额外串口可用。

<a id="fat-space"></a>

[核] **#74 和 #75 都可能触发写操作。** `0x0680ED96` 优先取卷对象 `+0x1C` 的空闲簇缓存，失效时扫描。扫描分支 `0x0680EE18/5A` 调 `0x0680BE00`，切换扇区时先调 `0x0680BDBA`。若 `+3` 脏标志非零，`0x0680BDD0` 可经 `0x068864C6 → 0x06886440 → 0x06813D92` 向控制器请求写回。扫描结束后 `0x0680EE98…A0` 还会改写空闲计数并置 `+4` 的 bit0。[推] 这两个接口都不满足只读要求，也不能测量 [FDI 可用空间](eth_pm_abi.md#fdi-space)。以上仅核对镜像指令，未执行 FAT 或控制器调用。

[核] 下表按 ARM 寄存器顺序记 FAT 入参。路径和模式由调用者提供，文件、目录和卷的状态分别管理。FAT 写路径会改变介质或元数据。[未] 设备切换时在途缓冲的寿命、并发串行化、底层超时及对系统 NV 的影响。

| 项目 | [核] 调用与所有权 |
|---|---|
| #80 / #63 | `0x067E7A40` 接收路径和模式字符串，向底座堆申请 `0x250` B，检查模式长度 1…5，失败返回空。关闭 `0x067E7B36` 接收单个句柄，底层关闭失败也释放非空对象，返回 −1 后不能重用 |
| #64 / #65 | `0x067E840E/8438` 接收缓冲、单元大小、个数、句柄。32 位乘积作为字节数，未见溢出检查。底层通过栈上计数字返回实际字节数，失败也可返回 0。写路径按共享时间差是否大于 400 决定附加同步，未向外传递该同步的失败 |
| #66 / #71 | `0x067E7C00` 接收句柄、带符号 32 位偏移和起点。偏移扩展为 64 位，起点 1、2 分别加句柄内 `+0x38`、`+0x10` 的双字，其余不加。定位成功后调用同步并返回位置低字，定位失败返回 −1。单独 #71 对句柄执行同步，结果为 0 或 −1 |
| #67…70 / #78 | 删除、重命名、建目录、删目录和格式化均改变介质。#69 在 `0x067E80E2` 直接取路径末字符，尾分隔符路径分配副本后未经判空即复制。#70 拷贝路径后调用目录清理。#78 在 `0x067E83C8` 请求 64 KiB 工作区 |
| #72 / #73 | `0x067E82A2/858E` 对路径执行查询，用栈上 `0x124` B 临时区，成功 1、失败 0。#73 成功时向 R1 所指写 32 位首字，向 R2 所指写 1 B 目录位。未见两个输出的空指针检查 |
| #76 / #77 / #79 | 打开、关闭、读取分别转 `0x0680EB78/EC36/EC56`，R0 为调用方目录对象，打开的 R1 为路径。读取 R1 为空时另走重定位分支，非空时申请 `0x460` B。三项外层均返回 0 或 −1。[未] 目录对象与条目容量、结束标志及介质拔除时的清理 |

### 音频与随机源

[核] **#311…317** 中的音轨、读音量和事件接口见[音频 ABI](audio_pcm_abi.md)。**#318/#319** 虽无名称，但可确认本地音调表、共享回调和无期限锁等待，详见[双频路径](audio_pcm_abi.md#tone)。另有 **#175** 在 `0x06ACA1AE…CC` 拼装 `AT+VTS=%c,%d` 或 `AT+VTS=%c`，经同步 AT 发送。[推] 这是通话 DTMF 路径。[核] p2 可见 `mp3Play`、`+QTTS` 等字符串。[未] 未确认可直接控制 SPK 的安全高层 Tone/DTMF 接口，也没有可确认的 AMR、MP3 或本地 TTS 播放导出。现有 PCM 不承诺特定负载、路由、物理出声或同步排空。

[核] **#352** 经 `0x06AC27DE/27EE` 登记 `0x06AD0059`、`0x06AD00BF` 两个回调。按[熵源接口核查](../hal/hal_api.md#beta0905-熵源核查)，对应时间采样和共享软件伪随机源。#378 和 #379 是 TLS 使用的熵与 DRBG 回调。[未] 具名导出及匿名入口证据中没有确认的硬件真随机 API，不能据此判断芯片是否存在独立 TRNG。应用层 PCG32 仍只用于非安全场景。

<a id="entries"></a>

## 全部 475 项

### 任务、同步与底座堆

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 0 | `ql_rtos_task_create` | `0x06A53E61` | 已封装进 HAL/RT | [核] os::Task::spawn 与 RT 入口建任务，栈由底座提供 |
| 1 | `ql_rtos_task_delete` | `0x06A53E85` | 已封装进 HAL/RT | [核] Task::delete 和析构路径发异步删除请求，返回时任务未必终止 |
| 2 | `ql_rtos_task_yield` | `0x06A53E89` | 低优先级/与本平台无关 | [推] 已有任务等待与执行器让出，另需确认适用上下文 |
| 3 | `ql_rtos_task_get_current_ref` | `0x06A53E8D` | 已封装进 HAL/RT | [核] Task::current、FOTA 所有者检查和 RT 适配器使用输出槽 |
| 4 | `ql_rtos_task_change_priority` | `0x06A53E91` | 明确拒绝封装 | [推] 任意改变优先级会破坏调度与互斥延迟约束 |
| 5 | `ql_rtos_task_get_priority` | `0x06A53E95` | 高价值可封装候选 | [核] [外层写一字节](oslo_capabilities.md#runtime-diagnostics)，优先级减 3。[未] 跨线程句柄在查询期间的存活保证 |
| 6 | `ql_rtos_task_sleep_ms` | `0x06A53EA7` | 已封装进 HAL/RT | [核] Task::sleep_ms 与 RT 等待，系统节拍 5 ms |
| 7 | `ql_rtos_task_sleep_s` | `0x06A53EB1` | 低优先级/与本平台无关 | [推] 秒级等待可分段使用 #6，另需验证溢出处理 |
| 8 | `ql_rtos_semaphore_create` | `0x06A53EB5` | 已封装进 HAL/RT | [核] os::Semaphore 与 RT 执行器创建唤醒对象 |
| 9 | `ql_rtos_semaphore_wait` | `0x06A53EB9` | 已封装进 HAL/RT | [核] Semaphore 和 RT 执行器在临界区外等待，参数为毫秒 |
| 10 | `ql_rtos_semaphore_release` | `0x06A53EBD` | 已封装进 HAL/RT | [核] Semaphore::release 和 RT 的 __pender 唤醒等待者 |
| 11 | `ql_rtos_semaphore_get_cnt` | `0x06A53EC1` | 高价值可封装候选 | [推] 可诊断积压，需核实错误值，快照不能替代 try_wait |
| 12 | `ql_rtos_semaphore_delete` | `0x06A53EC5` | 已封装进 HAL/RT | [核] Semaphore 析构释放底座对象 |
| 13 | `ql_rtos_mutex_create` | `0x06A53EC9` | 已封装进 HAL/RT | [核] os::Mutex 创建非递归互斥量 |
| 14 | `ql_rtos_mutex_lock` | `0x06A53ECD` | 已封装进 HAL/RT | [核] Mutex::lock 和限时等待，任务上下文调用 |
| 15 | `ql_rtos_mutex_try_lock` | `0x06A53ED1` | 已封装进 HAL/RT | [核] Mutex::try_lock 零等待尝试 |
| 16 | `ql_rtos_mutex_unlock` | `0x06A53ED5` | 已封装进 HAL/RT | [核] MutexGuard 析构解锁，守卫不能跨线程转移 |
| 17 | `ql_rtos_mutex_delete` | `0x06A53ED9` | 已封装进 HAL/RT | [核] Mutex 析构删除互斥对象 |
| 18 | `ql_rtos_queue_create` | `0x06A53EDD` | 已封装进 HAL/RT | [核] os::Queue 创建固定宽度值拷贝队列 |
| 19 | `ql_rtos_queue_wait` | `0x06A53EE1` | 已封装进 HAL/RT | [核] Queue 取出消息到调用方缓冲 |
| 20 | `ql_rtos_queue_release` | `0x06A53EE5` | 已封装进 HAL/RT | [核] Queue 投递消息，按值复制而不借用发送方栈 |
| 21 | `ql_rtos_queue_get_cnt` | `0x06A53EE9` | 已封装进 HAL/RT | [核] Queue 取当前条数，后续操作仍可能竞争 |
| 22 | `ql_rtos_queue_delete` | `0x06A53EED` | 已封装进 HAL/RT | [核] Queue 析构释放底座队列 |
| 23 | `ql_rtos_get_free_heap_size` | `0x06A53F11` | 已封装进 HAL/RT | [核] sys::heap_free 的 0 可能表示不可用。os_diag::heap_stats 按同一计数器核对主池总量、余量与历史峰值 |
| 24 | `ql_rtos_get_systicks` | `0x06A53F15` | 已封装进 HAL/RT | [核] os::systicks 和 RT 时间驱动读取 5 ms 回绕计数 |
| 25 | `ql_rtos_flag_create` | `0x06A53F1B` | 高价值可封装候选 | [推] 仅 FFI。可建事件组，须先设计独占句柄及失败清理 |
| 26 | `ql_rtos_flag_wait` | `0x06A53F1F` | 高价值可封装候选 | [推] 仅 FFI。等待事件组，需区分位掩码、清除模式与超时 |
| 27 | `ql_rtos_flag_release` | `0x06A53F2F` | 高价值可封装候选 | [推] 仅 FFI。发送事件位，需验证并发唤醒语义 |
| 28 | `ql_rtos_flag_delete` | `0x06A53F43` | 高价值可封装候选 | [推] 仅 FFI。删除事件组前要排除在途等待者 |
| 29 | `ql_rtos_task_suspend` | `0x06A53F33` | 明确拒绝封装 | [推] 外部挂起可能让持锁任务无法运行 |
| 30 | `ql_rtos_task_resume` | `0x06A53F37` | 明确拒绝封装 | [推] 恢复权与挂起配对无所有者契约 |
| 31 | `ql_rtos_task_set_name` | `0x06A53E99` | 低优先级/与本平台无关 | [推] 任务创建已传静态名称，改名还需证明名称寿命 |
| 32 | — | `0x06AD93D9` | 明确拒绝封装 | [核] `0xD3C7E46C` 固定通道 34 转 0x069FEC6A，主动上报 URC 并使用共享锁 |
| 33 | `ql_rtos_task_get_stack_ptr` | `0x06A53E55` | 明确拒绝封装 | [核] 0x06A85622 可能无限等锁，+8 来自包装记录。[推] 不作为当前任务 SP 使用 |
| 34 | `ql_rtos_disable_interrupts` | `0x06A53F3B` | 明确拒绝封装 | [推] RT 已按 CPSR 保存状态，另行屏蔽 IRQ 会干扰嵌套和调度 |
| 35 | `ql_rtos_restore_interrupts` | `0x06A53F3F` | 明确拒绝封装 | [推] 任意恢复状态会破坏临界区配对 |
| 36 | `ql_rtos_task_set_context` | `0x06A53E59` | 明确拒绝封装 | [推] 改写外部任务上下文缺独占权与销毁约定 |
| 37 | `ql_rtos_task_get_context` | `0x06A53E5D` | 明确拒绝封装 | [推] 上下文指针的有效期和别名关系未证明 |
| 38 | `malloc` | `0x068092C3` | 明确拒绝封装 | [推] 底座堆与 APP 堆分属不同所有者，禁止跨池释放 |
| 39 | `free` | `0x068092F3` | 明确拒绝封装 | [推] 仅凭裸指针无法证明对象来自底座并且尚未释放 |
| 40 | `calloc` | `0x068092F7` | 明确拒绝封装 | [推] 底座清零分配不能为 HAL 引入通用堆所有权 |
| 41 | `realloc` | `0x06809301` | 明确拒绝封装 | [推] 缩扩底座对象可能移动地址，现有引用无法失效 |

### 串口与 USB 端口

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 42 | `ql_uart_open` | `0x06A54BE5` | 已封装进 HAL/RT | [核] uart::Uart 仅接 1/2，port3 单独管理 USB，0 留调试 |
| 43 | `ql_uart_close` | `0x06A54D85` | 已封装进 HAL/RT | [核] Uart 最后一个半句柄析构时关闭，UART2 不保证恢复复用 |
| 44 | `ql_uart_set_dcbconfig` | `0x06A54E73` | 已封装进 HAL/RT | [核] Uart 传 8 B DCB，流控还须首次打开时占用握手脚 |
| 45 | `ql_uart_get_dcbconfig` | `0x06A54F1D` | 高价值可封装候选 | [核] 仅 FFI。读取 8 B 运行表，波特率为零时先装模板，不能证明引脚状态 |
| 46 | `ql_uart_write` | `0x06A55293` | 已封装进 HAL/RT | [核] Uart 和 port3 按实际入环量返回，可能等信号量 |
| 47 | `ql_uart_read` | `0x06A5552B` | 已封装进 HAL/RT | [核] Uart 和 port3 向调用方缓冲取数据，处理短读 |
| 48 | `ql_uart_register_cb` | `0x06A54E0F` | 已封装进 HAL/RT | [核] 异步接收用静态通知函数，旧式槽 +4，清扩展槽 +12 |
| 49 | `ql_uart_flush_fifo` | `0x06A54F95` | 明确拒绝封装 | [核] 会重置发送环计数，不能用作等待发送完毕的 flush |
| 50 | `ql_uart_register_cb_ex` | `0x06A54E31` | 明确拒绝封装 | [核] 写端口槽 +12/+16 并清 +4，覆盖 #48，注销排空未知 |
| 51 | — | `0x06A5564B` | 低优先级/与本平台无关 | [核] `0x6F07C4CE` 对照环与硬件状态，缺逐笔完成标识，端口语义未齐 |
| 52 | `ql_uart_get_rx_data_len` | `0x06A55639` | 已封装进 HAL/RT | [核] port3 读 RX 环计数差，未开环返回 0 |
| 53 | `ql_uart_register_tx_cb` | `0x06A54E55` | 明确拒绝封装 | [核] TX 任务等待后重读回调，关闭可清槽，无逐笔标识与排空保证 |
| 54 | `ql_uart_disable_rx` | `0x06A55769` | 明确拒绝封装 | [核] 在全局表按 port 写一个字节，会影响共享接收路径 |

### 文件与可移除存储

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 55 | `ql_fopen` | `0x06AD9BE1` | 已封装进 HAL/RT | [核] fs::File 与以太网启动配置读取使用此族句柄 |
| 56 | `ql_fclose` | `0x06AD9BE5` | 已封装进 HAL/RT | [核] File 析构关闭文件，以太网读取也配对关闭 |
| 57 | `ql_fread` | `0x06AD9BE9` | 已封装进 HAL/RT | [核] fs 和以太网配置读均核对返回长度 |
| 58 | `ql_fwrite` | `0x06AD9BED` | 已封装进 HAL/RT | [核] fs 写入调用方明确指定的文件，处理短写 |
| 59 | `ql_fseek` | `0x06AD9BF1` | 已封装进 HAL/RT | [核] File 使用 SeekOrigin 定位，未假设存在 ftell |
| 60 | `ql_remove` | `0x06AD9BF5` | 已封装进 HAL/RT | [核] fs 删除指定应用文件，属显式操作 |
| 61 | `ql_rename` | `0x06AD9BF9` | 已封装进 HAL/RT | [核] fs 重命名及临时文件替换，不保证断电原子性 |
| 62 | `ql_stat` | `0x06AD9BFD` | 已封装进 HAL/RT | [核] fs 与以太网检查文件元数据，输出 12 B |
| 63 | `ql_fat_fclose` | `0x06AD9C05` | 高价值可封装候选 | [核] FAT 关闭跳 0x067E7B36，须配对 #80，不能复用 #55 句柄 |
| 64 | `ql_fat_fread` | `0x06AD9C09` | 高价值可封装候选 | [核] FAT 读跳 0x067E840E，需验证介质拔除时的短读和超时 |
| 65 | `ql_fat_fwrite` | `0x06AD9C0D` | 高价值可封装候选 | [核] FAT 写跳 0x067E8438，需验证部分写、磁盘满与拔出 |
| 66 | `ql_fat_fseek` | `0x06AD9C11` | 高价值可封装候选 | [核] FAT 定位取带符号 32 位偏移，起点决定基准，返回值可能截断 |
| 67 | `ql_fat_remove` | `0x06AD9C15` | 明确拒绝封装 | [推] 可移除卷归属未知，不能保证删除限定在应用目录 |
| 68 | `ql_fat_rename` | `0x06AD9C19` | 低优先级/与本平台无关 | [推] 先建立 FAT 卷生命周期，再评估跨目录重命名 |
| 69 | `ql_fat_makedir` | `0x06AD9C1D` | 明确拒绝封装 | [核] 空路径可能越界，处理尾分隔符时未检查分配结果 |
| 70 | `ql_fat_removedir` | `0x06AD9C21` | 明确拒绝封装 | [推] 目录删除缺少卷隔离和打开文件互斥 |
| 71 | `ql_fat_fsync` | `0x06AD9C25` | 高价值可封装候选 | [核] 跳 0x067E7B6C，需证明同步覆盖数据与元数据并有等待界 |
| 72 | `ql_fat_is_file_exist` | `0x06AD9C29` | 高价值可封装候选 | [推] 可作卷内存在性查询，需区分无卡、未挂载和文件不存在 |
| 73 | `ql_fat_getstat` | `0x06AD9C2D` | 高价值可封装候选 | [核] 成功写 32 位首字和目录位，容量截断及挂载契约待核 |
| 74 | `ql_fat_getfree` | `0x06AD9C31` | 明确拒绝封装 | [核] 独立 FAT 卷，扫描可能刷回脏扇区，错误与满盘均可为 0 |
| 75 | `ql_fat_gettotal` | `0x06AD9C35` | 明确拒绝封装 | [核] 与 #74 共用扫描和脏扇区写回路径，不能报告 FDI 容量 |
| 76 | `ql_fat_diropen` | `0x06AD9C3D` | 高价值可封装候选 | [核] 目录打开转 0x067E839A，需校验目录对象容量和归属 |
| 77 | `ql_fat_dirclose` | `0x06AD9C45` | 高价值可封装候选 | [核] 目录关闭转 0x067E83AC，拔卡时的清理和等待界待核 |
| 78 | `ql_fat_format` | `0x06AD9C41` | 明确拒绝封装 | [核] 转 0x067E83BE，格式化会破坏卷内容，卷归属未决 |
| 79 | `ql_fat_dirread` | `0x06AD9C39` | 高价值可封装候选 | [核] 目录读取转 0x067E8388，需核文件名缓冲、终止和结束码 |
| 80 | `ql_fat_fopen` | `0x06AD9C01` | 高价值可封装候选 | [核] 跳 0x067E7A40，需先证明挂载、句柄归属及移除次序 |
| 81 | `ql_fat_device_type_switch` | `0x06AD9C49` | 明确拒绝封装 | [核] 全局切换 0/1，可重配控制器，不能当只读在位检测 |

### 定时、休眠与电源

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 82 | `ql_rtos_timer_create` | `0x06A53EF1` | 高价值可封装候选 | [核] 转 0x06A86FCC 创建定时器，须配对删除并约束回调存储 |
| 83 | `ql_rtos_timer_start` | `0x06A53EF5` | 高价值可封装候选 | [核] ms 下限为 5，整除 5，保留回调及上下文，不能提供微秒触发 |
| 84 | `ql_rtos_timer_stop` | `0x06A53F09` | 高价值可封装候选 | [核] 转 0x06A871EE，需证明 stop 后过期事件能否继续投递 |
| 85 | `ql_rtos_timer_delete` | `0x06A53F0D` | 高价值可封装候选 | [核] 转 0x06A87356，删除前需隔离迟到回调 |
| 86 | `ql_sleep_flags_create` | `0x06AB634D` | 已封装进 HAL/RT | [核] SleepLockGuard 创建票据，底座分配节点 |
| 87 | `ql_sleep_flags_set` | `0x06AB63A3` | 已封装进 HAL/RT | [核] SleepLockGuard 申请和释放时设位、清位，持策略锁 |
| 88 | `ql_sleep_flags_group_delete` | `0x06AB63E3` | 已封装进 HAL/RT | [核] SleepLockGuard 删除票据只尝试一次，错误也不重删 |
| 89 | — | `0x06AB6411` | 明确拒绝封装 | [核] `0x1127807E` 取对象 +16 还会重算睡眠许可，非纯查询 |
| 90 | `ql_autosleep_enable` | `0x06AB625F` | 明确拒绝封装 | [推] 重复的全局睡眠开关会绕过 HAL 的策略串行化 |
| 91 | `ql_power_down` | `0x06AB6451` | 已封装进 HAL/RT | [核] sys::power_down 使用模式 1，显式关机 |
| 92 | `ql_power_reset` | `0x06AB64A3` | 已封装进 HAL/RT | [核] sys::reboot 与 download 显式请求整机复位 |
| 93 | `ql_get_powerup_reason` | `0x06AB64ED` | 已封装进 HAL/RT | [核] [pm::boot_reason](eth_pm_abi.md#boot-reason) 验指纹后调用 sys::power_on_reason，保留未知码。5 不能区分异常和看门狗 |
| 94 | `ql_get_powerdown_reason` | `0x06AB655F` | 已封装进 HAL/RT | [核] sys::power_down_reason 读取上次关机原因 |
| 95 | `ql_get_battery_vol` | `0x06AB659D` | 已封装进 HAL/RT | [核] Pm::get_vbatt 取 PMIC 通道 104，返回 mV，转换可能等待 |
| 96 | `ql_autosleep_enable_safty` | `0x06AB6441` | 已封装进 HAL/RT | [核] pm::autosleep_enable 在策略锁内调用，许可不代表已入睡 |
| 97 | `ql_set_AXI_in_idle` | `0x06AB65C5` | 明确拒绝封装 | [推] 全局 AXI 空闲策略牵涉总线时钟，缺与活跃外设的互斥 |
| 98 | `ql_get_pwrkey_status` | `0x06AB623F` | 已封装进 HAL/RT | [核] Pm::power_key_pressed 校验六个字后读取缓存，保留默认长按行为 |
| 99 | `ql_pwrkey_register_irq` | `0x06AB6231` | 明确拒绝封装 | [核] 注册接管单槽且改变默认长按关机处理 |
| 100 | `ql_pwrkey_unregister_irq` | `0x06AB6237` | 明确拒绝封装 | [核] 清空全局键回调，缺少在途回调屏障和所有权核对 |

### 更新、日历和软件看门狗

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 101 | `ql_set_download_para` | `0x06AD9C5D` | 明确拒绝封装 | [核] 复制 0x13C B 更新下载参数，部分字段用作除数，缺完整输入契约 |
| 102 | `ql_fota_init` | `0x06AD9C61` | 明确拒绝封装 | [核] 创建栈 0x2000 的下载任务，下游等待可无期限，无法确认任务退出 |
| 103 | `ql_get_report_process` | `0x06AD9C65` | 明确拒绝封装 | [核] 将回调存到 0x06B3C310，报告指向栈上文本，缺少在途回调排空保证 |
| 104 | `ql_fota_image_verify` | `0x06AD9C69` | 已封装进 HAL/RT | [核] fota 校验固定厂商包与旧镜像，不能代替来源认证 |
| 105 | `ql_updater_fota_param` | `0x06AD9C6D` | 已封装进 HAL/RT | [核] fota::commit_update 显式提交厂商更新参数，涉及擦写，无 APP 双槽切换保证 |
| 106 | `ql_ssl_ctx_set_opt` | `0x06AD9C75` | 低优先级/与本平台无关 | [推] 厂商 SSL 配置与当前 HAL 直接使用的 mbedTLS 上下文不同 |
| 107 | `ql_fota_set_public_key` | `0x06AD9C71` | 明确拒绝封装 | [核] 替换全局公钥缓冲，缺独占与恢复约定 |
| 108 | `ql_rtc_set_time` | `0x06AB6787` | 已封装进 HAL/RT | [核] rtc 传七个 32 位字，设置路径涉及持久文件 |
| 109 | `ql_rtc_get_time` | `0x06AB6775` | 已封装进 HAL/RT | [核] rtc 读取并校验日历、星期 |
| 110 | — | `0x06AB67CD` | 低优先级/与本平台无关 | [核] `0x33294BE0` 传入日历、计算星期并打印，读取时间已用 #109 |
| 111 | `ql_rtc_get_ticks` | `0x06AB6799` | 已封装进 HAL/RT | [核] rtc 读取 ROM 原始短计数，频率依时钟源而变 |
| 112 | `ql_rtc_get_ticks_uint64` | `0x06AB679D` | 低优先级/与本平台无关 | [核] 低字回绕时才加软件高字，漏采整圈后不能恢复精确时长 |
| 113 | `ql_tzset` | `0x06AD9FC5` | 明确拒绝封装 | [推] 全局时区改变影响跨任务时间语义，持久性待核 |
| 114 | `ql_tzget` | `0x06AD9FC9` | 高价值可封装候选 | [推] 可诊断设备时区，需核实符号、单位和 NITZ 关系 |
| 115 | `ql_machine_wdt_init` | `0x06ADA2F7` | 已封装进 HAL/RT | [核] wdt 初始化三字配置，底座软件任务负责监测 |
| 116 | `ql_machine_wdt_feed` | `0x06ADA365` | 已封装进 HAL/RT | [核] wdt 显式喂狗，互斥下重装倒计时，可能无限等待 |
| 117 | `ql_machine_wdt_stop` | `0x06ADA391` | 已封装进 HAL/RT | [核] wdt 停止软监测，不取得片内硬件看门狗所有权 |

### AT、数据呼叫与设备

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 118 | `ql_register_lwm2m_callcb` | `0x06AD93F3` | 低优先级/与本平台无关 | [推] 厂商 LwM2M 回调依赖对应服务和长期存储 |
| 119 | `ql_atcmd_send_sync` | `0x06AB14A7` | 已封装进 HAL/RT | [核] net::usbnet 在受控 AT 事务内传命令、响应区与超时，未开放任意 AT |
| 120 | — | `0x06AB11D9` | 低优先级/与本平台无关 | [核] `0xAB169CDC` LF 行计数，应用侧有界分片即可替代 |
| 121 | — | `0x06AB11F7` | 低优先级/与本平台无关 | [核] `0x09EE5E5E` 按行数逗号，缺引号和转义语义 |
| 122 | `ql_atcmd_get_para_value_str` | `0x06AB1261` | 已封装进 HAL/RT | [核] net::usbnet 传行列和字段容量，拒绝截断与异常数字 |
| 123 | `ql_start_data_call` | `0x06AB59A5` | 已封装进 HAL/RT | [核] Modem::start_data_call 显式拨号，可触发配置和 CFUN 变化 |
| 124 | `ql_stop_data_call` | `0x06AB5E5F` | 已封装进 HAL/RT | [核] Modem 停拨请求，分配失败可假成功，确认需回查 #126 |
| 125 | `ql_set_auto_connect` | `0x06AB5FBD` | 已封装进 HAL/RT | [核] Modem::set_auto_connect 显式控制 CID 自动连接 |
| 126 | `ql_get_data_call_info` | `0x06AB587F` | 已封装进 HAL/RT | [核] Modem::query_data_call 传 4 字节对齐的 84 B 结果区 |
| 127 | `ql_wan_start` | `0x06AB5875` | 已封装进 HAL/RT | [核] Events::register 装静态 PDP 回调，只登记不拨号 |
| 128 | — | `0x06AB495B` | 低优先级/与本平台无关 | [核] `0x2E999966` 固定第二参 0 调 #199，后者能指定域 |
| 129 | `ql_set_data_call_asyn_mode` | `0x06AB6009` | 明确拒绝封装 | [核] 改写全局等待模式和优先回调，会破坏 #123 同步契约 |
| 130 | `ql_set_lwip_dns` | `0x06AB6013` | 明确拒绝封装 | [推] 修改共享解析服务器会影响其他连接，作用域及恢复未知 |
| 131 | `ql_get_lwip_dns` | `0x06AB603D` | 已封装进 HAL/RT | [核] Modem::read_lwip_dns 返回 64 B 原始结果 |
| 132 | `ql_datacall_get_apn` | `0x06AB608D` | 低优先级/与本平台无关 | [核] 读取拨号 APN 时先检查两个编号并申请栈暂存，默认 APN 已用 #201 |
| 133 | `ql_get_netif_data_speed` | `0x06AB613D` | 明确拒绝封装 | [核] 过期时取速率会清缓存，流量观测用 netmgr 独立驱动计数 |
| 134 | `ql_dev_get_imei` | `0x06AC9EA5` | 已封装进 HAL/RT | [核] Modem::imei 用清零缓冲并检查字符，避免无终止串 |
| 135 | `ql_dev_get_firmware_version` | `0x06AC9EEB` | 已封装进 HAL/RT | [核] sys::firmware_version 在 64 B 预清零缓冲接收版本 |
| 136 | `ql_dev_get_model` | `0x06AC9F0D` | 已封装进 HAL/RT | [核] sys::model 以有界 DeviceText 接收型号 |
| 137 | `ql_dev_get_sn` | `0x06AC9F35` | 已封装进 HAL/RT | [核] sys 读取 SN，DeviceText 无隐式调试输出 |
| 138 | — | `0x06AC9F79` | 低优先级/与本平台无关 | [核] `0xB6D68630` 直接跳 #137，没有额外字段 |
| 139 | — | `0x06AC9F7B` | 低优先级/与本平台无关 | [核] `0xB6C2AF58` 同样转 #137，不另作设备识别 |
| 140 | `ql_dev_get_hw_version` | `0x06AC9F7D` | 明确拒绝封装 | [核] 仅返回 0，未写硬件版本，不能兑现查询契约 |
| 141 | `ql_dev_get_modem_fun` | `0x06AC9F81` | 已封装进 HAL/RT | [核] Modem::radio_state 由 CFUN 查询取出一个字，超时参数 5 |
| 142 | `ql_dev_get_product_id` | `0x06AC9FC1` | 低优先级/与本平台无关 | [核] 固定产品字符串 Quectel，诊断增益有限 |
| 143 | `ql_dev_set_modem_fun` | `0x06AC9FE1` | 已封装进 HAL/RT | [核] Modem::set_cfun 显式限 1 或 4、rst=0，整机影响，超时参数 120 |
| 144 | — | `0x06ACA027` | 低优先级/与本平台无关 | [核] `0x2C08EAFA` 直接 BX LR，不写输出或固定返回码 |
| 145 | — | `0x06AC9EE5` | 低优先级/与本平台无关 | [核] `0xB5812126` 将 R1/R2 移到 R0/R1 后转 #134，重复 IMEI |
| 146 | — | `0x06ACA049` | 低优先级/与本平台无关 | [核] `0x006BB8FA` 仅返回 0，未见输出写入，[未] 实际用途 |
| 147 | `ql_dev_get_usb_product` | `0x06ACA029` | 低优先级/与本平台无关 | [核] 限长复制 EC200A-CNHA，不能据此判断 USB 是否枚举 |

### SIM 与语音

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 148 | `ql_sim_get_imsi` | `0x06A562C7` | 已封装进 HAL/RT | [核] Modem::imsi 取数字文本，要求 #156 的状态为 1 |
| 149 | `ql_sim_get_iccid` | `0x06A56313` | 已封装进 HAL/RT | [核] Modem::iccid 将十字节卡号的二十个半字节全部保留 |
| 150 | `ql_sim_get_phonenumber` | `0x06A5638B` | 高价值可封装候选 | [推] 可供获授权的本机号码诊断，需核无号码、截断和 AT 等待 |
| 151 | `ql_sim_verify_pin` | `0x06A563F9` | 明确拒绝封装 | [推] 验 PIN 可能消耗卡内剩余尝试次数 |
| 152 | `ql_sim_change_pin` | `0x06A56435` | 明确拒绝封装 | [推] 修改 PIN 涉及持久凭据和卡锁定风险 |
| 153 | `ql_sim_unblock_pin` | `0x06A56477` | 明确拒绝封装 | [推] 解锁失败会消耗 PUK 尝试次数 |
| 154 | `ql_sim_enable_pin` | `0x06A565B1` | 明确拒绝封装 | [推] 开启 PIN 改变后续开机条件，可能造成无人值守设备失联 |
| 155 | `ql_sim_disable_pin` | `0x06A565F9` | 明确拒绝封装 | [推] 停用 PIN 改变 SIM 保护策略 |
| 156 | `ql_sim_get_card_status` | `0x06A56209` | 已封装进 HAL/RT | [核] Modem::sim_status 将未填或负值归为 0，不能单独判定已移除 |
| 157 | `ql_sim_read_phonebook_record` | `0x06A56637` | 低优先级/与本平台无关 | [推] 读取电话簿涉及个人记录，容量和记录编码未确认 |
| 158 | `ql_sim_write_phonebook_record` | `0x06A5690B` | 明确拒绝封装 | [推] 持久覆盖卡内记录，缺索引边界及恢复契约 |
| 159 | `ql_sim_set_simdet` | `0x06A56101` | 明确拒绝封装 | [核] 发送 QSIMDET 设置命令，可能持久化，检测极性取决于板级接线 |
| 160 | `ql_sim_get_simdet` | `0x06A56151` | 明确拒绝封装 | [核] 经 [#119](#radio-queries) 操作共享队列，失败可只写第一个输出 |
| 161 | `ql_sim_add_event_handler` | `0x06A56BB9` | 已封装进 HAL/RT | [核] Events::register 订阅单槽插拔事件，回调只入队，不启用 DET |
| 162 | `ql_sim_get_pbstatus` | `0x06A560DD` | 低优先级/与本平台无关 | [核] 先记日志再查电话簿状态，不能代替 #156 |
| 163 | `ql_esim_lpa_get_eid` | `0x06ADA429` | 低优先级/与本平台无关 | [推] eSIM EID 依赖 eUICC，CNHA 目标板未证实具备 |
| 164 | `ql_esim_lpa_get_profiles_info` | `0x06ADA4CD` | 低优先级/与本平台无关 | [推] 配置清单依赖 eUICC 和 LPA，列表所有权待核 |
| 165 | `ql_esim_lpa_profile_handle` | `0x06ADA52F` | 明确拒绝封装 | [推] 变更 eSIM 配置会影响远程连通及运营商授权 |
| 166 | `ql_esim_qlpa_profile_ota` | `0x06ADA60F` | 明确拒绝封装 | [推] 远程配置下载的网络、授权与持久状态无法由 HAL 隔离 |
| 167 | — | `0x06ADA701` | 明确拒绝封装 | [核] `0x2B073D38` R0、R1 写入 0x06BF41A8/41A4，[未] 槽的所有权和回调寿命 |
| 168 | — | `0x06ADA6F1` | 低优先级/与本平台无关 | [核] `0x749CD06E` 受 0x06BF4660 门控再跳 0x06ADE8B8，[未] 业务语义 |
| 169 | — | `0x06ADA6B9` | 低优先级/与本平台无关 | [核] `0x31965096` 同一状态门控后格式化整数并交 0x06ADF77A，[未] 参数含义 |
| 170 | — | `0x06ADA67D` | 低优先级/与本平台无关 | [核] `0x7F1E543E` 构造对象交 0x06ADF6EE 后清理，[未] 对象契约 |
| 171 | `ql_voice_auto_answer` | `0x06ACA0A7` | 明确拒绝封装 | [推] 自动接听改变无人值守呼叫行为及隐私边界 |
| 172 | `ql_voice_call_start` | `0x06ACA0ED` | 明确拒绝封装 | [推] 呼出可能计费，须有独立授权与通话状态机 |
| 173 | `ql_voice_call_answer` | `0x06ACA125` | 明确拒绝封装 | [推] 接听会启用通话路径，麦克风和路由所有权未定 |
| 174 | `ql_voice_call_end` | `0x06ACA155` | 明确拒绝封装 | [推] 全局挂断缺乏特定呼叫所有权 |
| 175 | — | `0x06ACA18F` | 明确拒绝封装 | [核] `0x01191A02` 形成 AT+VTS 并经 #119 发送，影响通话，不能当作 SPK 本地试音 |
| 176 | `ql_voice_call_wait` | `0x06ACA1E1` | 低优先级/与本平台无关 | [推] 通话等待依赖语音业务，缺完整状态机 |
| 177 | `ql_voice_call_fw_set` | `0x06ACA243` | 明确拒绝封装 | [推] 呼叫转移会更改运营商侧策略并可能产生费用 |
| 178 | `ql_voice_call_add_event_handler` | `0x06ACAEED` | 明确拒绝封装 | [推] 通话回调撤销和在途事件排空契约未证实 |
| 179 | `ql_voice_get_autocancle_flag` | `0x06ACAEFF` | 低优先级/与本平台无关 | [核] 取 0x06BF2F60 的自动取消标志，未建立通话生命周期 |
| 180 | `ql_voice_set_autocancle_flag` | `0x06ACAEF7` | 明确拒绝封装 | [核] 改写 0x06BF2F60 共享自动取消标志，影响全局通话策略 |

### 蜂窝与电路交换数据

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 181 | `ql_nw_set_config` | `0x06AB1EC7` | 明确拒绝封装 | [推] 可能改变全局选网配置，驻网恢复及持久化边界待核 |
| 182 | `ql_nw_get_config` | `0x06AB1DC1` | 明确拒绝封装 | [核] [#119](#radio-queries) 有失败清理缺口，频段查询忽略两次字段解析状态 |
| 183 | `ql_nw_get_nitz_time_info` | `0x06AB1F07` | 已封装进 HAL/RT | [核] Modem::nitz_time 返回 40 B 网络时间缓存，须检查新鲜度 |
| 184 | `ql_nw_get_operator_name` | `0x06AB1F41` | 已封装进 HAL/RT | [核] Modem::operator_name 读 74 B，名称和 MCC/MNC 分段保留 |
| 185 | `ql_nw_get_reg_status` | `0x06AB1FAB` | 已封装进 HAL/RT | [核] Modem::network_status 返回两段各 24 B 注册信息 |
| 186 | `ql_nw_set_selection` | `0x06AB20AD` | 明确拒绝封装 | [推] 手动选网会改变无线注册，可能切断在用 PDP |
| 187 | `ql_nw_get_selection` | `0x06AB2103` | 明确拒绝封装 | [核] 查询前先发 COPS=3,2，涉及共享格式设置和同步 AT 等待 |
| 188 | `ql_nw_get_signal_strength` | `0x06AB2151` | 已封装进 HAL/RT | [核] Modem::signal_strength 取 36 B，LTE RSSI、RSRP、RSRQ、SINR 有过滤视图 |
| 189 | `ql_nw_get_cell_info` | `0x06AB217F` | 已封装进 HAL/RT | [核] Modem::cell_info_into 串行查询，调用者提供 1024 B，服务与邻区按身份去重 |
| 190 | `ql_nw_add_event_handler` | `0x06AB352D` | 已封装进 HAL/RT | [核] Events::register 挂静态四参函数，只在回调内复制有限载荷 |
| 191 | `ql_nw_get_csq` | `0x06AB1E37` | 已封装进 HAL/RT | [核] Modem::csq 取 AT 首字段，99 为未知，不直接换算为 dBm |
| 192 | `ql_nw_get_info` | `0x06AB3713` | 明确拒绝封装 | [核] 仅返回 0，未写查询结果 |
| 193 | `ql_nw_set_info` | `0x06AB3717` | 明确拒绝封装 | [核] 仅返回 0，未见设置动作 |
| 194 | — | `0x06AB371B` | 明确拒绝封装 | [核] `0xB8279EE2` 经 [#119](#radio-queries) 查询 DRX，无整次超时保证且忽略解析状态 |
| 195 | — | `0x06AB3779` | 明确拒绝封装 | [核] `0xDF33D1E6` 设置 DRX 会改变网络行为，缺掉电保持与恢复保证 |
| 196 | — | `0x06AB37E5` | 低优先级/与本平台无关 | [核] `0xAE0340E0` 固定向输出写 10000，不能据此认定时钟或超时单位 |
| 197 | — | `0x06AB37EF` | 明确拒绝封装 | [核] `0x030D5740` QGDCNT 查询还更新累计状态，不能承诺无副作用采样 |
| 198 | — | `0x06AB385B` | 明确拒绝封装 | [核] `0xAF3BE33C` 发 QGDCNT 写命令，可能更改已有累计计数 |
| 199 | `ql_nw_wait_register` | `0x06AB3537` | 已封装进 HAL/RT | [核] Modem::wait_register 接受秒数与域，阻塞普通任务 |
| 200 | `ql_nw_set_apn` | `0x06AB3899` | 明确拒绝封装 | [核] 仅 FFI。会请求持久更新 0x2D10，不纳入普通 APN 读取接口 |
| 201 | `ql_nw_get_apn` | `0x06AB3961` | 已封装进 HAL/RT | [核] Modem::read_apn 使用独立暂存，处理无终止符和目标过短 |
| 202 | `ql_csd_init` | `0x06ABA6A5` | 低优先级/与本平台无关 | [推] CSD 初始化依赖电路交换承载，LTE 分组业务无需此路径 |
| 203 | `ql_csd_modem_config` | `0x06ABA6BF` | 低优先级/与本平台无关 | [推] CSD 调制解调器参数缺适配业务和验收环境 |
| 204 | `ql_csd_modem_ims_config` | `0x06ABA73D` | 低优先级/与本平台无关 | [核] 先检查 CSD 状态，不能用作通用 IMS 或短信初始化 |
| 205 | `ql_csd_modem_is_ok` | `0x06ABA7C3` | 低优先级/与本平台无关 | [推] 检测 CSD 调制解调器，不能代替分组注册状态 |
| 206 | `ql_csd_dialer_connect` | `0x06ABA9A1` | 低优先级/与本平台无关 | [推] 电路交换数据拨号，与 PDP 分组数据分离 |
| 207 | `ql_csd_dialer_reject` | `0x06ABAA67` | 低优先级/与本平台无关 | [推] CSD 来电拒接需独立的呼叫状态机 |
| 208 | `ql_csd_dialer_answer` | `0x06ABAD7D` | 低优先级/与本平台无关 | [推] CSD 应答要求运营商支持和会话所有权 |
| 209 | `ql_csd_set_recv_cb` | `0x06ABADFB` | 明确拒绝封装 | [推] 接收回调的有效期、缓冲复用和注销屏障均未确定 |
| 210 | `ql_csd_send_data` | `0x06ABAE0D` | 低优先级/与本平台无关 | [推] CSD 发送依赖已连接会话和缓冲所有权 |
| 211 | `ql_csd_get_dialer_status` | `0x06ABA0B7` | 低优先级/与本平台无关 | [推] 仅 CSD 拨号器状态，分组数据另用 #126 |
| 212 | `ql_csd_ring_cli_config` | `0x06ABA7F5` | 低优先级/与本平台无关 | [推] 针对 CSD 振铃和主叫显示的配置 |
| 213 | — | `0x06ABA893` | 低优先级/与本平台无关 | [核] `0x2D88D9C8` 仅读取 0x06F1291A 字节，[未] 具体状态含义 |
| 214 | `ql_csd_get_ring_clcc_info` | `0x06ABA899` | 低优先级/与本平台无关 | [推] CSD 来电清单依赖该业务和专用输出结构 |

### 短信

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 215 | `ql_set_sms_msg_mode` | `0x06AB7AE9` | 已封装进 HAL/RT | [核] sms 在 PDU 事务内临时切换并尝试恢复 CMGF |
| 216 | `ql_set_sms_code_mode` | `0x06AB7BB3` | 明确拒绝封装 | [推] 全局编码模式影响其他短信事务，恢复边界待核 |
| 217 | `ql_sms_send_text_msg` | `0x06AB7C8D` | 明确拒绝封装 | [核] 入口单次栈预留 0x638，超过 1024 B，HAL 文本发送走 #218 |
| 218 | `ql_sms_send_pdu_msg` | `0x06AB82C3` | 已封装进 HAL/RT | [核] sms::send_text 显式发送，限单段和受支持的 GSM7 或 UCS2 |
| 219 | `ql_sms_delete_msg` | `0x06AB86AB` | 已封装进 HAL/RT | [核] sms 显式按索引删除，调用者确认当前存储 |
| 220 | `ql_get_sms_center_address` | `0x06AB8215` | 已封装进 HAL/RT | [核] sms::center_address 用 258 B 可写区接收并检查 SMSC |
| 221 | `ql_set_sms_center_address` | `0x06AB8751` | 明确拒绝封装 | [推] 设置短信中心会改变后续消息路由 |
| 222 | `ql_set_sms_save_location` | `0x06AB88B9` | 明确拒绝封装 | [推] 改变全局存储位置会打破到达事件与索引的对应 |
| 223 | `ql_set_sms_recive_dealmode` | `0x06AB8E03` | 明确拒绝封装 | [推] 更改收件处理模式会与事件消费发生冲突 |
| 224 | `ql_search_sms_text_message` | `0x06AB8F0F` | 低优先级/与本平台无关 | [推] 已通过 #225 读 PDU，另一个文本缓冲布局和编码未核 |
| 225 | `ql_search_sms_pdu_message` | `0x06AB8E5D` | 已封装进 HAL/RT | [核] sms::read 接收至 513 B 清零区，可能改变已读状态 |
| 226 | `ql_sms_add_event_handler` | `0x06AB99EF` | 已封装进 HAL/RT | [核] Events::register 注册短信到达回调，不在回调读删正文 |
| 227 | `ql_get_sms_index` | `0x06AB8F8F` | 高价值可封装候选 | [推] 可用于待收件索引核对，需确认存储、数量上限和空列表 |
| 228 | `ql_sms_send_pdu` | `0x06AB901B` | 明确拒绝封装 | [推] 裸 PDU 会实际发信，缺长短信分段、计费与重试约束 |
| 229 | `ql_set_sms_center_address_ex` | `0x06AB8871` | 明确拒绝封装 | [推] 另一写短信中心入口，影响持久配置和路由 |
| 230 | `ql_pdu_decode` | `0x06AB6AE9` | 低优先级/与本平台无关 | [推] HAL 已有 Rust Pdu 解码，底座输出寿命未证 |
| 231 | `ql_sms_delete_msg_ex` | `0x06AB86F1` | 明确拒绝封装 | [推] 扩展删除缺作用范围保证，保留单索引 #219 |
| 232 | `ql_get_sms_msg_mode` | `0x06AB7B33` | 已封装进 HAL/RT | [核] sms 在操作前查询原有消息模式以便恢复 |
| 233 | `ql_get_sms_code_mode` | `0x06AB7C05` | 低优先级/与本平台无关 | [推] 可查询编码模式，现有收发已按 PDU 明确编码 |
| 234 | `ql_get_sms_save_location_and_nums` | `0x06AB8907` | 已封装进 HAL/RT | [核] sms::usage 用三组各 12 B 输出读取 CPMS 的读写接收状态 |
| 235 | `ql_sms_get_msg_status` | `0x06AB9083` | 已封装进 HAL/RT | [核] sms::is_ready 仅把 0 视为本地已就绪，不保证送达 |
| 236 | — | `0x06AB99F9` | 明确拒绝封装 | [核] `0x88DE4C9A` 写全局槽 0x06BDF3FC，[未] 回调签名和排空次序 |

### lwIP 与地址

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 237 | `lwip_accept` | `0x065FB663` | 已封装进 HAL/RT | [核] net::lwip 接收非阻塞连接，子流借用监听器 |
| 238 | `lwip_bind` | `0x065FBBBB` | 已封装进 HAL/RT | [核] net::lwip 为 UDP 和 TCP 监听绑定 IPv4 地址 |
| 239 | `lwip_shutdown` | `0x065FE623` | 已封装进 HAL/RT | [核] 可关一个或两个方向，net::lwip 仅半关闭 TCP 写方向，保留读端 |
| 240 | `lwip_close` | `0x065FBEEB` | 已封装进 HAL/RT | [核] net::lwip 释放套接字，错误和取消路径也需关闭 |
| 241 | `lwip_connect` | `0x065FC0C3` | 已封装进 HAL/RT | [核] net::lwip 非阻塞连接，随后核对 TCP 状态和 SO_ERROR |
| 242 | `lwip_getsockname` | `0x065FE985` | 已封装进 HAL/RT | [核] net::lwip 取本地 IPv4 地址，检查回填长度 |
| 243 | `lwip_getpeername` | `0x065FE981` | 高价值可封装候选 | [推] 对端诊断可用，待核 sockaddr 容量与断开后的错误语义 |
| 244 | `lwip_setsockopt` | `0x06600345` | 高价值可封装候选 | [推] 仅 FFI。可评估有限的套接字选项，须逐项验证编号、参数与生效范围 |
| 245 | `lwip_getsockopt` | `0x065FF2E7` | 已封装进 HAL/RT | [核] net::lwip 查询 SO_ERROR，结合 #274 判断连接结果 |
| 246 | `lwip_listen` | `0x065FC4C7` | 已封装进 HAL/RT | [核] net::lwip TCP 监听，绑定和接入由监听器管理 |
| 247 | `lwip_recv` | `0x065FCF67` | 已封装进 HAL/RT | [核] net::lwip TCP 接收，保留 EOF 与暂不可读的差别 |
| 248 | `lwip_recvfrom` | `0x065FC6B5` | 已封装进 HAL/RT | [核] net::datagram 单包接收并检查来源和长度 |
| 249 | `lwip_send` | `0x065FD6AF` | 已封装进 HAL/RT | [核] net::lwip TCP 按实际发送量处理短写 |
| 250 | `lwip_sendto` | `0x065FD359` | 已封装进 HAL/RT | [核] net::datagram 指定 IPv4 对端发送整包 |
| 251 | `lwip_socket` | `0x065FD885` | 已封装进 HAL/RT | [核] net::lwip 创建套接字，后续配置非阻塞模式 |
| 252 | `lwip_select` | `0x065FDF5D` | 已封装进 HAL/RT | [核] net::lwip 以最多 20 ms 分片等待，避免长期独占全局锁 |
| 253 | — | `0x065FDF15` | 明确拒绝封装 | [核] `0xF1E3EE7C` 关中断扫描并分配描述符，缺配套归还和占用隔离 |
| 254 | `lwip_ioctl` | `0x065FF7E3` | 已封装进 HAL/RT | [核] net::datagram 用 FIONREAD 查询长度，避免短读后残留数据 |
| 255 | `lwip_read` | `0x065FCF59` | 低优先级/与本平台无关 | [核] 以 flags=0、无来源地址转 #248，流读取已有 #247 |
| 256 | `lwip_write` | `0x065FDB7F` | 低优先级/与本平台无关 | [核] 按描述符类型分流，其中一路仅接受 8 B，TCP 写已走 #249 |
| 257 | `lwip_fcntl` | `0x06600893` | 已封装进 HAL/RT | [核] net::lwip 设置非阻塞，供同步与异步统一等待 |
| 258 | — | `0x0664EF0D` | 低优先级/与本平台无关 | [核] `0x7A162F94` 按编号选网卡后转内部解析，已用 #259 |
| 259 | `lwip_getaddrinfo_with_pcid` | `0x0664F911` | 已封装进 HAL/RT | [核] 无默认网卡时经 net::lwip 指定 PCID 1 解析 |
| 260 | `lwip_freeaddrinfo` | `0x0664EF2F` | 已封装进 HAL/RT | [核] 解析完成后按底座约定释放结果链，禁止单独释放内嵌地址 |
| 261 | `ipaddr_addr` | `0x066485C1` | 低优先级/与本平台无关 | [推] IPv4 文本转换可用 core::net，避免错误值与广播地址混淆 |
| 262 | `ipaddr_aton` | `0x066484AD` | 低优先级/与本平台无关 | [推] 已有 Rust IPv4 解析，省去 NUL 和字节序适配 |
| 263 | `ipaddr_ntoa` | `0x06648653` | 明确拒绝封装 | [核] 固定传 0x06EE66E8 和容量 16，共享 IPv4 字符串可能被覆盖 |
| 264 | `ip6addr_aton` | `0x0664B3F1` | 低优先级/与本平台无关 | [推] 暂无完整 IPv6 套接字路径，地址解析可独立实现 |
| 265 | `ip6addr_ntoa` | `0x0664B5E1` | 低优先级/与本平台无关 | [推] IPv6 格式化已有 Rust 支持，外部返回缓冲寿命未定 |
| 266 | `inet_pton` | `0x06649803` | 低优先级/与本平台无关 | [推] IP 文本解析可由标准核库处理，无需另接 C 地址族 |
| 267 | `inet_ntop` | `0x06649659` | 低优先级/与本平台无关 | [推] IP 格式化已有有界 Rust 路径，避免底座字符串契约 |
| 268 | — | `0x06AD9C4D` | 低优先级/与本平台无关 | [核] `0x1F4152AC` 仅生成候选端口，未实际 bind，不能保证独占 |
| 269 | `ql_get_soc_errno` | `0x06AD9C51` | 已封装进 HAL/RT | [核] net::lwip 在全局锁内读取 errno |
| 270 | `lwip_gethostbyname` | `0x0664EF09` | 明确拒绝封装 | [推] 共享 hostent 的寿命与回收未核，已有 #259/#273 配对释放 |
| 271 | `netif_find_by_pcid` | `0x06628201` | 明确拒绝封装 | [推] 直接暴露底座网卡指针无法保障生命周期 |
| 272 | `netif_get_default_nw` | `0x06ACB0A7` | 已封装进 HAL/RT | [核] net::lwip 仅判空以选择 DNS 入口，不释放或外借网卡 |
| 273 | `lwip_getaddrinfo` | `0x0664F901` | 已封装进 HAL/RT | [核] 有默认网卡时按 IPv4 hints 解析，结果用 #260 回收 |
| 274 | `lwip_getTcpState` | `0x06600979` | 已封装进 HAL/RT | [核] net::lwip 读取 PCB 状态，4 表示 ESTABLISHED |

### 引脚与总线

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 275 | `ql_gpio_init` | `0x06A53F89` | 已封装进 HAL/RT | [核] gpio 和 pwm 初始化已取得所有权的芯片 GPIO |
| 276 | `ql_gpio_deinit` | `0x06A5407B` | 已封装进 HAL/RT | [核] gpio 和 pwm 在释放路径反初始化引脚 |
| 277 | `ql_gpio_set_level` | `0x06A5409F` | 已封装进 HAL/RT | [核] gpio 输出按芯片号写电平 |
| 278 | `ql_gpio_get_level` | `0x06A540D7` | 已封装进 HAL/RT | [核] gpio 读单字节电平，以返回码判断成败 |
| 279 | `ql_gpio_set_direction` | `0x06A540FB` | 已封装进 HAL/RT | [核] Flex 等通过 gpio 调整方向，限所持引脚 |
| 280 | `ql_gpio_get_direction` | `0x06A5412D` | 高价值可封装候选 | [推] 仅 FFI。可核对方向读回，需确认读取反映缓存还是硬件 |
| 281 | `ql_gpio_set_pull` | `0x06A54151` | 已封装进 HAL/RT | [核] gpio 设置上下拉，遵守板级引脚约束 |
| 282 | `ql_gpio_get_pull` | `0x06A54183` | 高价值可封装候选 | [推] 仅 FFI。读回上下拉可诊断接线，需核对枚举与复用影响 |
| 283 | `ql_eint_register` | `0x06A541A9` | 已封装进 HAL/RT | [核] ExtiInput 在所属引脚安装静态 IRQ 或 wake 回调 |
| 284 | `ql_eint_unregister` | `0x06A5435D` | 已封装进 HAL/RT | [核] ExtiInput 完成和取消时先停用后注销 |
| 285 | `ql_eint_enable` | `0x06A545F5` | 已封装进 HAL/RT | [核] ExtiInput 对 GPIO27（芯片 37）使能普通中断 |
| 286 | `ql_eint_disable` | `0x06A54625` | 已封装进 HAL/RT | [核] ExtiInput 对 GPIO27 停用普通中断并清理 |
| 287 | `ql_eint_enable_wakeup` | `0x06A5465B` | 已封装进 HAL/RT | [核] ExtiInput 其余适用引脚走唤醒使能，接收芯片号及触发模式 |
| 288 | `ql_eint_disable_wakeup` | `0x06A5468B` | 已封装进 HAL/RT | [核] ExtiInput 清理唤醒源，下层固定传模式 3 |
| 289 | `ql_check_pin_net_mode` | `0x06A546B9` | 已封装进 HAL/RT | [核] gpio 对网络灯共享引脚协调模式，受引脚令牌约束 |
| 290 | `ql_netlight_enable` | `0x06A546BF` | 明确拒绝封装 | [核] 读取失败或值变更时写 net_status_cfg.nvm，不能承诺易失切换 |
| 291 | `ql_netlight_state_get` | `0x06A546C3` | 低优先级/与本平台无关 | [核] 读取 net_status_cfg.nvm 一字节，不能代表实际引脚电平 |
| 292 | `ql_spi_init` | `0x06AD9E75` | 已封装进 HAL/RT | [核] Spi0/Spi1 映射底座 0/2，SPI1 与 PCM 共脚 |
| 293 | `ql_spi_write_read` | `0x06AD9F67` | 已封装进 HAL/RT | [核] spi 与异步 worker 按接收指针在前、发送在后传递 |
| 294 | `ql_spi_write` | `0x06AD9EAD` | 已封装进 HAL/RT | [核] spi 和 worker 调用同步写，取消不外借栈缓冲 |
| 295 | `ql_spi_read` | `0x06AD9F07` | 已封装进 HAL/RT | [核] spi 和 worker 使用独立读路径 |
| 296 | `ql_i2c_init` | `0x06AD953B` | 已封装进 HAL/RT | [核] I2c0 初始化固定端口 0，外部上拉由板级提供 |
| 297 | `ql_i2c_write` | `0x06AD9623` | 低优先级/与本平台无关 | [推] HAL 已有带命令区的 #299，单独再接写入口缺少增益 |
| 298 | `ql_i2c_read` | `0x06AD96F3` | 低优先级/与本平台无关 | [推] HAL 已有 #300，重复读入口的总线相位仍需核实 |
| 299 | `ql_i2c_write_ext` | `0x06AD999D` | 已封装进 HAL/RT | [核] I2c0 和 worker 传命令区与载荷，控制两段长度 |
| 300 | `ql_i2c_read_ext_delay` | `0x06AD9A71` | 已封装进 HAL/RT | [核] I2c0 和 worker 传命令区、接收区及延迟参数 |

### PWM、采样、USB 检测和音频

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 301 | `ql_pwm_enable` | `0x06ADA041` | 已封装进 HAL/RT | [核] PWM 仅使能绑定的芯片 GPIO 117、118 或 126 |
| 302 | `ql_pwm_disable` | `0x06ADA0B1` | 已封装进 HAL/RT | [核] PWM 停用时处理 117 和 118 共用时钟 |
| 303 | `ql_pwm_config_plus_ex` | `0x06ADA1DF` | 已封装进 HAL/RT | [核] PWM 配置分频、脉宽、周期及源时钟，校验范围 |
| 304 | `ql_adc_init` | `0x06AD9D21` | 已封装进 HAL/RT | [核] Adc 由单例令牌初始化共享转换器 |
| 305 | `ql_adc_read` | `0x06AD9DCB` | 已封装进 HAL/RT | [核] Adc 仅读两路，u16 输出，返回 1 表示读成功 |
| 306 | — | `0x06AD9D51` | 明确拒绝封装 | [核] `0x32EAC1C2` 触及 PMIC bank 2 寄存器 1 和 6，电源影响未核 |
| 307 | `ql_adc_deinit` | `0x06AD9D3B` | 已封装进 HAL/RT | [核] Adc 清理路径释放底座单例 |
| 308 | `ql_usb_get_connect_state` | `0x06ADA971` | 已封装进 HAL/RT | [核] pm::usb_connect_state 获取连接态，内部有互斥量，可能返回 −1 |
| 309 | `ql_usbdect_register_cb` | `0x06ADA975` | 高价值可封装候选 | [核] 仅 FFI。单槽拒绝空回调或占用，需静态通知与代际隔离 |
| 310 | `ql_usbdect_unregister_cb` | `0x06ADA979` | 高价值可封装候选 | [核] 仅 FFI。清全局槽即返回，不能证明正在执行的调用已结束 |
| 311 | `ql_pcm_open` | `0x06ADA9E3` | 已封装进 HAL/RT | [核] audio 独占播放或录音，配置三字，底座分配句柄 |
| 312 | `ql_pcm_read` | `0x06ADAB2D` | 已封装进 HAL/RT | [核] audio::Recorder 按单声道 320 或 640 B 整块接收 |
| 313 | `ql_pcm_write` | `0x06ADAAEF` | 已封装进 HAL/RT | [核] audio 以复制模式整块写入，拥塞重试无总截止时间 |
| 314 | `ql_pcm_close` | `0x06ADAA93` | 已封装进 HAL/RT | [核] audio 关闭外层句柄，内层异步收尾，不能承诺尾音排空 |
| 315 | `ql_set_volume` | `0x06ADA97D` | 明确拒绝封装 | [核] 日志轮询可能无期限，另有全局校准表与共享 IPC 操作 |
| 316 | `ql_get_volume` | `0x06ADA9A3` | 已封装进 HAL/RT | [核] audio::volume 查询缓存级别，不能据此认定实际输出增益 |
| 317 | `ql_pcm_play_cb` | `0x06ADAB6D` | 已封装进 HAL/RT | [核] audio::Playback 用单次静态入口和代际隔离，最多 64 次注册 |
| 318 | — | `0x06ADABB3` | 明确拒绝封装 | [核] `0x084514A6` 键码表产生双频音，共享回调与无期限等待，无法保证停止排空 |
| 319 | — | `0x06ADAC09` | 明确拒绝封装 | [核] `0xA67CE8B2` 两个频率参数共用底座音调对象，入口忽略下层失败 |
| 320 | — | `0x06ADAC3B` | 明确拒绝封装 | [核] `0xC773B1B4` 写 0x06B28208 共享状态，[未] 物理用途，不能作为选路 |
| 321 | `ql_mute_voicecall` | `0x06ADAC3F` | 明确拒绝封装 | [核] 通话静音按 8 位计数等待，阈值超 255 时可能无限循环 |
| 322 | — | `0x06ADACCF` | 明确拒绝封装 | [核] `0x89A34594` 改两个全局槽，音轨与音调共用，注销和在途回调无隔离 |

### 日志与裸存储

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 323 | `_ql_os_log_print` | `0x06AC9DA9` | 低优先级/与本平台无关 | [推] 系统日志格式化依赖厂商日志上下文，已有应用控制台 |
| 324 | `_ql_fs_log_print` | `0x06AC9DBF` | 低优先级/与本平台无关 | [推] 厂商文件日志的阻塞和存储开销未核，应用自行选择日志目的地 |
| 325 | `_ql_app_log_print` | `0x06AC9DD5` | 低优先级/与本平台无关 | [推] 现有控制台能输出格式化内容，不需要额外的 C 可变参数调用 |
| 326 | `ql_log_mask_set` | `0x06AC9DEB` | 明确拒绝封装 | [推] 改全局掩码会影响底座和其他任务的诊断 |
| 327 | `_ql_assert` | `0x06AC9E0B` | 明确拒绝封装 | [推] 主动触发底座断言会打断整机，已有 RT 异常记录机制 |
| 328 | `seagull_uart_putc` | `0x0683DA2F` | 明确拒绝封装 | [推] 占用调试串口，轮询与 UART0 所有权无法隔离 |
| 329 | `debug_printf_lock` | `0x06AC9CE7` | 明确拒绝封装 | [推] 持有底座全局打印锁会带来锁序及跨任务阻塞问题 |
| 330 | `debug_printf_unlock` | `0x06AC9CF9` | 明确拒绝封装 | [推] 缺成对所有权约束，不能代替其他任务释放打印锁 |
| 331 | — | `0x067631F5` | 低优先级/与本平台无关 | [核] `0xA1B9D792` 读取 [UART0 普通日志禁用位](uart_debug_abi.md) `0x06B212FF` |
| 332 | `ql_debug_log_enable` | `0x0683DA5B` | 明确拒绝封装 | [核] 清除普通日志禁用字节，不能恢复原模式和初始化状态 |
| 333 | `ql_debug_log_disable` | `0x0683DA63` | 明确拒绝封装 | [核] 清初始化字、置禁用字节，不能阻断 #328 和异常输出 |
| 334 | `seagull_uart_init_py` | `0x0683D9C3` | 明确拒绝封装 | [推] 初始化调试串口可能覆盖底座已有控制台配置 |
| 335 | `ql_norflash_do_read` | `0x06AB6639` | 明确拒绝封装 | [推] 裸 NOR 读取没有应用卷隔离，缺允许访问的分区边界 |
| 336 | `ql_norflash_do_write` | `0x06AB663F` | 明确拒绝封装 | [推] 裸写可能覆盖系统分区，未建立掉电恢复契约 |
| 337 | `ql_norflash_do_erase` | `0x06AB6645` | 明确拒绝封装 | [推] 裸擦除不具备应用文件级所有权和回退保证 |
| 338 | `ql_norflash_do_erase_4k` | `0x06AB664B` | 明确拒绝封装 | [推] 即使限定 4 KiB 也不能保证擦除单元仅属应用 |

### TLS 上下文、配置和收发

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 339 | `mbedtls_net_free` | `0x06AD4B6D` | 低优先级/与本平台无关 | [核] 处理有效 fd 时先调 #239(双向) 再调 #240，与 HAL 的关闭所有权冲突 |
| 340 | `mbedtls_x509_crt_free` | `0x06AC7F81` | 已封装进 HAL/RT | [核] net::tls 会话析构释放 CA 链 |
| 341 | `mbedtls_pk_free` | `0x06AC2D75` | 低优先级/与本平台无关 | [推] 未单独持有 PK 对象，无需独立释放 |
| 342 | `mbedtls_ssl_free` | `0x06A7AAF1` | 已封装进 HAL/RT | [核] net::tls 释放 SSL 上下文及底座内部资源 |
| 343 | `mbedtls_ssl_config_free` | `0x06A7AC9B` | 已封装进 HAL/RT | [核] net::tls 在 SSL 对象后释放配置 |
| 344 | `mbedtls_ctr_drbg_free` | `0x06AC2685` | 已封装进 HAL/RT | [核] net::tls 负责回收当前会话的 DRBG 对象 |
| 345 | `mbedtls_entropy_free` | `0x06AC27F5` | 已封装进 HAL/RT | [核] net::tls 在 DRBG 后释放熵上下文 |
| 346 | `mbedtls_net_init` | `0x06AD48C9` | 低优先级/与本平台无关 | [推] 已用 HAL socket 和自有 BIO，未引入另一个网络对象 |
| 347 | `mbedtls_ssl_init` | `0x06A79B67` | 已封装进 HAL/RT | [核] net::tls 初始化调用方提供的 SSL 工作区 |
| 348 | `mbedtls_ssl_config_init` | `0x06A7ABB7` | 已封装进 HAL/RT | [核] net::tls 初始化独立配置工作区 |
| 349 | `mbedtls_ctr_drbg_init` | `0x06AC238D` | 已封装进 HAL/RT | [核] net::tls 初始化独立 DRBG 工作区 |
| 350 | `mbedtls_x509_crt_init` | `0x06AC832D` | 已封装进 HAL/RT | [核] net::tls 初始化 CA 链，所有失败分支交会话回收 |
| 351 | `mbedtls_pk_init` | `0x06AC2D6D` | 低优先级/与本平台无关 | [推] 当前客户端不独立构造 PK 上下文 |
| 352 | `mbedtls_entropy_init` | `0x06AC27B3` | 已封装进 HAL/RT | [核] net::tls 初始化熵上下文，注册两个回调，无硬件来源证明 |
| 353 | `mbedtls_debug_set_threshold` | `0x06A7B1E9` | 明确拒绝封装 | [推] 全局调试阈值可能影响并发业务和隐私 |
| 354 | `mbedtls_ssl_conf_dbg` | `0x06A79D99` | 明确拒绝封装 | [推] 调试回调涉及敏感日志、上下文寿命与重入 |
| 355 | `mbedtls_ctr_drbg_seed` | `0x06AC266D` | 已封装进 HAL/RT | [核] net::tls 播种失败返回错误，不继续握手 |
| 356 | `mbedtls_x509_crt_parse` | `0x06AC83C3` | 已封装进 HAL/RT | [核] net::tls 接收调用方提供的带终止符 PEM，检查解析结果 |
| 357 | `mbedtls_x509_crt_parse_file` | `0x06AC84A7` | 低优先级/与本平台无关 | [推] 当前工作区接收内存证书，不依赖底座路径解析 |
| 358 | `mbedtls_pk_parse_keyfile` | `0x06AC3C93` | 明确拒绝封装 | [推] 文件私钥涉及路径授权、保管和清理，超出客户端现有所有权 |
| 359 | `mbedtls_ssl_conf_psk` | `0x06A79E47` | 低优先级/与本平台无关 | [推] 预共享凭据配置需要独立的凭据生命周期和业务需求 |
| 360 | `mbedtls_net_connect` | `0x06AD48D5` | 明确拒绝封装 | [推] 另一个网络连接路径会脱离 HAL 的描述符管理和超时策略 |
| 361 | `mbedtls_net_set_block` | `0x06AD4A0F` | 明确拒绝封装 | [推] 开启阻塞模式会破坏反应器的非阻塞约束 |
| 362 | `mbedtls_ssl_config_defaults` | `0x06A7ABBD` | 已封装进 HAL/RT | [核] net::tls 使用客户端默认配置，未支持服务端握手 |
| 363 | `mbedtls_ssl_conf_verify` | `0x06A79D81` | 明确拒绝封装 | [推] 外部验证回调涉及安全策略与借用对象寿命，现有客户端不提供 |
| 364 | `mbedtls_ssl_conf_authmode` | `0x06A79D75` | 已封装进 HAL/RT | [核] net::tls 按显式校验策略配置，常规路径要求证书验证 |
| 365 | `mbedtls_ssl_conf_rng` | `0x06A79D87` | 已封装进 HAL/RT | [核] net::tls 注册本次会话的 #379 与 DRBG 上下文 |
| 366 | `mbedtls_ssl_conf_ca_chain` | `0x06A79E39` | 已封装进 HAL/RT | [核] net::tls 将解析后的 CA 链绑定到本次配置 |
| 367 | `mbedtls_ssl_conf_own_cert` | `0x06A79E35` | 高价值可封装候选 | [推] 双向 TLS 候选，需证明客户端凭据和证书链的完整借用与回收 |
| 368 | `mbedtls_ssl_conf_read_timeout` | `0x06A79DB7` | 低优先级/与本平台无关 | [推] 当前采用自有 BIO 和 HAL 超时策略，不能假设底座读取超时涵盖握手 |
| 369 | `mbedtls_ssl_setup` | `0x06A79BA9` | 已封装进 HAL/RT | [核] net::tls 绑定配置并申请记录缓冲，失败由守卫清理 |
| 370 | `mbedtls_ssl_conf_ciphersuites` | `0x06A79DF7` | 低优先级/与本平台无关 | [推] 当前使用底座客户端默认策略，独立列表另需静态寿命和互操作验证 |
| 371 | `mbedtls_ssl_set_hostname` | `0x06A79F45` | 已封装进 HAL/RT | [核] net::tls 校验主机名并传入有界终止串 |
| 372 | `mbedtls_ssl_set_bio` | `0x06A79D9F` | 已封装进 HAL/RT | [核] net::tls 安装自有 BIO 回调，网络句柄仍由 HAL 管理 |
| 373 | `mbedtls_ssl_handshake` | `0x06A7A125` | 已封装进 HAL/RT | [核] net::tls 调客户端握手，保留重试与错误语义 |
| 374 | `mbedtls_ssl_get_verify_result` | `0x06A7A047` | 已封装进 HAL/RT | [核] net::tls 核对证书校验标志后才接受已认证连接 |
| 375 | `mbedtls_ssl_close_notify` | `0x06A7A8DF` | 已封装进 HAL/RT | [核] net::tls 按会话状态发送关闭通知 |
| 376 | `mbedtls_ssl_write` | `0x06A7A847` | 已封装进 HAL/RT | [核] net::tls 写明文，按实际长度处理短写和暂忙 |
| 377 | `mbedtls_ssl_read` | `0x06A7A2EF` | 已封装进 HAL/RT | [核] net::tls 读取记录并转换错误，保持调用方缓冲所有权 |
| 378 | `mbedtls_entropy_func` | `0x06AC290F` | 已封装进 HAL/RT | [核] net::tls 把该函数地址交 #355，作为播种回调 |
| 379 | `mbedtls_ctr_drbg_random` | `0x06AC2773` | 已封装进 HAL/RT | [核] net::tls 把该函数地址交 #365，属软件 DRBG 接口 |
| 380 | `mbedtls_net_recv_timeout` | `0x06AD4A91` | 低优先级/与本平台无关 | [推] 默认接收超时回调无法复用现有 HAL 等待与锁策略 |
| 381 | `mbedtls_net_send` | `0x06AD4B25` | 低优先级/与本平台无关 | [推] 已用自有 BIO 发送以统一管理 lwIP 锁和 errno |
| 382 | `mbedtls_net_recv` | `0x06AD4A4B` | 低优先级/与本平台无关 | [推] 已用自有 BIO 接收以复用非阻塞 socket |
| 383 | `mbedtls_ssl_conf_max_version` | `0x06A79FEB` | 已封装进 HAL/RT | [核] net::tls 限最高协议版本为 TLS 1.2 |
| 384 | `mbedtls_ssl_conf_min_version` | `0x06A79FF3` | 已封装进 HAL/RT | [核] net::tls 限最低协议版本为 TLS 1.2 |
| 385 | `mbedtls_pk_parse_key` | `0x06AC3A27` | 低优先级/与本平台无关 | [推] 独立私钥解析需先建立凭据保管与销毁约定 |

### TLS 扩展、通用库和专有协议

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 386 | `mbedtls_ssl_list_ciphersuites` | `0x06AC96B5` | 高价值可封装候选 | [推] 可诊断支持的套件，需核对返回表长度和生命周期 |
| 387 | `mbedtls_ssl_get_ciphersuite_name` | `0x06AC96EB` | 高价值可封装候选 | [推] 套件名诊断需证明返回字符串的终止与有效期 |
| 388 | `mbedtls_net_set_nonblock` | `0x06AD4A2D` | 低优先级/与本平台无关 | [推] fd 已由 #257 设置，额外 net 对象没有独立所有权 |
| 389 | `mbedtls_x509_crt_verify_info` | `0x06AC8D07` | 高价值可封装候选 | [推] 校验失败详情有诊断价值，需限制输出容量并检查截断 |
| 390 | `mbedtls_ssl_get_alpn_protocol` | `0x06A79FE5` | 高价值可封装候选 | [推] 读取 ALPN 协商结果，须在会话释放前受限复制 |
| 391 | `mbedtls_ssl_conf_alpn_protocols` | `0x06A79FAF` | 高价值可封装候选 | [推] ALPN 候选，需保留协议数组与所有字符串直至会话结束 |
| 392 | `mbedtls_x509_crt_parse_der` | `0x06AC8335` | 已封装进 HAL/RT | [核] net::tls 从内存解析指定长度的 DER 证书 |
| 393 | `mbedtls_x509_crt_info` | `0x06AC8953` | 低优先级/与本平台无关 | [推] 通用证书信息格式化可能泄露身份且占用缓冲较大 |
| 394 | `mbedtls_ssl_handshake_step` | `0x06A7A103` | 低优先级/与本平台无关 | [推] 已走 #373，单步入口未证明具有实时等待上限 |
| 395 | `mbedtls_ssl_get_peer_cert` | `0x06A7A0B5` | 明确拒绝封装 | [推] 不能把底座持有的证书指针以无生命周期对象交给应用 |
| 396 | `mbedtls_mpi_write_string` | `0x06A7CCCB` | 低优先级/与本平台无关 | [推] 多精度整数的文本输出不属于现有 TLS 流接口 |
| 397 | `mbedtls_pk_get_type` | `0x06AC2F9F` | 低优先级/与本平台无关 | [推] 独立 PK 类型查询依赖额外上下文 |
| 398 | `mbedtls_ssl_get_bytes_avail` | `0x06A7A03B` | 高价值可封装候选 | [推] 可辅助判断缓存明文，须核对零长度和关闭后的语义 |
| 399 | `mbedtls_base64_decode` | `0x06ACB50D` | 低优先级/与本平台无关 | [推] Base64 解码用途有限，还需核实输出上限 |
| 400 | `mbedtls_pk_parse_public_key` | `0x06AC3FC7` | 高价值可封装候选 | [推] 可用于独立公钥验签，须先核对象大小、所有权和编码边界 |
| 401 | `mbedtls_pk_can_do` | `0x06AC2DDB` | 低优先级/与本平台无关 | [推] 当前未向用户公开 PK 对象，单独能力判断收益低 |
| 402 | `mbedtls_md_info_from_type` | `0x06AC2A59` | 高价值可封装候选 | [推] 一次性摘要的描述符查询，须核实枚举和静态有效期 |
| 403 | `mbedtls_md` | `0x06AC2B41` | 高价值可封装候选 | [推] 可用于小块完整性检查，需验证输出容量和标准向量互操作 |
| 404 | `mbedtls_pk_verify` | `0x06AC2E2D` | 高价值可封装候选 | [推] 独立验签候选，需验证对象寿命、错误码和互操作性 |
| 405 | `mbedtls_md5` | `0x06AD0B51` | 明确拒绝封装 | [推] 遗留摘要不用于固件认证，缺其他必要使用场景 |
| 406 | `mbedtls_aes_setkey_dec` | `0x06AC1621` | 低优先级/与本平台无关 | [推] 仅有解密方向配置，尚不构成完整的独立对象接口 |
| 407 | `mbedtls_aes_free` | `0x06AC1439` | 低优先级/与本平台无关 | [推] 无独立 AES 对象所有者，清理入口需与初始化配对 |
| 408 | `mbedtls_aes_init` | `0x06AC1431` | 低优先级/与本平台无关 | [推] 缺独立对象布局和生命周期契约 |
| 409 | `mbedtls_aes_crypt_cbc` | `0x06AC1F63` | 低优先级/与本平台无关 | [推] 单一 CBC 入口不构成应用所需的认证通信接口 |
| 410 | `mbedtls_mpi_read_string` | `0x06A7C553` | 低优先级/与本平台无关 | [推] 多精度整数输入超出当前客户端的需求 |
| 411 | `mbedtls_mpi_init` | `0x06A7B8F3` | 低优先级/与本平台无关 | [推] 未建立独立 MPI 存储与分配所有权 |
| 412 | `mbedtls_mpi_free` | `0x06A7B8FF` | 低优先级/与本平台无关 | [推] 必须由已初始化的 MPI 所有者配对使用 |
| 413 | `mbedtls_rsa_init` | `0x06AC44B5` | 低优先级/与本平台无关 | [推] 独立 RSA 对象的布局和存储预算未核 |
| 414 | `mbedtls_rsa_free` | `0x06AC44D5` | 低优先级/与本平台无关 | [推] 不独立持有 RSA 对象，无需另行释放 |
| 415 | `mbedtls_rsa_import` | `0x06AC418D` | 低优先级/与本平台无关 | [推] 独立对象导入涉及凭据管理，客户端当前无此需求 |
| 416 | `mbedtls_rsa_complete` | `0x06AC4357` | 低优先级/与本平台无关 | [推] 依赖已初始化并正确导入的对象，缺独立调用场景 |
| 417 | `mbedtls_rsa_pkcs1_sign` | `0x06AC5485` | 低优先级/与本平台无关 | [推] 签名依赖受控私钥生命周期，超出现有 TLS 客户端需求 |
| 418 | `mbedtls_rsa_get_len` | `0x06AC44D1` | 低优先级/与本平台无关 | [推] 单独长度查询依赖已构造的底座对象 |
| 419 | `mbedtls_rsa_pkcs1_encrypt` | `0x06AC4C83` | 低优先级/与本平台无关 | [推] 独立加密入口缺受支持的高层消息协议和对象约定 |
| 420 | `mbedtls_rsa_pkcs1_decrypt` | `0x06AC50B5` | 低优先级/与本平台无关 | [推] 独立解密入口需要受控凭据和输出缓冲契约 |
| 421 | `mbedtls_ssl_conf_max_frag_len` | `0x06A7A007` | 高价值可封装候选 | [推] 可评估 TLS 分片协商，需实测堆占用及对端兼容性 |
| 422 | `mbedtls_ssl_session_reset` | `0x06A79D45` | 高价值可封装候选 | [推] 可探索连接复用，须证明复位后证书、BIO 和缓冲寿命 |
| 423 | `mbedtls_ssl_set_session` | `0x06A79DC9` | 低优先级/与本平台无关 | [推] 恢复会话依赖独立会话对象，未建立成套释放约定 |
| 424 | `mbedtls_ssl_get_session` | `0x06A7A0C3` | 低优先级/与本平台无关 | [推] 拷贝会话可能分配附属资源，未见配对会话释放导出 |
| 425 | `quec_ecdsa_pub_verifysign` | `0x06AC99E5` | 高价值可封装候选 | [推] 厂商 ECDSA 验签候选，需核对格式、来源与失败语义 |
| 426 | `tlv_set_token` | `0x06AA68FD` | 明确拒绝封装 | [推] 修改共享 token 的影响范围和持久化方式未核 |
| 427 | `tlv_encode_info` | `0x06AA6CBD` | 低优先级/与本平台无关 | [推] 专有 TLV 编码依赖配套协议和长度约定 |
| 428 | `tlv_make_md5_value` | `0x06AA6A7B` | 低优先级/与本平台无关 | [推] 厂商协议中的 MD5 字段不作通用认证接口 |
| 429 | `parse_response_info` | `0x06AA6F15` | 低优先级/与本平台无关 | [推] 专有应答解析依赖未知消息布局和缓冲所有权 |

### 以太网与 NV 文件

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 430 | `yt8512h_ethnetif_register` | `0x06ADB0DF` | 已封装进 HAL/RT | [核] EthNetif::register 核对 PHY 与注册态后显式调用，可能写 NV |
| 431 | `yt8512h_ethnetif_set_addr` | `0x06ADAE81` | 已封装进 HAL/RT | [核] EthNetif::set_static 传三个有界 IPv4 文本参数 |
| 432 | `yt8512h_ethnetif_set_dns` | `0x06ADAF35` | 已封装进 HAL/RT | [核] EthNetif::set_dns 设本接口 DNS，不能保证成为全局默认 |
| 433 | `yt8512h_ethnetif_set_up` | `0x06ADAF9D` | 已封装进 HAL/RT | [核] EthNetif::set_up(true) 请求 TCPIP 线程启用网卡，等待无总界 |
| 434 | `yt8512h_ethnetif_set_down` | `0x06ADAFA7` | 已封装进 HAL/RT | [核] EthNetif::set_up(false) 修改管理状态，不能证明 PHY 已断电 |
| 435 | `yt8512h_ethnetif_dhcp` | `0x06ADAFB1` | 已封装进 HAL/RT | [核] EthNetif::dhcp 启动客户端并清原地址，轮询次数不限定总时长 |
| 436 | `yt8512h_ethnetif_ipconfig` | `0x06ADB065` | 低优先级/与本平台无关 | [核] 返回八字含底座指针，现有 ip_config 读 RAM，不调用此导出 |
| 437 | `yt8512h_ethnetif_set_defult_network_card` | `0x06ADB201` | 已封装进 HAL/RT | [核] EthNetif::set_default 显式切全局出口，可能触发共享配置 |
| 438 | `yt8512h_ethnetif_destroy` | `0x06ADB3C5` | 明确拒绝封装 | [核] 即使失败也可能清注册位，不能保证 DMA、时钟与旧引用已停 |
| 439 | `yt8512h_ethnetif_status` | `0x06ADB3DF` | 已封装进 HAL/RT | [核] EthNetif::status 用三字输出，含 MDIO 操作和无超时轮询 |
| 440 | `yt8512h_ethnetif_tx_rx_speed` | `0x06ADB407` | 低优先级/与本平台无关 | [核] 过期可清零且未按实际秒数归一，改用 netmgr 的驱动计数 |
| 441 | `yt8512h_ethnetif_node_list` | `0x06ADB429` | 高价值可封装候选 | [核] 最多 32 个节点，需四组缓冲，可能清过期项，不能当只读租约表 |
| 442 | `yt8512h_ethnetif_autosleep` | `0x06ADB42D` | 明确拒绝封装 | [核] 改 PHY 扩展寄存器 0x2027 的 bit15，要求有效 PHY，不能代替系统睡眠锁 |
| 443 | — | `0x06ADB431` | 低优先级/与本平台无关 | [核] `0xDBE3CE86` 仅返回 0，未见附加网卡功能 |
| 444 | `quectel_nv_fat_file_is_exist` | `0x06A62079` | 已封装进 HAL/RT | [核] fs::nv 检查应用双槽文件是否存在 |
| 445 | `quectel_nv_fat_read_file` | `0x06A622E3` | 已封装进 HAL/RT | [核] fs::nv 限长读取并检查记录，底座内部仍可分配整文件 |
| 446 | `quectel_nv_fat_write_file` | `0x06A6208B` | 已封装进 HAL/RT | [核] fs::nv 显式写入带头的非活动槽并回读验证 |
| 447 | `quectel_nv_fat_delete_file` | `0x06A628CF` | 已封装进 HAL/RT | [核] NvStore::remove_corrupt_backup 显式删除损坏备份 |

### 外挂无线、专用存储与预置项

| 编号 | 符号 | Thumb 指针 | 分类 | 证据或理由 |
|---:|---|---|---|---|
| 448 | `quec_wlan_5803w_enable` | `0x06A5346F` | 低优先级/与本平台无关 | [推] 启用外挂 5803W 需要相应电源与板级接线 |
| 449 | `quec_wlan_get_5803w_status` | `0x06A5352B` | 低优先级/与本平台无关 | [推] 外挂状态依赖已初始化 5803W，不能代表模组自带 Wi-Fi |
| 450 | `quec_wlan_set_5803w_ap_ssid` | `0x06A5354F` | 低优先级/与本平台无关 | [推] AP 名称设置需要配套 5803W 和配置所有权 |
| 451 | `quec_wlan_get_5803w_ap_ssid` | `0x06A53673` | 低优先级/与本平台无关 | [推] AP 名称读取依赖外部驱动，长度与编码待核 |
| 452 | `quec_wlan_get_5803w_ap_auth` | `0x06A5371B` | 低优先级/与本平台无关 | [推] AP 认证方式只适用于外挂 5803W |
| 453 | `quec_wlan_get_5803w_ap_security` | `0x06A53759` | 低优先级/与本平台无关 | [推] AP 安全模式只适用于外挂网络，枚举未核 |
| 454 | `quec_wlan_get_5803w_ap_password` | `0x06A53795` | 明确拒绝封装 | [推] 返回 AP 凭据会暴露敏感配置，缺访问与保密契约 |
| 455 | `quec_wlan_get_5803w_ap_channel_mode` | `0x06A537F5` | 低优先级/与本平台无关 | [推] 信道模式依赖实际 AP 和地区配置 |
| 456 | `quec_wlan_get_5803w_ap_channel` | `0x06A53831` | 低优先级/与本平台无关 | [推] 工作信道只对外接 5803W 有意义 |
| 457 | `quec_wlan_get_5803w_ap_b40acs_enable` | `0x06A53869` | 低优先级/与本平台无关 | [推] B40 自动选频状态依赖外部无线共存方案 |
| 458 | `quec_wlan_get_5803w_ap_mac` | `0x06A538A3` | 低优先级/与本平台无关 | [推] 外挂 AP 的 MAC 不是 LTE 或 RMII 地址 |
| 459 | `quec_wlan_set_5803w_ap_auth_config` | `0x06A536B1` | 低优先级/与本平台无关 | [推] 外挂 AP 凭据设置需独立授权与保管 |
| 460 | `quec_wlan_set_5803w_ap_channel_config` | `0x06A536E5` | 低优先级/与本平台无关 | [推] 外挂信道配置须验证地区和板级无线条件 |
| 461 | `quec_wlan_5803w_isconnected` | `0x06A53A57` | 低优先级/与本平台无关 | [推] 外接 WLAN 的连接态不能代替蜂窝注册态 |
| 462 | `quec_wlan_set_5803w_ldo_en_pin` | `0x06A538B3` | 明确拒绝封装 | [推] 外部 LDO 控制脚可能与已分配引脚冲突 |
| 463 | `quec_wlan_set_5803w_reset_pin` | `0x06A538BF` | 明确拒绝封装 | [推] 外挂复位脚缺板级映射及独占约束 |
| 464 | `quec_wlan_set_5803w_host_wake_wlan_pin` | `0x06A538CD` | 明确拒绝封装 | [推] 主机唤醒 WLAN 的控制脚与有效电平未确定 |
| 465 | `quec_wlan_set_5803w_wlan_wake_host_pin` | `0x06A538DB` | 明确拒绝封装 | [推] WLAN 唤醒主机涉及共享唤醒线和回调所有权 |
| 466 | `quec_wlan_init_5803w_driver` | `0x06A538E9` | 低优先级/与本平台无关 | [核] 初始化包含睡眠和驱动调用，依赖实际 5803W 硬件 |
| 467 | `quec_wlan_get_5803w_data_speed` | `0x06A53907` | 低优先级/与本平台无关 | [推] 外挂流量统计不适用于当前蜂窝和 USB 接口 |
| 468 | `quec_wlan_get_5803w_connection_list` | `0x06A539FB` | 低优先级/与本平台无关 | [推] 外挂 AP 连接清单依赖对应硬件与结果数组容量 |
| 469 | `quec_wlan_set_5803w_mac` | `0x06A53A5F` | 明确拒绝封装 | [推] 改写外挂 MAC 影响网络身份和地址唯一性 |
| 470 | `quec_wifi_set_5803w_ap_all_cfg` | `0x06A53C97` | 明确拒绝封装 | [推] 批量更改 AP 配置，凭据、持久化和回滚契约未核 |
| 471 | `quec_wifi_set_defult_network_card` | `0x06A53D55` | 明确拒绝封装 | [推] 更改全局默认网卡可能中断在用 PDP 和有线连接 |
| 472 | — | `0x06A5734F` | 明确拒绝封装 | [核] `0xF2BF232E` 检查槽 1…16 后构造头并持久写入，系统槽归属不明 |
| 473 | `ql_securedata_read` | `0x06A573DD` | 明确拒绝封装 | [核] 槽号有效不能证明数据属应用，拒绝开放通用读取 |
| 474 | — | `0x06ADADF5` | 低优先级/与本平台无关 | [核] `0x60BCEA5A` 预置项，尾跳 0x0683DA6E 打印 API 映射测试串 |
