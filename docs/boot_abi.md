# EC200A 启动 ABI：LOGO 解压、OSLO 交接、软进下载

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
`tools/verify_zip.py` 另有硬断言：包内 FBF 必须 9,534,100 B，否则 `[FATAL]` 退出码 2。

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
* 本仓库生成参数（`tools/lzma_alone.py`）：`props = 0x5D`（lc=3, lp=0, pb=2）、`dict = 1 MiB`、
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
  写入 `1` → **运行期 count = 1 + 474 = 475**，并对全表快排。详见 `docs/oslo_exports.md` / `oslo_exports.csv`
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

### 6.5 embassy 运行时（`crates/ec200a-rt/src/embassy.rs`，feature `embassy`，默认关闭）

* **Executor**：`embassy_executor::raw::Executor`（`!Sync`、`new()` 非 const → 放入 `UnsafeCell<MaybeUninit<Executor>>`
  静态单元，由 `init()` 写入；`init()` 同时 `ql_rtos_semaphore_create(&mut sem, 0)` 建二值唤醒信号量）。
* **pender**：`#[unsafe(export_name = "__pender")] fn pender(_: *mut ())` → `ql_rtos_semaphore_release(sem)`
  （仅释放信号量，不重入 `poll()`；未初始化时安全跳过）。
* **时间驱动**：`embassy_time_driver::Driver`（`now()` = 64-bit 毫秒计数 = `ql_rtos_get_systicks()` 回绕扩展 ×5；
  `schedule_wake(at, waker)` 入 `embassy_time_queue_utils::Queue`（容量 32，`generic-queue-32`）并立即唤醒已到期 waker；
  `embassy_time_driver::time_driver_impl!` 导出 `_embassy_time_now` / `_embassy_time_schedule_wake`；
  `embassy-time-driver/tick-hz-1_000` 由 rt 的 `embassy` feature 打开，消费方 `embassy-time` 必须同 tick 率）。
* **主循环 `run()`**（不返回）：
  `poll()` → `now = now_ticks()` → `next = next_deadline()`（内部 `queue.next_expiration(now)` 唤醒到期 waker）
  → 若 `next <= now` 立即 `continue` 再 `poll()` → 否则 `timeout_ms = max(next - now, 5)`（1 ms tick；
  下限 5 ms = 一个 OS tick，避免 ms→tick 的 /5 截断与 0 等待空转；无定时器 `next == u64::MAX` →
  `0xFFFFFFFF` = 等待唤醒）→ **在临界区之外**调用
  `ql_rtos_semaphore_wait(sem, timeout_ms)` → 返回后继续循环。**无 WFE/WFI 空转**（`check_image.py` 有断言）。
* 唤醒语义：`__pender` 释放信号量 → `wait` 返回 → `poll()`；定时器到期 → `wait` 超时返回（≥1 个 OS tick，
  不会早醒；周期粒度 5 ms）→ `next_deadline()` 唤醒 waker → 再 `poll()`。
* 失败语义：`init()` 失败时应用记录 `TASK_RC` 并 `ql_rtos_task_sleep_ms(1000)` 空转，**不复位**（OSLO/AT 存活）。

## 7. 真机验证记录与构建检查

* **BETA0002 底座 + `bringup` 结构**（旧 `4117db09…`，行为等价于当前 `bringup`）：
  REPL 稳定输出 `pure rust alive #<n>`（每秒递增）；发送 `BOOT` 后打印
  `"DL magic set, reset to download"` 并切换出下载口。
* 版本防呆：在 BETA0606 镜像上（同址 `[0x06BF2F84]=0x04000092`）不建任务、不复位，OSLO/AT 存活。
* 构建产物检查（`tools/build.ps1`）：
  * `-App bringup`：`check.txt` 32/32、`verify.txt` 23/23、`verify_orig_roundtrip.txt` 22/22 全部 PASS；
  * `-App embassy_demo`：`check.txt` 40/40、`verify.txt` 23/23、`verify_orig_roundtrip.txt` 22/22 全部 PASS。
* `embassy_demo` 尚**未上真机**：`ql_rtos_get_systicks`/5 ms tick、`ql_rtos_semaphore_*` 运行期返回码、
  `__pender` 唤醒与 `Timer::after_secs(1)` 的实际周期需上机核对（预期串口：每秒
  `pure rust alive #<n> tick=<n> elapsed_ms=<1000n..1000n+5> alloc_len=.. probe_ok=true heap_used=.. heap_free=..`；
  `PING`→`PONG`，`MEM`→`MEM start=0x07333610 end=0x07470000 total=1296880 used=.. free=..`，`BOOT`→下载）。
