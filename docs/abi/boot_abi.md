# EC200A 启动 ABI：LOGO 解压、OSLO 交接、软进下载

> 实测蜂窝 PDP IPv4 已替换为 RFC 5737 文档地址，跨记录保持一一对应。`/8` 保留原接口的掩码长度。

> 本文件只记录最终生效、并经真机验证（或反汇编直接核对）的事实。
> 地址均属 **BETA0002 / BETA0905** 底座（见 §1）。

## 1. 底座版本（必须匹配）

| | 发布标签 | 发布包 | FBF | FBF 大小 | OSLO 独立镜像 | APP 窗口 | resolver 槽 `[0x06BF2F84]` |
|---|---|---|---|---|---|---|---|
| **本仓库底座** | **BETA0002** | `QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip` | `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin` | **9,534,100 B** | `FALCON_CP_MIFI_TX_lzma.bin` **6,111,232 B** | **0x60000** | **0x06ACB071** |
| 禁止混用 | BETA0001 | `QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip` | `EC…_BETA0606_fbf.bin` | 9,418,516 B | 6,021,120 B | 0x5C000 | 0x04000092 |

两版 OSLO 的**段布局不同**（例：6CODE_AP 0x06570000 vs 0x06580000、8CODE_PL 0x06720000 vs
0x06730000、BREMAIN 0x06B02F58 vs 0x06AFFEB0），所以同一绝对地址在两版里指向不同代码：
BETA0905 `0x06A53E60` 是 `ql_rtos_task_create`，BETA0606 同址是其它代码。
`[app+8]` 的版本防呆（`r0 == 0x06B51BBC` 且 `[0x06BF2F84] == 0x06ACB071`）就是用来挡住错配：
不匹配时**不建任务、不碰任何 OSLO 地址、只写 `.bss` 并正常返回**（OSLO 与 AT 口存活）。
`tools/build/verify_zip.py` 另有硬断言：包内 FBF 必须 9,534,100 B，否则 `[FATAL]` 退出码 2。

## 2. 启动链

```
复位
 └─ OBM (0x07800000..)  main 0x07805DA4
     ├─ CheckForceDownload (0x07805848)：读 [0x07C7F048] == 0x444B4E4F？或 FUSB / DKBI / boot reason
     │     ├─ 命中 → 0x07806A18 下载路径（USB 重新枚举为下载设备，QFlash 可连）
     │     └─ 未命中 → 正常启动（0x07805E54 → r5=3）
     └─ 正常启动：LOGO（flash 0x50000，RAM 0x06E401A0 / entry 0x06E402A4）
          └─ 第二阶段 loader（load_images 0x06E44BD8；解压器 0x06E453CC）
              └─ 解压/拷贝 APP → 0x07330000（TIM rec7：dst 0x07330000, flash 0x00E70000, inLen 0x00090000）
                  └─ OSLO（flash 0x60000 → RAM 0x06000000..，6 段）
                      └─ quec_init 尾跳 [app+0]（r0 = 0x06B51BBC）
                          ├─ [app+0] 清 .bss、存 r0、返回 0
                          ├─ [app+4] 返回 0
                          └─ [app+8]（quec_open 任务上下文）版本防呆 → ql_rtos_task_create → 返回
                              └─ Rust 任务 rust_main（栈 0x4000、prio 100、名 "rust_main"）
```

## 3. LOGO 解压要求（`app.bin` 格式）

loader 从 flash `0xE70000` 读 **0x90000** 字节到 `0x07000000`，以 `inLen = 0x90000` 调
`0x06E453CC(dst=0x07330000, &outLen, src, &inLen)`：

* **LZMA-alone 13 字节头**：`[0]` props、`[1..4]` dict LE32、`[5..12]` outSize LE64（loader 只读低 32 位）。
* 本仓库生成参数（`tools/build/lzma_alone.py`）：`props = 0x5D`（lc=3, lp=0, pb=2）、`dict = 1 MiB`、
  `outSize = raw 长度`（高 4 字节 0）、载荷 = **raw LZMA1 流（带 EOS 标记）**。
  入口前 `0x06E43A50` 按首个 dword 分类：`0x1000005D` / `0x0800005D` 等白名单；`0x5D + 1 MiB` 即 `0x1000005D`。
* `outSize` 仅作**输出上限**：`decoded < outSize` 才继续。`outSize == 实际长度` 时流可以不带 EOS
  （原版即如此）；带 EOS 也兼容（本仓库 `FORMAT_RAW` 载荷带 EOS，实测/真机均通过）。
* **压缩后长度 ≤ 0x90000**（loader 只读这么多）；解压输出必须 ≤ **0x14FFFC**（`0x07330000..0x0747FFFC`）。
  本仓库红线更严：镜像 + `.bss` + heap 一律 `< 0x07470000`（`0x07480000` 起为 OSLO 运行期数据），
  `link.ld` 的 `RAM_END=0x07470000` 与断言保证；heap 区 `[__heap_start, __heap_end)` 见 `memory_map.md` §3.2。
* 流结束后的 `0xFF` 填充不检查。
* 对照：原版 `app.bin` = 391,188 B（FBF 内 `size=0x5f814`、`check32=0xfea185e8`）。

## 4. APP 头与入口契约（`[app+0/+4/+8]`）

镜像前 16 字节（`0x07330000`）：

```
[+0x0] entry0 | 1   (Thumb 指针)
[+0x4] entry4 | 1
[+0x8] entry8 | 1
[+0xC] 0
```

由 `crates/ec200a-rt` 提供（`.header` + `.text.stubs` 的 Thumb stub → ARM shim）。
**三入口都必须正常返回**（`bx lr`），不得死循环/阻塞/复位。

### `[app+0]`（entry0）
* 进入：OSLO `quec_init` **尾跳**（`bx`）；`r0 = 0x06B51BBC`，`lr` = Thumb `0x067CDF53`，
  特权模式，运行在 OSLO 启动上下文栈上。此时 **DDR/OS 尚未完全就绪**。
* 允许：清 `.bss`（`[__bss_start, __bss_end)`，逐字节 volatile 写）、把 `r0` 存入 `.bss` 的 `OSLO_R0`。
* **禁止**：调用任何 `ql_*`/OSLO 函数、写保留 RAM（`0x07C7Fxxx`）、阻塞/复位。

### `[app+4]`（entry4）
* OSLO `0x06854248` 调用；返回 0。本仓库为空实现。

### `[app+8]`（entry8）
* OSLO `quec_open` 任务（`0x06854266`）以 `blx r1` 调用（`r0 = 0x06B51BB8`）；此时 ThreadX 已运行。
* 顺序（`crates/ec200a-rt/src/lib.rs`）：
  1. 读 `OSLO_R0` 与 `[0x06BF2F84]`，做防呆（`r0 == 0x06B51BBC && [0x06BF2F84] == 0x06ACB071`）；
     不匹配 → `TASK_RC = -1`，**直接返回 0**（不写保留 RAM、不调 OSLO）。
  2. 匹配 → 写诊断块 `0x07C7F100`（magic/guard/resolver），调
     `ql_rtos_task_create(&TASK_HANDLE, 0x4000, 100, "rust_main", rust_task_stub|1, NULL)`；
     rc 记入诊断块 `+0x0c` 并返回（**无论 rc 是否为 0，都不复位**）。
