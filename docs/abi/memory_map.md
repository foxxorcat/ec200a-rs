# EC200A 内存与地址地图（BETA0002 / BETA0905）

> 适用底座：发布标签 **BETA0002**，FBF `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin`
> （9,534,100 B），OSLO = `FALCON_CP_MIFI_TX_lzma.bin`（6,111,232 B）。
> 另一份发布包 BETA0001（FBF **BETA0606**，9,418,516 B / OSLO 6,021,120 B）是**不同底座**，
> 地址布局不同（见 `boot_abi.md` §1），不可混用。

## 1. 平台

| 项 | 值 |
|---|---|
| SoC | ASR1803S（EC200A） |
| 应用核 | **ARMv7-R**（PMSAv7 MPU，无 MMU）；不是 Cortex-A7 |
| 运行态 | 特权模式；实测 `SCTLR = 0x00E5187D`（M/C/I/Z=1，D/I cache 已开） |
| 链接/加载基址 | APP 镜像 `0x07330000`（原 QuecPython APP 的 RAM 预算区） |

## 2. Flash 布局（BETA0905 FBF 内 13 个镜像）

FBF 结构：13 条描述符表 @ `0x1a814`（stride `0x34`）；数据区基址 `0x1a6a0 + block*0x1000`；
`size @ entry+0x18`、`check32 @ entry+0x30`（XOR32，按 LE u32 覆盖 `data[0 : size & ~3]`）。

