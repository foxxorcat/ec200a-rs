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

## 5. 软进下载（`0x07C7F048`）与 2.85 s 超时机制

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
* 下载入口 `0x07806A18` 先 `bl 0x07806788`（USB 枚举等待）；**无主机时约 2.85 s 超时**：
  `sub_780352C(t0, now) > 0x3B6` → `(now - t0) / 3000 > 950` → 2,850,000 tick ≈ 2.85 s → 打印
  `USB Enum timeout`；随后按 `[0x07840851]`（ResetDelay）延时并由 WDT 复位 → 表现为
  "没有主机时几秒自动重启"（正常上电若未命中下载条件则不进入该路径）。
* TIMDL 下载模式下 host 发 `ResetUE` → `[0x07840850]=1` → `0x07806A18` 走 set FUSB + 复位。
* 确认进入下载模式的手段只能是 host/外设侧（USB 重新枚举、QFlash 能连、OBM 调试串口
  `Force USB download` / `Downloading...` / `TIMDL: FlashNumber:`）。

## 6. 真机验证记录

* **BETA0002 底座 + 本结构**（旧 `4117db09…`，行为等价于本仓库 `bringup`）：
  REPL 稳定输出 `pure rust alive #<n>`（每秒递增）；发送 `BOOT` 后打印
  `"DL magic set, reset to download"` 并切换出下载口。
* 版本防呆：在 BETA0606 镜像上（同址 `[0x06BF2F84]=0x04000092`）不建任务、不复位，OSLO/AT 存活。
* 构建产物检查：`tools/build.ps1 -App bringup` 的 `check.txt`（31/31）、`verify.txt`（23/23）、
  `verify_orig_roundtrip.txt`（22/22）全部 PASS。