* 任务入口 `rust_task_stub`：Thumb `movw/movt r12,#rust_main; bx r12`（把 r0 原样传给 `rust_main`）。
* [核] 运行时默认导出的[入口宏](../../crates/ec200a-macros/src/lib.rs)提供 `.keep` 和 `rust_main`。宏生成的 `extern "C" fn(usize) -> !` 忽略 r0，调用无参 Rust 函数。头、Thumb 桩、任务参数和交接校验仍由运行时提供。手写入口保持可用。
* [核] 五个内置镜像都由宏导出 `rust_main`。[bringup](../../examples/bringup/src/main.rs) 与 [net_demo](../../examples/net_demo/src/main.rs) 直接用 `#[ec200a_rt::entry]`，后者先完成同步驻网和拨号，再启动 `Executor::run`。`embassy_demo`、`os_demo`、`periph_demo` 由 `#[embassy_executor::main(...)]` 生成同步外层，首轮调度才执行异步 `main`。应用不再自行定义 C 入口或链接锚点。
* [核] [镜像检查 S4](../../tools/build/check_image.py) 从 ABI 符号沿真实跳转跟到 Rust 入口。启动执行器的镜像还要验证适配器与 `embassy::run`，异步主任务必须在启动闭包中同时找到对应 `poll` 地址和 `Executor::spawn` 分支。O2、N2/N3 核对 ThreadX 实际取得的宏跳板与工作函数间的直接分支。中断和下载路径沿用原检查。
* 失败语义：`[app+8]` 返回后 `quec_open` 任务被删（`0x06854266` 末尾 `b.w 0x6A86522`），
  因此所有 USB 收发必须在**新建的 Rust 任务**里做；若建任务失败，仅记录错误码，OSLO/COM15 AT 口继续存活。

### OSLO → APP 交接结构（`0x06B51BBC`）
* `[0x06B51BBC] = 0x06BF2F70`（第一张函数表：printf 等；`[0x06BF2F70]=0x0683DA6F`）。
* `[0x06B51BBC+4] = 0x06BF2F80`（第二张表：`+4` 即 `[0x06BF2F84] = 0x06ACB071` resolver / `ql_sym_lookup`）。
* 原 `ql_boot` 填的懒绑定槽（`0x0746F868/864/860/8B8/8BC`）本仓库**不使用**：FFI 直接以绝对地址调用
  （`crates/ec200a-sys/src/ffi.rs` 的 Thumb/ARM stub）。

### 必须/禁止（OSLO 环境）
* 不要重新初始化 USB/PHY；不要改 OSLO 的 MPU/cache 配置（可用 `0x0694763C` 清 cache）；
  不要停/重配 WDT；不要占 OSLO 的 MMIO 区（`0xB0000000` / `0xB002xxxx` 等）。
* 不依赖 `[0x0746Fxxx]` 的 ql_boot 表；不清原 MP 的 GOT 区 `0x073EAAB8..0x07470144`。

## 5. 软进下载（`0x07C7F048`）与 USB 枚举超时

**真机验证序列**（`crates/ec200a-hal/src/download.rs`，`4117db09…` 实测）：

1. `*(u32*)0x07C7F048 = 0x444B4E4F`（LE 字节 `4F 4E 4B 44`）——OBM `0x07805848` 读该字并与
   `0x444B4E4F` 比较；`0x07805F40` 会把它清 0（读在清之前）。
2. `dsb sy` + `dmb sy`。
3. `cache_clean_invalidate()`（`0x0694763C`；保留 RAM 本身是 Normal NC，清 cache 是保险）。
4. `dsb sy` + `isb`。
5. 向 port 3 写提示 `"DL magic set, reset to download\r\n"`（尽力而为）。
6. `ql_power_reset()`（`0x06AB64A3`）：写 PMIC 复位，约 1 s 后复位；若返回则停在 1 s sleep 循环。
7. 复位后 OBM 命中下载条件 → 走 `0x07806A18` 下载路径 → USB 重新枚举为下载设备（QFlash 可连）。

相关事实：

* 本机 GPIO `0xD428287C` **bit15 = 1** → OBM 走 `BoardType != 2 || magic == "DKNO"` 分支
  （`BoardType` = `[0x07840809]`）；旧 FUSB（`0x07C37400 = 0x46555342`）只在 bit15=0 分支里检查，**本机不生效**。
* 下载入口 `0x07806A18` 先 `bl 0x07806788`（USB 枚举等待）；**无主机时约 0.88–0.95 s 超时**：
  `sub_780352C(t0, now) > 0x3B6` → `(now - t0) / 3000 > 950` → 阈值 2,850,000 tick；`[0xD4014090]`
  实际 ≈3.0–3.25 MHz（见 §6.2）→ ≈0.88–0.95 s→ 打印
  `USB Enum timeout`；随后按 `[0x07840851]`（ResetDelay）延时并由 WDT 复位 → 表现为
  "没有主机时不到 1 秒自动重启"（正常上电若未命中下载条件则不进入该路径）。
* TIMDL 下载模式下 host 发 `ResetUE` → `[0x07840850]=1` → `0x07806A18` 走 set FUSB + 复位。
* 确认进入下载模式的手段只能是 host/外设侧（USB 重新枚举、QFlash 能连、OBM 调试串口
  `Force USB download` / `Downloading...` / `TIMDL: FlashNumber:`）。

## 6. OSLO 运行时服务：信号量、时间基准、resolver、critical-section

### 6.1 RTOS 信号量（`crates/ec200a-sys/src/ffi.rs`，全部经反汇编核对）

| 导出 | 地址 | Rust 声明 | 语义（由反汇编确认） |
|---|---|---|---|
| `ql_rtos_semaphore_create` | `0x06A53EB5`（桩 `0x06A53EB4: b.w 0x6A86244`） | `fn(sem: *mut *mut u8, initial_count: u32) -> i32` | 适配器 `sub_6A86244(out, count)` → `sub_675EB56(out, count, 0xB)` 构造 `{init=count, max=0, type=11}` → OSA/ThreadX 信号量，句柄写 `*sem`；**max 语义**：`initial_count == 0` → max=`0xFFFFFFFE`（实际上限），`initial_count != 0` → **max = initial_count**（`create(&s,1)` 即二值信号量，第二次 release 返回 `-1`）；`0` 成功，负值错误（`-1` 参数、`-6722` 无内存、`-6729` 池/上限…）；ISR 中 → `-6726`；每次分配 44 B OSA 对象 + 信号量对象 |
| `ql_rtos_semaphore_wait` | `0x06A53EB9`（桩 `0x06A53EB8: b.w 0x6A86096`） | `fn(sem: *mut u8, timeout_ms: u32) -> i32` | **超时单位 = 毫秒**：先与 `[0x6B546AC]=0xFFFFFFFF`（forever）、`[0x6B546B0]=0`（try）比较并原样传递，否则 `UDIV /5` 成 5 ms ThreadX tick（**1–4 ms 截成 0 → 立即返回**）；再 `sub_680AE54` → `tx_semaphore_get`；`0` = 取得令牌，**超时 = `-6711`**（ThreadX `TX_NO_INSTANCE`=0x0D → 映射表 → OSA 12 → `-6711`；NULL/魔数不符句柄同码），ISR 中非 0 超时 → `-6737`；`[0x6B217C0] != 0`（OS 未起）直接返回 0 |
| `ql_rtos_semaphore_release` | `0x06A53EBD`（桩 `0x06A53EBC: b.w 0x6A85E98`） | `fn(sem: *mut u8) -> i32` | 适配器 → `sub_680AECE(sem)`：计数已达 max（无符号 `BHS` 比较）→ 返回 `-1`，否则 `tx_semaphore_put`；**ISR 安全、不阻塞**（无任务上下文检查；`__pender` 调用它） |
| `ql_rtos_semaphore_delete` | `0x06A53EC5`（桩 `0x06A53EC4: b.w 0x6A86966`） | `fn(sem: *mut u8) -> i32` | 适配器 → `sub_68392F8`：`tx_semaphore_delete` + 释放 44 B 对象；ISR 中 → `-6726` |
| `ql_rtos_get_systicks` | `0x06A53F15`（桩 `0x06A53F14: movs r0,#0; b.w 0x683C6F4` → `0x693D3EC`） | `fn() -> u32` | Thumb→ARM veneer（`bx pc`）：`mrs`/`msr` 关 IRQ → 读 `*(u32*)0x06B47AB8` → 恢复 CPSR；返回 **ThreadX tick（1 tick = 5 ms，200 Hz）**；32-bit，回绕 ≈248.5 天；`0x0693D410` 为同变量的 `tx_time_set` |