| 镜像 | FBF 块 | flash 偏移 | 大小 | 类型 | 加载/运行地址 | 备注 |
|---|---|---|---|---|---|---|
| TIMH | 0x8e3 | `0x000000` | 0x18698 | RAW | 0x0 | TIM 记录表（loader 读 rec7 → APP 目标） |
| RBLI | 0x8d3 | `0x030000` | 0x10000 | RAW | — | 引导 |
| RBLR | 0x8c3 | `0x040000` | 0x10000 | RAW | — | 引导 |
| LOGO | 0x8ba | `0x050000` | 0x8920 | RAW | flash `0x50000` → RAM `0x06E401A0`（entry `0x06E402A4`） | 第二阶段 loader（含 LZMA 解压器 `0x06E453CC`） |
| **OSLO** | **0x2e6** | **`0x060000`** | 0x5d4000 | LZMA | RAM `0x06000000..` | `FALCON_CP_MIFI_TX_lzma.bin`，解压后 6 段（§3.1） |
| FS_U | 0xa4 | `0x670000` | 0xb0000 | RAW | — | 用户文件系统（[原包 littlefs 盘面 1.1](fota_abi.md#ota-storage)，`block_size=0x1000`/`block_count=176`） |
| FS_B | 0x34 | `0x720000` | 0x70000 | RAW | — | 备份文件系统（原包 littlefs 盘面 1.1，`block_count=112`） |
| WIFI | 0x11 | `0x790000` | 0x22af0 | RAW | — | Wi-Fi 固件 |
| CALW | 0x1 | `0x7c0000` | 0xffec | RAW | — | 校准 |
| GRBI | 0x1dd | `0x7d0000` | 0x108018 | LZMA | — | 基带 |
| RFBN | 0x1dc | `0x8e0000` | 0xc08 | LZMA | — | RF 板级 |
| **APP** | **0x17c** | **`0xe70000`** | 0x5f814（原版） | **LZMA** | **`0x07330000`** | 本仓库的产物；窗口 **0x60000**（`0x17c..0x1db`，下一块 0x1dc） |
| UPTE | 0x154 | `0xf10000` | 0x27a74 | RAW | — | 升级器 |

APP 在 FBF 内：数据 @ `0x1966a0`；描述符 @ `0x1a918`（`id="\x00PPA"`、erase `0x90000`、
type `0x73`(LZMA)、blk `0x17c`、flash `0xe70000`）；`size @0x1a930`、`check32 @0x1a948`。
写入规则：`size = round_up_4(len(app.bin))`，数据补 `0xFF` 到 size、窗口其余全 `0xFF`，
`check32 = XOR32(LE u32, data[0 : size & ~3])`；原版 `size=0x5f814`、`check32=0xfea185e8`。

`0x8F0000..0xE70000` **不是空闲区**：OSLO 分区结构体（`0x06C95A40`）登记了 4 个子段
（`0x8F0000..0xA8FFFF`、`0xA90000..0xA9FFFF`、`0xAA0000..0xACFFFF`、`0xAD0000..0xE6FFFF`），
且 p4 描述表（`0x06AFA002`，27 行）有 9 项保留数据页落在其中（含 **TRFU @`0xB60000`/`0x1720`**、
`0x8F0000`、`0x920000`、`0x930000`、`0x940000`、`0x950000`、`0xAC0000`、`0xAD0000`、`0xB70000`）。

[核] `0xF00000..0xF0FFFF` 是 64 KiB 擦除记录区。另有 [FOTA 参数区](fota_abi.md) `[0xF50000,0xF53000)`，与 TRFU 分开。#336、#337 的端点检查涉及 TIMH、LOGO、OSLO、GRBI、RFBN，未覆盖 FS_U 和 FS_B。见[分区与文件接口](eth_pm_abi.md) §7。

[推] 禁止以裸擦写探测空闲空间。[未] OSLO 文件名到物理卷的映射、升级后用户配置及崩溃槽能否保留。

## 3. RAM 布局

### 3.1 OSLO 解压段（BETA0905，`FALCON_CP` 8 KiB 头 + 6 段 LZMA）

| 段 | 目标地址 | 长度 | 说明 |
|---|---|---|---|
| RW_CPZ_1CODE_PS | `0x06002000` | 0x267834 | 代码/常量 |
| RW_CPZ_2CODEPSB | `0x062AA000` | 0x28F3B8 | 代码/常量 |
| RW_CPZ_6CODE_AP | `0x06570000` | 0x19B830 | 代码 |
| RW_CPZ_8CODE_PL | `0x06720000` | 0x2C23D4 | 代码 |
| RW_CPZ_ACODE_QL | `0x069F0000` | 0x112F58 | 代码（`ql_*` API 等） |
| RW_CPZ_BREMAIN_ | `0x06B02F58` | 0x0F68FC | 数据/BSS（含交接表、resolver 槽） |

OSLO 镜像最高地址 ≈ `0x06BF9854`。本仓库用到的固定地址（`crates/ec200a-sys/src/addr.rs`）：

| 地址 | 含义 |
|---|---|
| `0x06A53E61` | `ql_rtos_task_create`（Thumb） |
| `0x06A53EA7` | `ql_rtos_task_sleep_ms`（Thumb；`ms`，内部 /5 成 5 ms tick） |
| `0x06A53EB5` | `ql_rtos_semaphore_create`（Thumb；`void **sem, u32 init_count`） |
| `0x06A53EB9` | `ql_rtos_semaphore_wait`（Thumb；`void *sem, u32 timeout_ms`，**ms**） |
| `0x06A53EBD` | `ql_rtos_semaphore_release`（Thumb；`void *sem`，非阻塞，`__pender` 用） |
| `0x06A53EC5` | `ql_rtos_semaphore_delete`（Thumb） |
| `0x06A53F15` | `ql_rtos_get_systicks`（Thumb；返回 `*(u32*)0x06B47AB8`，关中断下读） |
| `0x06AB64A3` | `ql_power_reset`（Thumb） |
| `0x06A54BE5` | `ql_uart_open`（Thumb） |
| `0x06A55293` | `ql_uart_write`（Thumb） |
| `0x06A5552B` | `ql_uart_read`（Thumb） |
| `0x06A55639` | `ql_uart_get_rx_data_len`（Thumb） |
| `0x0694763C` | `cache_clean_invalidate`（ARM） |
| `0x06B32F54` | USB REPL（port 3）TX 门控字节（`0x06B32F50` 为 `mvUsbATPOpen[chan]` 数组，chan4=REPL） |
| `0x06B51BBC` | OSLO → APP 交接结构（`[+0]=0x06BF2F70`、`[+4]=0x06BF2F80`） |
| `0x06BF2F84` | resolver 槽：BETA0905 为 `0x06ACB071`（`ql_sym_lookup`；表 `0x06BF4898` 见 `oslo_exports.md`） |
| `0x06B47AB8` | OS tick 计数变量（`ql_rtos_get_systicks` 读取；ThreadX 5 ms tick） |
| `0x06B546A8` | OSA 等待常量块：`+4 = 0xFFFFFFFF`（WAIT_FOREVER）、`+8 = 0`（NO_WAIT）——`ql_rtos_semaphore_wait` 的换算依据 |
| `0xD4014090` | 32-bit 自由运行计数（**≈3.0–3.25 MHz，非 1 MHz**；非 OSLO 地址，MPU region 9 覆盖；仅登记，未作时间基准，见 §5） |

软件断言的栈快照采用 OSLO 在 `0x067CCEA4..0x067CCEE0` 登记的 RAM 窗口，范围右端不含在内。
低地址取 `[0x06B20000, 0x06FD4800)` 和 `[0x06FD5000, 0x07330000)`。高地址窗口由末字地址
减起址再加 4 得到长度，分别为 `[0x07480000, 0x0799C000)`、`[0x07A00000, 0x07BC0000)` 和
`[0x07D80000, 0x08000000)`。范围检查只确认 RAM 可读，无法判断当前任务实际分配的栈边界。

### 3.2 APP 区（`0x07330000..0x0747FFFC`）

* 装载窗口 `0x07330000..0x0747FFFC`（0x14FFFC 字节，loader 硬编码上界）。
  **仓库红线**：镜像 + `.bss` + heap 一律严格 `< 0x07470000`（`0x07480000` 起为 OSLO 运行期数据）；
  `link.ld` 的 `RAM_END = 0x07470000`，并有断言保证（`__bss_end`、`__heap_start/__heap_end`）。
* 镜像 = `[0x07330000, __data_end)`（文件内容，`.data` 为空即到 `__data_end`）：`.header`(16 B) + `.text` + `.rodata`；
  `.bss` 不随镜像加载，由 `[app+0]` 清零，起始按实际对象要求对齐到 4 或 8 字节。
* **heap 区** `[__heap_start, __heap_end) = [ALIGN8(__bss_end), 0x07470000)`：link.ld 导出符号，
  `ec200a_rt::heap_region()` 返回 `(start, size)`。`ec200a-rt`/`ec200a-hal` **不含分配器**；
  由应用决定用量并声明自己的 `#[global_allocator]`（`examples/embassy_demo` 用 `embedded_alloc::LlffHeap` 取整段）。
* 镜像实例（`ec200a-cli build` 产物）：

  | 应用 | raw 文件 | `.bss` | `__heap_start` | heap 大小 |
  |---|---|---|---|---|
  | `bringup` | 2,940 B（`0xB7C`） | `0x8` B @ `0x07330B7C` | `0x07330B88` | `0x13F478` = 1,307,768 B |
  | `embassy_demo` | 12,956 B（`0x329C`） | `0x310` B @ `0x073332A0` | `0x073335B0` | `0x13CA50` = 1,296,976 B |
  | `os_demo` | 7,848 B（`0x1EA8`） | `0x308` B @ `0x07331EA8` | `0x073321B0` | `0x13DE50` = 1,302,096 B |
  | `net_demo` | 111,336 B（`0x1B2E8`） | `0x14F0` B @ `0x0734B2E8` | `0x0734C7D8` | `0x123828` = 1,194,024 B |
  | `periph_demo` | 46,144 B（`0xB440`） | `0xC10` B @ `0x0733B440` | `0x0733C050` | `0x133FB0` = 1,261,488 B |

* `ql_rtos_task_create` 为五个应用的主任务各分配 16 KiB 栈（`0x4000`）。
  `periph_demo` 的 `periph_async` 线程另用 12 KiB（`0x3000`）。
  `os_demo` 的后台 ThreadX 线程另用 8 KiB = `0x2000`；`net_demo` 另有两个常驻 ThreadX 线程 —— 同步 worker
  `net_bg`（32 KiB = `0x8000`）与 async reactor `net_reactor`（12 KiB = `0x3000`），也不占 APP heap。
  原 `quecpython_task` 为 `0x10000`。
* 保留 RAM（`0x07C00000..0x07C7FFFF`，MPU region 5：Normal Non-cacheable shareable，跨热复位保留）：

| 地址 | 用途 |
|---|---|
| `0x07C7F048` | OBM 软下载标志（`0x444B4E4F` = 字节 `4F 4E 4B 44`）；OBM `0x07805848` 读、`0x07805F40` 清 |
| `0x07C7F100` | 应用诊断块（`"GAID"`；见 `docs/abi/usb_port3.md` §5） |
| `[0x07C7F200, 0x07C7F3A4)` | 可选 fatal 黑匣子，420 B，含校验、19 字现场、256 B 文本、16 字入口栈和有效标志，见 `docs/abi/boot_abi.md` §6.7 |
| `0x07C37400` | 旧 FUSB 标志（本机 `0xD428287C` bit15=1，不生效；不再使用） |

### 3.3 MPU（PMSAv7，OSLO `0x06947700` 配置，16 条 region）

`attr` 16 位紧凑值 = RASR[31:16]：`[12]=XN, [10:8]=AP, [5:3]=TEX, [2]=S, [1]=C, [0]=B`；
编号大的 region 优先级高。

| # | base | size | attr | 解码 | 用途 |
|---|---|---|---|---|---|
| 0 | `0x00000000` | 4 GB | `0x100c` | XN=1, AP=000(no-access), TEX=1, S=1, C=0, B=0 | 默认背景（Normal NC，无访问） |
| 1 | `0x00000000` | 64 KB | `0x0608` | XN=0, AP=110(RO), TEX=1, S=0, C=0, B=0 | Normal NC 只读 |
| 2 | `0xB0020000` | 64 KB | `0x1308` | XN=1, AP=011(RW), TEX=1, S=0, C=0, B=0 | Normal NC（外设） |
| 3 | `0x06000000` | 8 MB | `0x0603` | XN=0, AP=110(RO), TEX=0, S=0, C=1, B=1 | Normal WB WA，只读可执行（OSLO 低 8 MB） |
| 4 | `0x06800000` | 8 MB | `0x0303` | XN=0, AP=011(RW), TEX=0, S=0, C=1, B=1 | Normal WB WA，RWX（OSLO 高段） |
| **5** | **`0x07000000`** | **16 MB** | **`0x130c`** | **XN=1, AP=011, TEX=1, S=1, C=0, B=0** | **Normal Non-cacheable、Shareable、全权限**（保留 RAM / 下载标志 / 诊断块；不经 D-cache） |
| 6 | `0x07000000` | 2 MB | `0x0303` | XN=0, AP=011, TEX=0, S=0, C=1, B=1 | Normal WB WA，RWX |
| 7 | `0x07200000` | 2 MB | `0x0303` | 同上 | 覆盖 APP 区 `0x07330000..0x073FFFFF`（可缓存、可执行） |
| 8 | `0x07400000` | 512 KB | `0x0303` | 同上 | 覆盖 `0x07400000..0x0747FFFF`（APP 尾） |
| 9 | `0xC0000000` | 1 GB | `0x1301` | XN=1, AP=011, TEX=0, S=0, C=0, B=1 | Shared Device，全权限（MMIO） |
| 10 | `0xD1E00000` | 2 MB | `0x130c` | XN=1, AP=011, TEX=1, S=1, C=0, B=0 | Normal NC |
| 11 | `0x80000000` | 512 MB | `0x1308` | XN=1, AP=011, TEX=1, S=0, C=0, B=0 | Normal NC（PSRAM/DDR 窗口） |
| 12 | `0xD1000000` | 64 KB | `0x130c` | XN=1, AP=011, TEX=1, S=1, C=0, B=0 | Normal NC（TIMH 窗口） |
| 13 | `0x07C80000` | 512 KB | `0x1303` | XN=1, AP=011, TEX=0, S=0, C=1, B=1 | Normal WB WA，RW |
| 14 | `0x07D00000` | 512 KB | `0x1303` | 同上 | Normal WB WA，RW |
| 15 | — | 0 | — | 未启用（`0x06947968: mov r2,#0; mcr c6,c1,2`） | — |

结论：APP 代码/数据区（region 7/8）是 **Normal WB WA 可缓存、可执行**；保留 RAM（region 5）
是 **Normal Non-cacheable Shareable**（写 `0x07C7F048` / `0x07C7F100` 无需清 cache，`dsb` 即落到 DDR）。
APP **不得修改 OSLO 的 MPU/cache 配置**（`crates/ec200a-hal` 只调用 `0x0694763C` 做 cache 维护）。

## 4. 缓存维护

`cache_clean_invalidate()`（`0x0694763C`，ARM 态）：ICIALLU + DCCISW + DSB/ISB，保留 r0–r2。
软进下载序列中的用法：写 `0x07C7F048` → `dsb sy` / `dmb sy` → `cache_clean_invalidate()` →
`dsb sy` / `isb`（见 `crates/ec200a-hal/src/download.rs`）。

## 5. 时间基准（OS tick = 5 ms；`[0xD4014090]` 计数约 3 MHz 未采用）

| 基准 | 事实 | 证据 |
|---|---|---|
| `[0xD4014090]` | 32-bit **自由运行上计数**；**频率 ≈3.0–3.25 MHz**（最可能 3.25 MHz = 26 MHz DCXO/8；OBM 的秒换算用 3,000,000 近似）；回绕 ≈22–24 min；**不是 1 MHz** | OBM `sub_78034E8: return MEMORY[0xD4014090]`；`0x0780350C = (b-a)/3,000,000` 与 `21600`/`7200` 比较并打印 `"6H absolute timer"`/`"2H resume-charging absolute timer"`；µs 延时环 `sub_78035AC` 阈值 `(13*arg)>>2`（≈3.25 ticks/单位） |
| 使能/可读性 | OBM 在 `0x07803548` 写 `[0xD4015034]=51`、`[0xD4014000]|=1` 并读初值（normal boot `0x07805DA4→0x07805DF4→0x07805C00→0x07803548`），从不关闭；OBM 用普通 `ldr r0,[r3,#0x90]` 读；MPU region 9（`0xC0000000` 1 GB Shared Device RW）覆盖 → **APP 任务可 `read_volatile(0xD4014090)`** | OBM 反汇编；`docs/abi/memory_map.md` §3.3 |
| USB 枚举超时 | `(now-t0)/3000 > 950` → 阈值 2,850,000 tick；按 ≈3.0–3.25 MHz → **≈0.88–0.95 s** | `sub_780352C` → `sub_78033D0`（÷3000）；`docs/abi/boot_abi.md` §5 |
| `ql_rtos_get_systicks()` | `0x06A53F15`：Thumb 桩 → `0x683C6F4` → `0x693D3EC`（`bx pc` 切 ARM）：`mrs/msr` 关 IRQ → 读 `*(u32*)0x06B47AB8` → 恢复 CPSR；**返回 ThreadX tick，1 tick = 5 ms（200 Hz）**，32-bit 回绕 ≈248.5 天；无锁、无 OS 调用 | 反汇编（见 `docs/abi/boot_abi.md` §6.2）；`sleep_ms` 与 `semaphore_wait` 均把 ms ÷5 换算 tick |
| 应用用法 | `ec200a_rt::embassy` 时间驱动以 `ql_rtos_get_systicks()` 为基准：critical-section 内 `wrapping_sub` 差值累加成 64-bit tick，×5 → **1 ms 的 embassy tick（`TICK_HZ = 1_000`）**；定时器粒度 5 ms；`[0xD4014090]` 仅登记在 `addr.rs`，不作基准 | `crates/ec200a-rt/src/embassy.rs` |

> 说明：`[0xD4014090]` 的精确频率（3.0 vs 3.25 MHz）静态未能定死，若按 1 MHz 使用会让超时提前约 3 倍，
> 因此 embassy 计时改用已知的 5 ms ThreadX tick。若将来要用该计数器：先上机标定（读 t0 → `ql_rtos_task_sleep_ms(1000)`
> → 读 t1，应 ≈3.0–3.25e6），再设 `COUNTER_HZ`。APP 任务内的 5 ms tick/`elapsed_ms` 亦待 `embassy_demo` 上机核对。
