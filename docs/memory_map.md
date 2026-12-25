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
| FS_U | 0xa4 | `0x670000` | 0xb0000 | RAW | — | 用户文件系统 |
| FS_B | 0x34 | `0x720000` | 0x70000 | RAW | — | 备份文件系统 |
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
| `0x06A53EA7` | `ql_rtos_task_sleep_ms`（Thumb） |
| `0x06AB64A3` | `ql_power_reset`（Thumb） |
| `0x06A54BE5` | `ql_uart_open`（Thumb） |
| `0x06A55293` | `ql_uart_write`（Thumb） |
| `0x06A5552B` | `ql_uart_read`（Thumb） |
| `0x06A55639` | `ql_uart_get_rx_data_len`（Thumb） |
| `0x0694763C` | `cache_clean_invalidate`（ARM） |
| `0x06B32F54` | USB REPL（port 3）TX 门控字节（`0x06B32F50` 为 `mvUsbATPOpen[chan]` 数组，chan4=REPL） |
| `0x06B51BBC` | OSLO → APP 交接结构（`[+0]=0x06BF2F70`、`[+4]=0x06BF2F80`） |
| `0x06BF2F84` | resolver 槽：BETA0905 为 `0x06ACB071`（`ql_sym_lookup`） |

### 3.2 APP 区（`0x07330000..0x0747FFFC`）

* 装载窗口 `0x07330000..0x0747FFFC`（0x14FFFC 字节，loader 硬编码上界）。
* 镜像 = `[0x07330000, __bss_start)`：`.header`(16 B) + `.text` + `.rodata` + `.data`；`.bss` 不随镜像加载，由 `[app+0]` 逐字节清零。
* 本仓库 bringup 镜像：`.header` 0x10 @0x07330000；`.text`；`.rodata`；`.data` 空；`.bss` 8 B（`TASK_HANDLE`、`OSLO_R0`）。
* 任务栈：`ql_rtos_task_create` 分配（bringup 用 16 KiB = 0x4000）；原 `quecpython_task` 为 0x10000。
* 保留 RAM（`0x07C00000..0x07C7FFFF`，MPU region 5：Normal Non-cacheable shareable，跨热复位保留）：

| 地址 | 用途 |
|---|---|
| `0x07C7F048` | OBM 软下载标志（`0x444B4E4F` = 字节 `4F 4E 4B 44`）；OBM `0x07805848` 读、`0x07805F40` 清 |
| `0x07C7F100` | 应用诊断块（`"GAID"`；见 `docs/usb_port3.md` §5） |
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