`ql_rtos_task_sleep_ms(ms)`：`ms < 5` 钳到 5，`ticks = ms/5`；返回 `0` 成功 / `+19` 非任务上下文（不是负码）。
`ql_rtos_disable_interrupts() -> u32` 返回旧 APSR（清 bits7:6 前后）、`ql_rtos_restore_interrupts(u32)` 仅恢复 bits7:6。

### 6.2 时间基准：`ql_rtos_get_systicks()`（5 ms tick，embassy 采用）与 `[0xD4014090]`（≈3 MHz 计数，未采用）

* **`ql_rtos_get_systicks()`**：`*(u32*)0x06B47AB8`，在关 IRQ 的临界区内读（`0x693D3EC` Thumb→ARM veneer：
  `mrs r1,apsr; orr r0,r1,#0x80; msr cpsr_c,r0; ldr r0,=0x06B47AB8; ldr r0,[r0]; msr cpsr_c,r1; bx lr`）。
  **1 tick = 5 ms（ThreadX 200 Hz）**：`ql_rtos_task_sleep_ms` 与 `ql_rtos_semaphore_wait` 都把 ms ÷5 换成 tick
  （仅 0xFFFFFFFF/0 特判）。32-bit，回绕 ≈248.5 天；无锁、无 OS 调用（初始化后任务/ISR 均可调用）。
* `[0xD4014090]`：32-bit 自由运行上计数，**频率 ≈3.0–3.25 MHz**（最可能 3.25 MHz = 26 MHz DCXO/8；OBM 秒换算用
  `3,000,000` 近似：`0x0780350C = (b-a)/3,000,000` 与 21600/7200 比较；µs 延时环 `sub_78035AC` 阈值
  `(13*arg)>>2` ≈3.25 ticks/单位）。OBM 在 `0x07803548` 使能（`[0xD4015034]=51`、`[0xD4014000]|=1`）且从不关闭；
  OBM 用普通 `ldr` 读；MPU region 9（`0xC0000000` 1 GB Shared Device RW）覆盖 → APP 任务可 `read_volatile`。
  回绕 ≈22–24 min。**不是 1 MHz**。
* **本仓库不把它当时间基准**：精确频率静态未能定死（3.0 vs 3.25 MHz），按 1 MHz 用会让所有超时提前约 3 倍；
  `0xD4014090` 只作为可读外设登记在 `addr.rs`。若将来要用：先上机标定（读 t0 → `ql_rtos_task_sleep_ms(1000)` →
  读 t1，应 ≈3.0–3.25e6），再设 `COUNTER_HZ`。
* **embassy 时间驱动（`ec200a_rt::embassy`）**：以 `ql_rtos_get_systicks()` 为唯一时间源；在 critical-section 内
  用 `wrapping_sub` 差值做 32→64 位扩展（对初值与回绕不敏感），×5 得到 **1 ms 的 embassy tick**
  （`TICK_HZ = 1_000`，`embassy-time-driver/tick-hz-1_000`；消费方 `embassy-time` 必须同 tick 率）。
  `embassy_time::Timer` 的 `Duration` 换算为 ms，**定时器粒度 5 ms**。
* 未决/待实测：5 ms tick 的硬件定时器初始化未在归档中定位；`elapsed_ms` 与 1 s 周期的实测待 `embassy_demo` 上机。

### 6.3 动态 resolver（`crates/ec200a-sys/src/resolver.rs`）

* `void *ql_sym_lookup(const char *name)` @ `0x06ACB070`（Thumb `0x06ACB071`）：`NULL` 名或未命中返回 0，
  否则返回表项 `fn` 原值（Thumb 奇指针）；**无锁、无 OS 调用**（初始化后任务/ISR 均可调）。
* 表 `0x06BF4898`（`{u32 hash, u32 fn}`）：**474 个静态项 + 1 个预置项**（`0x06BF5768`：
  `hash=0x60BCEA5A, fn=0x06ADADF5`）；镜像内 `u16[0x06BF41B4]=0`，启动初始化 `0x06ACB180` 调 `0x06ADAE24`
  写入 `1` → **运行期 count = 1 + 474 = 475**，并对全表快排。详见 `docs/abi/oslo_exports.md` / `oslo_exports.csv`
  （名称靠哈希核对恢复：439/474；35 项未恢复，不猜测）。
* 指针链：`[app+0]` 的 `r0`（`0x06B51BBC`，`entry0_body` 存入 `OSLO_R0`）→ `[r0+4] = 0x06BF2F80`
  → `[+4] = 0x06ACB071`；`ec200a_sys::resolver::lookup(handoff_r0, name)` 先校验 `r0` 与 resolver 槽，
  再把 NUL 结尾名字（栈缓冲 ≤ 64 B）传给解析器；`lookup_fn::<F>` 直接返回函数指针；
  `ec200a_rt::handoff_r0()` / `ec200a_rt::resolver_lookup(name)` 为便捷封装。
* 适用：按名调用未静态声明的导出；热路径仍用 `ffi.rs` 的绝对地址桩。

### 6.4 critical-section（`crates/ec200a-rt/src/lib.rs`）

* `critical_section` 1.2.0，`restore-state-u32`；直接定义 `_critical_section_1_0_acquire/release`
  （`#[unsafe(no_mangle)]`，Rust ABI；不用 `set_impl!`，因其宏仍发裸 `#[no_mangle]`，edition 2024 拒绝）。
* `acquire`: `mrs rX, cpsr; cpsid i`，返回旧 CPSR；`release`: `msr cpsr_c, rX` 恢复 I/F/T/M 位。
  **嵌套安全**：内层退出时恢复“进入前”的 IRQ 屏蔽状态（不是盲目 `cpsie i`）。
* 被 `embassy-executor`、`embassy-time`、`embedded-alloc` 的 `LlffHeap` 共同使用（同一实现）。
* **关 IRQ 时禁止调度**。在任务上下文，即使是 `ql_rtos_semaphore_release` 也可以使高优先级任务立即抢占。
  HAL 的 `WakerSlot` 在临界区内只移动 `Option<Waker>`，退出后再调用 waker。阻塞 FFI、等待、
  互斥锁和执行器通知均在外部。时间驱动在临界区内读取的 `ql_rtos_get_systicks` 只取计数器。
  `check_image.py` 的 IRQ1 从 ARM `cpsid i` 跟踪分支、直接调用和 CPSR 恢复，拒绝区间内的调度调用
  和寄存器间接回调。IRQ2 另查 `periph_demo` 的 worker 等待、传输和完成通知。
* **BETA0905 切出检查**。IDA 中 `0x0683D51A` 读取当前任务 `[0x06B47A8C]`。当任务非空、
  `[0x06B32C64] >= 6`（无符号）、任务与 `[0x06B30588]` 不同且传入的保存状态 `CPSR.I = 1`
  （`LSLS R0,R5,#24` 后按符号位判断）时，`0x0683D54E` 调用 `0x068095EC` 报 `utilities.c:2167`。
  栈上 Thumb LR `0x0683D553` 对应返回地址 `0x0683D552`。包装函数再从 `0x06809612` 调用
  ASSERT 入口 `0x0680958C`，故入口 LR 为 `0x06809617`。
* **诊断字段**。`0x0683D542` 取 `[0xB002F794 + 0xC]` 填入 `Task switch out, But INT disable: 0x%x`。
  同一槽在 `0x0676328E` 的诊断中名为 `DisInt`。`0x0680B540` 和 `0x0680B574` 只在旧 I 位为 0 时
  分别记录 LR 或调用者传入的返回地址。Rust 直接执行 `cpsid i` 不更新该槽，所以真机的
  `0x37F3` 和 `0xD85` 可能来自更早一次 OSLO 关中断，不能据此计算时长或定位本次 Rust 调用点。
  清除 Thumb 位后的低地址不在本次 OSLO 数据库中。

### 6.5 embassy 运行时（`crates/ec200a-rt/src/embassy.rs`，feature `embassy`，默认关闭）

* [核] 启用 `embassy` 时，[适配器](../../crates/ec200a-rt/src/embassy/adapter.rs)实现上游 0.10.0 的 `Executor::new()` 与 `run(&'static mut self, start: impl FnOnce(Spawner)) -> !`。适配器读取 `ql_rtos_task_get_current_ref`，拒绝空引用或已有的信号量句柄，用原子操作登记唯一自动入口线程。初始化成功后才传出本地 `Spawner`，自动入口模式下再次取用会核对当前线程。自动入口复用下述信号量与执行器，不能再手动初始化。见[完整写法](../hal/hal_api.md#embassy-异步入口)。
* **Executor**：`embassy_executor::raw::Executor`（`!Sync`、`new()` 非 const → 放入 `UnsafeCell<MaybeUninit<Executor>>`
  静态单元，由 `init()` 写入；`init()` 同时直接调 `ql_rtos_semaphore_create` 建唤醒信号量
  （计数 0 → 上限 `0xFFFF_FFFE`），原始句柄存 `PenderSem` 并镜像到 `AtomicU32` 供 `__pender` 使用。
  `ec200a-rt` 的底座调用只依赖 `ec200a-sys`。唤醒信号量、时钟与睡眠都直接走 `ec200a_sys::ffi`，
  不依赖 `ec200a-hal`（切断 `rt -> hal` 反向依赖）。
* **pender**：`#[unsafe(export_name = "__pender")] fn pender(_: *mut ())` → 直接调 `ql_rtos_semaphore_release(handle)`
  （仅释放信号量，不重入 `poll()`；未初始化时安全跳过）。
* **时间驱动**：`embassy_time_driver::Driver`（`now()` = 64-bit 毫秒计数 = `ql_rtos_get_systicks()`
  回绕扩展 ×5；
  `schedule_wake(at, waker)` 在 32 个静态槽中登记，同一等待者保留最早期限。满队时替换末槽，
  退出临界区后唤醒被替换的等待者。`next_deadline()` 每次取出一个到期 waker，恢复 IRQ 状态后
  唤醒，再重查队列。克隆和丢弃 waker 也在临界区外执行。
  若新 `at` 早于主循环当前已挂起的等待 deadline（`ARMED_WAIT`，队列原本为空/主循环正永久等待时为 `u64::MAX`），
  再调用一次 `__pender`（等价释放执行器信号量，仅释放不 poll，任意线程/ISR 安全）让主循环立即醒来重算超时；
  `at >= ARMED_WAIT` 时不额外唤醒（旧超时先到）。
  `embassy_time_driver::time_driver_impl!` 导出 `_embassy_time_now` / `_embassy_time_schedule_wake`；
  `embassy-time-driver/tick-hz-1_000` 由 rt 的 `embassy` feature 打开，消费方 `embassy-time` 必须同 tick 率）。
* **主循环 `run()`**（不返回）：
  `poll()` → `now = now_ticks()` → `next = next_deadline()`（处理已到期的 waker）
  → 若 `next <= now` 立即 `continue` 再 `poll()` → 否则 `timeout_ms = max(next - now, 5)`（1 ms tick；
  下限 5 ms = 一个 OS tick，避免 ms→tick 的 /5 截断与 0 等待空转；无定时器 `next == u64::MAX` →
  `0xFFFFFFFF` = 等待唤醒）→ `ARMED_WAIT.store(next, Release)`（无定时器时原样存 `u64::MAX`）→
  **重检** `next2 = next_deadline()`：`next2 != next`（更早的新定时器已入队，或有定时器在重检时到期被唤醒）则
  `continue` 重新 `poll()`/计算，不在过期/更晚的 `next` 上 `wait` → **在临界区之外**直接调用
  `ql_rtos_semaphore_wait(handle, timeout_ms)` → 返回后继续循环。
  **无 WFE/WFI 空转**（`check_image.py` 有断言）。唤醒信号量原始句柄由 `static` 单元持有，
  `run()` 只读取句柄；`init()` 失败时用 `ql_rtos_task_sleep_ms(1000)` 空转。
  `ec200a-rt` 只依赖 `ec200a-sys`，不依赖 `ec200a-hal`（OS 原语与网络层只由应用/`ec200a_hal` 使用）。
* **跨线程唤醒协议 `ARMED_WAIT`**（`AtomicU64`，`.bss` 静态量；`init()` 在发布 `PEND_SEM` 之前置 `u64::MAX`，
  因此首次 `run()` 之前的定时器也会按 `at < u64::MAX` 唤醒；静态量零初始化以保持镜像 `.data` 为空，见 `check_image.py` L3）：
  * 含义：主循环即将睡到的绝对毫秒 tick（与 `Driver::now()` 同一扩展 64 位坐标）；`u64::MAX` = 无定时器/永久等待
    （`sem.wait(0xFFFFFFFF)`）。
  * `run()` 顺序：`ARMED_WAIT.store(next, Release)` → 重检 `next_deadline()`（进入时间驱动临界区读队列）→ `sem.wait()`。
  * `schedule_wake()` 顺序为临界区内入队 → 退出后处理满队通知 → `next_deadline()` → `ARMED_WAIT.load(Acquire)`。仅当
    `at < armed` 时 `pender()` 释放执行器信号量。
  * **无丢唤醒**：若新定时器在 `store` 之前入队，主循环的重检与 `schedule_wake` 的入队在同一临界区互斥，重检必然看到它
    （`next2 != next`）→ `continue` 重算；若在 `store` 之后入队，`schedule_wake` 的 `load(Acquire)` 必然看到新 `store`
    （Release/Acquire 配对）的 `next`：`at < next` 时 `pender()` 释放信号量使 `wait` 立即返回，`at >= next` 时旧超时
    `next` 先到、醒来重算即包含 `at`。因此不存在“登记/入队后主循环仍睡在旧超时或 forever”的窗口。
  * **后台 `block_on(Timer::after_millis(200))` 不被饿死**。`Timer` 的 waker 指向 `block_on` 的栈上局部信号量。
    后台线程注册 `at` 时若主循环正睡在更晚的 `next` 或 forever
    （队列原本为空），`at < ARMED_WAIT` → `pender()` → 主循环醒来重算 `next = at` → 到点 `next_deadline()` 唤醒局部 waker
    → 后台线程重 `poll` 完成。即便 `schedule_wake` 内 `next_deadline()` 已因 `at <= now` 立即唤醒该局部 waker，
    也不依赖主循环参与。
  * `check_image.py` 断言：B15（embassy_demo）/ O9（os_demo）核对 `schedule_wake` 读 `ARMED_WAIT`、64-bit `subs/sbcs`
    比较、`at < armed` 时条件调用 `__pender`（或直接释放信号量），以及 `run()` 在 `wait` 前 store `ARMED_WAIT`、
    store 与 wait 之间重检 `next_deadline` 并条件回跳 `continue`。
* 唤醒语义：`__pender` 释放信号量 → `wait` 返回 → `poll()`；定时器到期 → `wait` 超时返回（≥1 个 OS tick，
  不会早醒；周期粒度 5 ms）→ `next_deadline()` 唤醒 waker → 再 `poll()`。
* [核] 适配器在 `init()` 失败时通过 `record_task_error` 保存返回码至 `0x07C7F10C`，再调用 `ql_rtos_task_sleep_ms(1000)` 循环等待，不复位。成功开口或开口失败均保留原 TX 门控和开口返回码。`bringup` 额外保存最近心跳的写入结果与序号。

### 6.6 Mutex / Queue / Event flag / Task 删除与优先级（IDA 核对）

证据：`tools/scratch/os_abi_findings.md`、`tools/scratch/ida_abi_*.out.txt`（IDA 反编译/反汇编，p3/p4/p5 只读副本）。
调用链：`ql_rtos_*` 导出（`0x06A53E85..0x06A53F43`，奇数地址 = Thumb 指针，`b.w` 桩在 `&~1`）→ `0x06A85xxx/0x06A86xxx`
适配层 → OSA 层（`0x0675xxxx`/`0x0683xxxx`/`0x0693xxxx`）→ ThreadX（最终经低 RAM shim，见文末"未证实"）。
适配层把 OSA/ThreadX 状态用 38 项 `tbb` 跳表统一映射为 ql 负码（见下表后的映射表）。

| 导出 | 地址（桩） | Rust 声明 | 语义（由反汇编确认） |
|---|---|---|---|
| `ql_rtos_mutex_create` | `0x06A53EC9`（`0x06A53EC8: b.w 0x6A85246`） | `fn(mtx: *mut *mut u8) -> i32` | 适配器 → `0x675EB7A(out, 11)` → `0x683935E` → `OsaSemaphoreCreate` 核 `0x683911A`，参数块 `{initial=1, max=1, type=11}`：**是 initial=1/max=1 的二值信号量对象，不是递归 ThreadX mutex**。句柄写 `*mtx`；**无 count 参数**；分配 44 B OSA 对象 + 9 B 对象名；`0` 成功，负码见映射表（分配失败 `-6728`） |
| `ql_rtos_mutex_lock` | `0x06A53ECD`（`0x06A53ECC: b.w 0x6A85512`） | `fn(mtx: *mut u8, timeout_ms: u32) -> i32` | 与 `semaphore_wait` **同一核**：`0x693C130: b.w 0x680AE54`。`timeout_ms` 为**毫秒**：`0xFFFFFFFF`（forever）/`0`（try）原样传递，其余 `UDIV /5` 成 5 ms tick（1–4 ms → 0 tick）；`mtx == NULL` → 适配器直接返回 **`-6737`**；`0` = 取得；**超时/忙 → `-6711`**（`TX_NO_INSTANCE` → OSA 12）；ISR 中非 0 超时 → `-6737`。**非递归**：同一任务再次 lock 会阻塞/超时；成功后仅把当前任务 ref 写入 `*(u32*)(mtx+40)`（只记录、不校验） |
| `ql_rtos_mutex_try_lock` | `0x06A53ED1`（`0x06A53ED0: b.w 0x6A86A1C`） | `fn(mtx: *mut u8) -> i32` | 以 ticks=0 调 `0x693C130(mtx, 0, 0)`；`0` = 取得；**已持有/无效句柄 → `-6711`**；不做 NULL 检查（`NULL` 走魔数校验失败 → `-6711`） |
| `ql_rtos_mutex_unlock` | `0x06A53ED5`（`0x06A53ED4: b.w 0x6A85346`） | `fn(mtx: *mut u8) -> i32` | `0x693C134: b.w 0x680AECE`（= `semaphore_release` 核）：计数已达 max（`count >= max`，无符号）→ **`-1`**（已解锁再 unlock）；否则 put；**无 owner 检查**（不读 `+40`），任意任务可 unlock；无效句柄 → `-6711` |
| `ql_rtos_mutex_delete` | `0x06A53ED9`（`0x06A53ED8: b.w 0x6A86AD6`） | `fn(mtx: *mut u8) -> i32` | `0x68393A0: b 0x68392F8`（= `semaphore_delete` 核）：删除 + 释放 44 B 对象；ISR → `-6726`；无效 → `-6711` |
| `ql_rtos_queue_create` | `0x06A53EDD`（`0x06A53EDC: b.w 0x6A86160`） | `fn(q: *mut *mut u8, msg_size: u32, max_msgs: u32) -> i32` | 适配器生成 `"queue_%d"` 名（全局计数 `[0x6B546C4]`）→ `0x675EB92(out, name, msg_size, max_msgs, 11)` → `0x68394C4`：`words = (msg_size+3)>>2`；分配 **`(msg_size+4) * max_msgs`** 字节（每消息多 1 个 32-bit 头字，ThreadX 队列）→ 容量恰为 `max_msgs`；**`msg_size > 256` → raw 9 → `-6743`**；分配失败 → `-6728`；`max_msgs` 无显式上限（只受分配大小约束）；OSA 对象名 `"queue_%d"` |
| `ql_rtos_queue_wait` | `0x06A53EE1`（`0x06A53EE0: b.w 0x6A85D5E`） | `fn(q: *mut u8, buf: *mut u8, size: u32, timeout_ms: u32) -> i32` | 超时同上（`0xFFFFFFFF`/`0` 直通，其余 `/5`）→ `blx 0x612F5B0`（p0 veneer `ldr pc,[pc,#-4]` → 低 RAM `0x27EA`）；**按值拷贝**（OSA 为队列分配值存储、ThreadX 队列语义；不是传指针）；`size` 原样传给 shim，**是否必须等于 `msg_size` 未静态证实**（按 `msg_size` 传）；`0` = 收到；超时/空 → **`-6711`** |
| `ql_rtos_queue_release` | `0x06A53EE5`（`0x06A53EE4: b.w 0x6A86458`） | `fn(q: *mut u8, size: u32, buf: *const u8, timeout_ms: u32) -> i32` | 同上，`blx 0x612F5D0` → 低 RAM `0x3ADC`；从 `buf` 按值拷入；`0` = 入队；满/超时 → **`-6711`**；`size` 同上 |
| `ql_rtos_queue_get_cnt` | `0x06A53EE9`（`0x06A53EE8: b.w 0x6A86B8A`） | `fn(q: *mut u8, cnt: *mut u32) -> i32` | `0x675EE00`：`*cnt = *(u32*)(q+16)`（当前排队消息数），返回 `0`；`q == NULL` → 适配器直接返回 **`-1`**；**无阻塞、无任务上下文检查**（ISR 可调）；`cnt == NULL` 触发 OSA assert |
| `ql_rtos_queue_delete` | `0x06A53EED`（`0x06A53EEC: b.w 0x6A85FE0`） | `fn(q: *mut u8) -> i32` | `0x6839608`：删除队列 + 释放 OSA 对象 |
| `ql_rtos_flag_create` | `0x06A53F1B`（`0x06A53F1A: b.w 0x6A86CDA`） | `fn(flag: *mut *mut u8) -> i32` | `0x6839774(out, 0)`：44 B OSA ref + 9 B 名 `"Flag-%d"` + **ThreadX event flags group**（组首字 magic `0x4456444E`）；**只有 1 个参数**（无 name/type） |
| `ql_rtos_flag_wait` | `0x06A53F1F`（**直接函数** `0x06A53F1E`，无 `b.w` 桩） | `fn(flag: *mut u8, bits: u32, option: u32, out_bits: *mut u32, timeout_ms: u32) -> i32` | **5 参**：`r0..r3` + **栈上第 5 参 = `timeout_ms`**（`0x6A53F1E` 把 `[sp]` 搬给 `0x6A86D90`；`0x6A86D90` 对第 5 参做 `0xFFFFFFFF`/`0` 直通、其余 `/5`）→ `blx 0x612F5D8` → 低 RAM `0x2814`。形状对应 `tx_event_flags_get(group, flags, get_option, &actual, wait)`：`bits` = 请求位、`option` = get 选项（ThreadX：`TX_AND`=0、`TX_AND_CLEAR`=1、`TX_OR`=2、`TX_OR_CLEAR`=3）、`out_bits` = 满足的标志输出；`0` = 满足，超时 → `-6711` |
| `ql_rtos_flag_release` | `0x06A53F2F`（`0x06A53F2E: b.w 0x6A86E60`） | `fn(flag: *mut u8, bits: u32, option: u32) -> i32` | `0x693BE3C`：校验 `*flag == 0x4456444E`；**`option == 5` → ThreadX `TX_OR`(0)**（置位），**其它值 → `TX_AND`(2)** → ARM 核 `0x6940A08`（`TST r2,#2`：bit1=AND 模式，否则 OR 模式）；`0` 成功；无效句柄 → `-6711` |
| `ql_rtos_flag_delete` | `0x06A53F43`（`0x06A53F42: b.w 0x6A86F16`） | `fn(flag: *mut u8) -> i32` | `0x6839842`：删除事件标志组 + 释放 OSA ref |
| `ql_rtos_task_delete` | `0x06A53E85`（`0x06A53E84: b.w 0x6A86522`） | `fn(handle: *mut u8) -> i32` | 适配器：`get_current_ref(&cur)`；`handle == NULL` → 取 `cur`；`self = (handle == cur)`；self 时跳过校验，否则 `0x6A859FA(handle)`（任务句柄校验，失败 `-67xx`）；把 8 字节 `{u8 self,0,0,0, u32 handle}` 发到 OSA 任务命令队列 `[0x6B546CC]`（`wait = 0`，不阻塞）；成功后若 self → `0x6A8644E(sleep_s)`：`r0*200` → `0x6A868A4`（`/5`）→ `tx_thread_sleep(0)` 让出一次；**返回 `0`**。真正删除由 OSA worker 异步完成 |
| `ql_rtos_task_get_current_ref` | `0x06A53E8D`（`0x06A53E8C: b.w 0x6A85AB2`） | `fn(out_ref: *mut *mut u8) -> i32` | `0x675ED70(out)`：`*out = [0x6B47A8C]`（当前任务 OSA ref）；若为 0 或 `*(u32*)(ref+44) <= 2`（系统任务）→ 写 `NULL`；返回 `0`；`out == NULL` 触发 OSA assert。**不是 `void *(void)`** |

**统一错误码映射**（适配层 38 项 `tbb` 表，所有 `mutex_*`/`queue_*`/`flag_*`/`task_*` 适配器相同）：
OSA/ThreadX 原始状态 `0 → 0`；`1 → -1`；`2 → -6722`；`3/13/15/35 → -6729`；`4/7/8/23 → -6737`；`5 → -6740`；
`6 → -6775`；`9 → -6743`；`10/11 → -6701`；`12 → -6711`；`14 → -6763`；`16 → -6728`；`17..22 → -6726`；
`24..32 → -6727`；`33 → -6767`；`34 → -6735`；`36 → -6730`；`37 → -6705`；其它 → `-6700`。
常用：`-1` 通用失败/已达上限；`-6711` 超时或无效句柄（`TX_NO_INSTANCE`/魔数不符）；`-6726` 非任务上下文；
`-6728` 分配失败；`-6737` 非 0 超时在 ISR/系统任务；`-6740` 栈太小；`-6743` msg_size 超限；`-6729` 优先级/池错误。

**`ql_rtos_task_create` 的优先级与栈（`0x06A53E60` → `0x06A8574A` → `0x675EB1C` → `0x6838BEA` → `0x693D430`）**：
* 优先级：wrapper 先 `min(prio, 0xFC)`（252，无符号比较，`>252` 钳到 252）；`OsaTaskCreate` 以 `prio + 3` 建线程
  （OSA 保留 0..2 给系统任务）；线程核 `0x693D430`：`prio+3 >= 0x100` → raw 15 → `-6729`。**有效用户优先级 0..252**，
  实际 ThreadX 优先级 3..255；`>252` 被钳位而非报错。`task_get_current_ref` 对 `+44 <= 2` 返回 NULL 与此保留区一致。
* 栈：`ql` 层 `malloc(stack_size)` 提供栈缓冲；`OsaTaskCreate` 把栈指针向上对齐到 4 字节并扣减 1..3 字节
  （`v10=(p+3)&~3; size -= v10-p`），随后线程核要求**调整后栈 ≥ `0xC8`（200）字节**，否则 raw 5 → **`-6740`**；
  另用 `0xA5` 填充栈。失败时 `*handle` 被清 0。
* 入口：`entry` 经 `r0` 收到 `arg`（`void *`，ThreadX 线程入口参数）；`name` 为空用 `"Task-%d"` 自动名。
* 其它：创建全程持有全局 mutex `[0x6B546C0]`（forever）；`[0x6B546A8] == 0`（RTOS 未起）时直接返回错误。

**ISR 安全汇总**：OSA 层无任务上下文检查、可直接在 ISR 调用的有 `ql_rtos_semaphore_release`、`ql_rtos_queue_get_cnt`
（以及只读的 `ql_rtos_get_systicks`、`ql_rtos_task_get_current_ref`）；`mutex_lock`/`queue_wait`/`flag_wait` 的非 0 超时
在 ISR → `-6737`（`mutex_lock` 已由 `0x68483D0` 证实；queue/flag 的底层 shim 在低 RAM，未静态证实）；`*_create`/`*_delete`
在 ISR → `-6726`；`mutex_unlock`/`queue_release`/`flag_release` 无上下文检查（是否可 ISR 取决于底层 put/set 原语）。

**未证实（静态）**：`queue_wait`/`queue_release`/`flag_wait` 最终经低 RAM shim（`0x27EA`/`0x3ADC`/`0x2814`，
以及 semaphore 的 `0x7398`/`0x7484`）；低页在归档 `ntim_ddr.bin`（TIMH，装载于 `0x0`）中为 `0xFF`，运行期才填入，
故其 `size` 校验、ISR 错误码与 `flag_wait` 的 `a2..a4` 角色只能按 ThreadX 形状推断；`[0x06B546CC]` 任务命令队列的
创建点与消费 worker 未定位；`ref+44 <= 2` 字段含义未定（按"系统任务"推断）。

### 6.7 可选 fatal 黑匣子（`ec200a_rt::crash`）

* `0x0676E490` 位于 OSLO 只读代码区，不 patch；实际截获点是 **`0x0683DAFA` 的 post-format
  Thumb 路径**。它位于 MPU region4（`0x06800000` 起， privileged RW、可执行），此处 R4 指向
  256 B 完整 NUL 结尾 fatal 文本。前 10 字节为 `LDR R0,=0x06B21780`、`LDR R1,=0x21504113`、
  `LDR R0,[R0]`、`ADDS R0,R0,R1`、`BNE ...`。前两条 LDR 是 PC-relative，不能把原半字直接在
  APP trampoline 重放；trampoline 保存全部 `r0-r12,lr`，先 `MOV R0,R4` 再记录，随后用本地
  literal 重建 R0/R1，保留原 `LDR [R0]`、`ADDS`、`BNE` 语义，返回 `0x0683DB05`（指令地址
  `0x0683DB04` 的 Thumb 指针），原 UART 输出与复位继续。`blx` 调 ARM `crash_capture_str`，
  返回后用绝对 `movw/movt r12 + bx r12` 回跳；安装时执行 `dsb sy` + `cache_clean_invalidate`
  （`0x0694763C`）+ `dsb sy` + `isb sy`。每次写记录后另做定向 `DCCMVAC` + `DSB`，即使 MPU
  暂时把保留区当 write-back 也不会丢记录。
* enhanced 路径可以绕过 post-format。软件断言在 **`0x0680958C`** 入口抓取，硬异常在 ARM
  公共 helper `0x069497A4` 抓取。后者重放 `MRS R0,SPSR` 后经原 LR 返回，取自 `0x06C05124`
  的 19 字为 R0..R14、PC、SPSR、DFSR、DFAR。此时部分异常寄存器可能尚未完成归一化。
* IDA 核对 BETA0905 的 `0x0680958C` 及调用点 `0x06720E98`、`0x06760C62`、`0x067627A8`。
  参数为 R0 条件表达式或预格式化消息、R1 文件名、R2 行号、R3 模式，入口不读第 5 参。
  R3 为 0 或 1 时 `0x068095D2` 取行号低 16 位，模式 0 还会调用 `0x0684012A`。
  R3 > 1 时转 `0x0676E22C` 的 WARNING 分支，传递完整行号，忽略 R0。`0x068095EC`
  是独立的可变参数包装器，在 `0x06C52ADC` 的 256 B 缓冲区格式化后以模式 1 调用本入口。
  字符串只读内存地图 §3.1 的六个 OSLO 段、该缓冲区或 APP 安全范围，每项最多 112 B，
  读到段尾或上限就停止并加 `...`。输出形如 `ASSERT file.c:123 mode=1 expr=cond`。
* [核] `periph_demo` 在启动任务显式调用 [`crash::install_crash_hook()`](../../crates/ec200a-rt/src/crash.rs)。先核对 CPSR 的 SVC/System 模式及 IRQ 开启，在单核临界区重新核对交接值、resolver 和 `0x0683DDC4/0x0683DDC8` 两个字面量。BETA0905 的 post-format、ASSERT 和异常 helper 必须分别匹配完整 10、10、8 B 原指令才写入。捕获点和字面量由 [ec200a-sys](../../crates/ec200a-sys/src/addr.rs) 统一定义，镜像检查 P11 使用独立期望值交叉核对。三处均为本镜像的补丁时直接返回 0，混合状态或指纹不合返回 −1，拒绝写入。改动范围仅为运行中的 RAM，保留区格式不变。[未] 当前镜像的安装、捕获与复位回读仍待实板验证。
* ASSERT 的 Thumb 补丁借用 R12 进入 ARM，保存入口 SP，在屏蔽 IRQ/FIQ 后用独立的
  1 KiB、8 字节对齐栈保存 R0..R11、状态与 LR。软件帧 PC 固定为 `0x0680958C`，R12 和
  硬异常专用槽置零。入口 SP 必须按 4 字节对齐，完整 64 B 必须位于单个 OSLO RAM 窗口
  （见内存地图 §3.1）或 APP 的 `[__bss_start, __heap_end)`，才复制 16 个字。
  写完记录并清理缓存后恢复现场，重放 `PUSH.W {R4-R8,LR}` 及三条 MOV，再经 `0x06809597`
  返回 Thumb 指令 `0x06809596`。后续 post-format 可追加文本，保留 ASSERT 入口帧与栈。
  尾调用 `B.W` 保留上层 LR，所以不能一律用 LR 减 4 指认调用点。
* 保留 RAM 记录范围为 **`[0x07C7F200, 0x07C7F3A4)`**，包含 `CRSH`、长度、校验、记录序号、
  19 字帧、文本长度及 256 B 文本。`+0x160` 起为 16 个栈字，`+0x1A0` 为有效标志。
  先写 magic，再计算并写入 checksum，最后按 32 B 步长执行 DCCMVAC 并执行 DSB。
  回放校验 magic、固定长度 420、文本长度和整个记录的 checksum。无效记录不继承序号。
  `periph_demo` 启动安装 hook 后自动回放，`CRASH` 每次重新读取记录。`CRASH CLR` 清除 `ACTIVE`，
  以 volatile 写将 `0x07C7F200` 的 magic 置零。完成 14 次 DCCMVAC 和 DSB 后回读魔数，
  并确认 `record()` 为空才报告成功。下一次捕获从 `generation=1` 开始。
  `CRASH TEST` 写入测试记录，可手动热复位后用 `CRASH` 验证保留情况。
  [核] `DBG_MAIN` 将 `*(u32*)0x06B21780` 置为 `0xDEAFBEED`。此时 [fatal 发送路径](uart_debug_abi.md)
  通过驱动表第 0 项写 UART0（TX 脚 12）。示例提示与 `crash::debug_main()` 注释中的 `main UART/AT` 与实际端口不符。
  `EE@Exception` 文本不含 DFSR/DFAR，需直接读帧。
* [核] 黑匣子接口默认可用，OSLO 钩子需应用显式注册。Rust Panic 摘要须在应用入口调用 `ec200a_rt::enable_panic_record()`，重新校验交接值与 resolver 后才启用。详见[两阶段转存](../hal/hal_api.md#nv-v2-和显式-panic-转存)。
  `0x079A6020` 增强 crash 区会在 phase2 回放后清区，不能替代本保留记录；普通帧和复位标记也不能
  依赖 pure_app 下次启动读取。详见 `tools/scratch/crash_hook_path.md`、`crash_output_channel.md`。

## 7. 真机验证记录与构建检查

* **BETA0002 底座 + `bringup` 结构**（旧 `4117db09…`，行为等价于当前 `bringup`）：
  REPL 稳定输出 `pure rust alive #<n>`（每秒递增）；发送 `BOOT` 后打印
  `"DL magic set, reset to download"` 并切换出下载口。
* 版本防呆：在 BETA0606 镜像上（同址 `[0x06BF2F84]=0x04000092`）不建任务、不复位，OSLO/AT 存活。
* [核] `ec200a-cli build` 五个应用的 `check.txt` 均通过，`bringup` 34/34，`embassy_demo` 43/43，
  `os_demo` 37/37，`net_demo` 46/46，`periph_demo` 42/42。各自的 `verify.txt` 23/23 和
  `verify_orig_roundtrip.txt` 22/22 均通过。[未] 以下已有实板记录对应迁移前的构建，不能替代[新镜像](../hal/hal_api.md#如何验证)的上板回归。
* `embassy_demo` **真机验证通过**（`96d69b2` 构建：raw 13,016 B / heap 1,296,880 B）：`Timer::after_secs(1)`
  1000 ms 节拍精准（`elapsed_ms` 落在 `1000n..1000n+5`）、每次心跳 `alloc::format!` 动态分配无泄漏、
  1.24 MiB 堆健康（`MEM` 实测 `start=0x07333610 end=0x07470000 total=1296880 used=.. free=..`）；`PING`→`PONG`、
  `BOOT`→下载。
  [核] 当前构建 raw 16,044 B / heap 1,293,864 B。[推] `MEM` 预期 `start=0x073341D8 end=0x07470000 total=1293864`，待上机复核。
* `os_demo` **真机验证通过**（用户实测并发统计与后台 `block_on(Timer)` 正常）。
  [核] 当前构建 raw 12,596 B，APP 剩余 1,297,272 B。[推] 预期 port 3 每秒
  `os stats: mutex_val=<n> queue_rx=<n> block_on_cnt=<n> queue_tx=<n> main_adds=<n> bg_adds=<n> pending=<n> last_rx=<n>`，
  其中 `mutex_val` ≈15/s（主线程 10/s + 后台线程 5/s）、`block_on_cnt` ≈5/s（`block_on(Timer::after_millis(200))`）、
  `block_on(Timer)` 每次后台阻塞 200 ms（主线程与后台线程互相争抢 `Mutex<u32>` 的锁）；`PING`→`PONG`、`STATS`→立即打印、
  `BOOT`→下载。后台线程优先级 100（与主任务同级）、栈 `0x2000`。

* `net_demo` **真机验证**：4G 驻网与显式 PDP 拨号成功（分配 `ip=198.51.100.11`）；`DNS example.com`
  645 ms、`SYNC example.com` 1350 ms、`ASYNC example.com` 640 ms 均返回 HTTP 200 OK。
  在 `0a23218` 构建上，`ASYNC` 的 `[async] 7:recv` 期间 `net alive` 心跳持续输出、`reactor` 计数稳定递增，
  证明 async socket 等待不再阻塞 Embassy 主执行器。
* [核] `1fbd56b` 真机的 `CELL` 报 CHINA MOBILE LTE、EARFCN 40936、strength −112，`PWR` 报 VBAT 3862 mV、power_on 2。
  `NITZ` 为 UTC 10:34:34、+8，RTC 为 18:35:44。两次读数折算后差 70 秒。
  `HTTPS example.com` 三次、`HTTPS_ASYNC example.com` 两次和 `HTTPS www.baidu.com` 一次均通过 TLS 1.2 验证并返回 HTTP 200，
  `heap_after` 在 1,578,080…1,578,816 B 范围内。见 [TLS 实测](../net/tls_abi.md#52-实机验收和回归方法)。
  RNDIS 下 `LISTEN LAN` 接入 `peer=192.168.43.100:55572`，同期 `USBNET worktype=3 status=0`。
  [第四列](qpy_onchip_abi.md#2-usbnet端口与-pc-下游)反映 CID/PDP 绑定条件，不能单独判定本地入站链路。
* [核] `8b0c1b6` 真机的 `EVENTS` 显示四类均注册成功，`rc=0,0,0,0 dropped=0`，已收到 `PDP cid=1 status=1` 和 LTE `rat=7` 注册事件。
  `SMS` 就绪，`CPMS ME 5/180`。`SMS WATCH` 收到两次 `0x00001003 type=0 storage=1`，ME 零基索引依次为 5、6。GSM-7 与中文 UCS2 均提交成功，心跳持续。
  `NV` 的 `A→B slot=B seq=2 crc32=0x818AE393` 回读一致。PC `192.168.43.100` 已通过 RNDIS 经模块访问 4G 公网。
  [未] 短信最终送达、VoLTE 索引、SIM 热插拔和 NV 跨重启或掉电恢复仍需单独验证。
* [核] 当前 `net_demo` 在驻网前安装四个常驻事件观察者，启动只尝试一次 PDP 激活，失败后等待手动 `DIAL`。
  接收回调只入队、锁外唤醒。上电不触发短信读发、NV 存取或 USB 共享开关。成功路径的串口顺序如下。
  `net demo: boot` → `net: sim status=<0..20>` →（每次尝试打印）`net: reg_a=<stat> reg_b=<stat> registered=<0/1>` →
  `net: registered` → `net: dial apn="..."` 或 `net: dial apn="" (empty -> network/default)` →
  `net: dial ok ip=<v4> dns1=<v4> dns2=<v4>` → `net: shell ready (PING STATUS INFO … EVENTS SMS [READ|SEND|WATCH] NV [READ] NETSTAT FW DUMP PROXY <lan_port> <dst_ipv4:port>)`，
  之后每秒 `net alive #<n> online=1 dns=<n> sync=<n> async=<n> reactor=<n>`。`net_reactor` 的
  ThreadX 优先级为 101（低于 `rust_main` 的 100），并在每轮 select 后睡眠 5 ms。命令：
  `PING`→`PONG`；`STATUS`→`net status: sim=.. reg_a=.. reg_b=.. reg=.. online=.. ip=.. dns1=.. dns2=.. dns_n=.. sync_n=.. async_n=..`；
  `DNS [host]`→`dns <host> -> <v4> ms=<n>`（默认 `example.com`，解析在后台 ThreadX 线程 `net_bg`）；
  `SYNC [host]`→`sync <host> ip=<v4> ms=<n> resp="HTTP/1.0 200 OK"`（阻塞 socket + `lwip_select` 分片）；
  `ASYNC [host]`→`async <host> ip=<v4> ms=<n> resp="HTTP/1.0 200 OK"`（非阻塞 connect + async 槽/reactor，
  期间心跳不断）。`DIAL` 手动停拨再激活，`BOOT` 软进下载。
  `EVENTS` 查看计数与最近通知，`SMS WATCH` 只显示索引和存储。`SMS`、`SMS READ`、`SMS SEND`、`NV` 与 `NV READ` 由 32 KiB 栈的 `net_bg` 执行。
  [核] 实机重插卡后旧心跳仍保留上次拨号的 `online=1`，但最新 CID 1 通知是 0，AT 查询也确认已离线。当前代码由事件消费任务按 CID 1 的 0/1 刷新心跳，
  `STATUS` 在 `net_bg` 查实时 SIM、驻网和 #126 IPv4 状态。未激活时 IP 与 DNS 显示 0.0.0.0，查询失败显示 `online=? pdp_err=`。心跳只反映最后采样或通知，无公网探测及自动重拨。
  [核] [网络统计与防火墙快照](../net/net_firewall_abi.md) 由 shell 显式触发，`NETSTAT` 与 `FW DUMP` 只读。启动不采表、不改规则或 NAT。
  [核] 用户在 `45d26b9` 冷重启后 SIM 恢复在线。`NETSTAT` 显示 USB `192.168.43.1/24` UP（RX 175918/649、TX 39444/353），
  ETH 同地址 DOWN，WAN `198.51.100.12/8`（RX 32266/327、TX 139148/341），单位为字节/包，方向符合双向 NAT。
  `FW DUMP` 为 `gate=0x00000000 mode=0 l2=0`，16 项全零，`FW END rows=16`，无 `unstable`。复读和差分方法见[真机验收](../net/net_firewall_abi.md#6-当前-rndis-实机验收单)。
  [核] `PROXY <lan_port> <dst_ipv4:port>` 显式预检网卡后仅在 `192.168.43.1` 接受一次 `192.168.43.100` 的 TCP 连接，再向指定目标连接。
  等待预算分别为接入 30 s、连接 10 s、转发 60 s。`39547e5` 验证心跳持续、接入超时正常。RNDIS 抓到监听器先关闭后子连接从端口 0 发包，PC 重传后收到 RST。
  当前实现让监听器活到子连接收尾，两个方向分别传播 FIN。主机回归和 RNDIS 出口对照已通过，[未] 新包板上端到端验收，见[代理实验](../net/net_firewall_abi.md#7-单次-tcp-转发实验)。
  所有 socket 都是非阻塞的，阻塞等待统一由 20 ms `lwip_select` 分片（持 `ec200a_hal::os::Mutex` 全局 lwIP 锁）实现，
  因此同一时刻同步线程与异步任务可以各持 fd 共存。
