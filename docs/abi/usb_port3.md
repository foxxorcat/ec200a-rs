# USB REPL（UART port 3）：初始化、TX 门控、错误码

> 封装：`crates/ec200a-hal/src/port3.rs`（`open` / `write` / `write_all` / `read` / `rx_len` /
> `tx_gate` / `enable_tx`）；FFI 声明在 `crates/ec200a-sys/src/ffi.rs`。
> 本文所有地址/行为均属 **BETA0002 / BETA0905** 底座。

## 1. 端口与初始化

USB REPL 是 UART **port 3**（虚拟 COM 口，host 侧即 AT/REPL 调试口；AT 命令口是另一路）。

| API | 地址（Thumb） | 行为 |
|---|---|---|
| `ql_uart_open(port, baud, cfg)` | `0x06A54BE5` | **port 3 特判**：`baud`/`cfg` 参数被忽略（原版传 `115200`）。返回 `0`=成功、`-2`=已 open（幂等安全）、`-4`=port≥4、`-5`=4 KiB 环形缓冲分配失败。 |
| `ql_uart_set_dcbconfig(port, ...)` | — | 对 port 3 为空操作，无需调用。 |
| `ql_uart_write(port, buf, len)` | `0x06A55293` | 可能等待内部信号量。把数据拷入 4 KiB TX 环并返回**实际入环字节数**（`>0`）。返回 `-4`=port≥4、`-9`=未 open、`-8`=环满/内部错误、`-12`=其它。**USB 未就绪/门控关闭时仍可能返回 len**（数据随后被 TX 任务丢弃，见 §2）。 |
| `ql_uart_read(port, buf, len)` | `0x06A5552B` | 非阻塞：返回读到的字节数（`0`=空环）、`-4`=port≥4、`-11`=未 open/参数错。 |
| `ql_uart_get_rx_data_len(port)` | `0x06A55639` | 返回 RX 环中可读字节数（未 open 时 0）。 |

启动胶水用 `ql_uart_open(3, 115200, 0)` 打开端口。底层 `unsafe port3::write_all` 最多尝试 64 次，只返回最后一次调用的状态。
`bringup` 轮询 `rx_len` → `read`（每次最多 32 B，最多 8 轮/周期），`periph_demo` 用 RX 回调和异步读取。
**必须先 `open` 再 `write`**；`[app+8]` 返回后 `quec_open` 任务被删，所以打开/收发都放在 Rust 任务里。

## 2. TX 门控（`*(u8*)0x06B32F54`）

现象：只 `ql_uart_open(3,..)` + `ql_uart_write(3,..)` 时，REPL 上看不到任何字节。

* `0x06B32F50` 是 `mvUsbATPOpen[chan]` 数组：`[0x06B32F50]` = AT 通道，**`[0x06B32F54]` = REPL（modem4）通道**。
* `QlUARTTx`（`0x06A55770`）在 `0x06A5581A` 调 `0x067D627A(a1=0, buf, len)`；该函数在 `0x067D6288`
  读门控字节，**`== 0` 时直接 `free(buf)` 丢弃**（不进 USB）。
* 门控的**唯一写者**是 `0x067D560C`（`sub_67D55D2`，modem4 RX 数据回调）——也就是
  "主机先往 REPL 发过数据"才会置 1；仅打开端口 / 拉 DTR 不会置位。
* 因此 `rust_main` 一进入就主动置位（`crates/ec200a-hal/src/port3.rs::enable_tx`）：

  ```rust
  let before = read_volatile(0x06B32F54 as *const u8);
  write_volatile(0x06B32F54 as *mut u8, 1);
  asm!("dsb sy");
  ```

  旧值存入诊断块 `+0x10`；之后每 1 s 的心跳不依赖主机先发数据。
* 门控只影响 **TX 方向**；RX（`rx_len`/`read`）不受影响。

### 2.1 硬件 UART1 / UART2 的 TX 回调边界

**[核]** USB port 3 走上面的 `0x06A55770` 路径。硬件 UART1 / UART2 另有 TX 任务，以下均为
BETA0905 p4 偶地址。`ql_uart_register_tx_cb`（导出 #53，Thumb `0x06A54E55`）将函数指针写入
`0x06CE6C10 + 32 * port + 8`，没有可靠的注册成功返回码。

* **[核]** `0x06A56046` 和 `0x06A56072` 调 `0x06A8574A` 创建任务。入口 `0x06A55A26` 和
  `0x06A55B38` 经 `0x06A85D5E` 等待 8 B 消息，调 `0x06A54946` 从 TX 环取数据。两个端口都在任务
  上下文调用回调。第一阶段 `cb(port, 0)`（`0x06A55ABA`、`0x06A55BCC`）在调 `0x0683A482` 之前。
  第二阶段先检查回调非空（`0x06A55AE0`、`0x06A55BF2`），经 `0x06A5526A` 轮询硬件寄存器
  `+0x14` 的 bit 6，再重读指针直接调用 `cb(port, 1)`（`0x06A55AFC`、`0x06A55C0E`）。
* **[核]** `ql_uart_write` 在 `0x06A553C4..0x06A553DA` 取信号量、入环、释放信号量。取信号量
  `0x06A54770` 可永久等待，调用时必须开中断。`0x06A553F2` 和 `0x06A5540E` 的投递结果没有作为写返回值，
  `0x06A5541A` 返回入环量，入环失败路径 `0x06A55418` 返回 `-8`。回调参数不含提交编号和字节数。
* **[核]** `ql_uart_close` 从 `0x06A54D84` 进入，`0x06A54DEA` 清除回调槽。**[未]** 未证实关闭与
  第二阶段从检查到调用之间互斥。**[推]** 若期间关闭或重开，重读到的可能是空指针或下一次打开的回调。
  同样无法证明每次短写都有一一对应的完成事件。

因此 HAL 暂不注册 TX 回调。异步写返回实际入环量，非空输入仅在返回 0 时让出执行器并等 1 ms 再试，
`-8` 等错误原样上报。`flush` 不保证最后一个字节已经离开引脚。对最后一个分离句柄执行 Drop 时，
仍按原有生命周期关闭端口。RX 回调的使用不变。

## 3. 应用层行为

### 3.1 `examples/bringup`

1. `enable_tx()`（读旧值 → 写 1 → `dsb`）。
2. `open()`：`ql_uart_open(3, 115200, 0)`；rc 记诊断块 `+0x14`。
3. 循环：格式化 `pure rust alive #<n>\r\n`（`<n>` 从 1 开始，u32，`\r\n` 结尾）→ `write_all` →
   rc 记 `+0x18`、tick 记 `+0x1c` → 轮询 RX → 检查 `BOOT` → `ql_rtos_task_sleep_ms(1000)`。
4. `BOOT` 检测：RX 历史 64 B 环形缓冲（满则丢最旧字节，跨块仍可匹配）；在缓冲内找连续字节
   `B O O T`（`0x42 0x4F 0x4F 0x54`）。命中 → `ec200a_hal::download::enter_download()`（见 `boot_abi.md` §5）。
5. 失败处理：`open` 返回负值（如 `-5`）时循环继续（`write_all` 返回 `-9`，每秒仍重试），**不复位**；
   `ql_rtos_task_create` 失败时 `[app+8]` 只记录错误码并返回，**不复位**。

### 3.2 `examples/periph_demo` 的 RX 与黑匣子命令

[核] 可用 `Port3::new(p.port3)` 包装已打开的 REPL。需要在任务入口打开端口时，用 `Port3::open(p.port3)` 获取[独占控制台](../../crates/ec200a-hal/src/console.rs)，它校验底座和任务上下文，打开 TX 门控和 REPL。仅后者提供消耗控制台并复位整机的 `enter_download()`。`read` / `write` 和 `embedded_io` 同步接口在任务上下文等待进展，写成功返回实际入环量，可能短写。发送整帧使用 Trait 的 `write_all`。`flush` 只确认 HAL 侧无积压，不能保证 USB 主机已收到。`release` 归还令牌，释放令牌不关闭全局 REPL。禁止与裸接口并发抢读。

[核] 叠加 `embassy` 后，`Port3::new_async` 在构造时注册，`embedded_io_async::Read::read` 在首次非空读时按需注册，失败会返回错误。直接调用 `read_async` 时，若尚未注册则用 5 ms 定时器轮询。异步 RX future 独占借用端口和缓冲区直到完成或取消。`write_async` 和异步 Trait 同样允许短写。不要在异步任务里误用同名的固有阻塞方法。

`QlUARTRx` 任务调用端口回调 `port3_rx_cb(port, &readable_len)`。回调只递增事件计数，
从 `WakerSlot` 取出等待者，在恢复调用前的 IRQ 状态后再唤醒。`command_task` 中的 `read_async`
先读 RX 环，空环时注册等待者再读一次。每次等待上限为 10 ms，超时后重新读取，回调注册失败时
也能继续收命令。

建议整行发送，使用 CR 或 LF 结束命令，例如 `CRASH CLR\r\n`。解析器收到 `CRASH` 前缀后
继续等待参数，USB 分包不结束命令。`PING` 等无歧义的裸命令仍立即执行。`CRASH` 等有歧义的命令
省略行尾时，连续 30 次读取超时（约 300 ms）后才执行已收全的命令。若先发 `CRASH` 再停顿超过
此间隔，前缀会被当作独立查询。若已收到参数分隔空格，则继续等待参数或行尾。

| 命令 | 行为 |
|---|---|
| `CRASH` | 与启动回放共用读取函数，每次重新读取保留区并校验。有效时打印 `generation`、寄存器以及可用的栈和文本，无有效记录时打印 `CRASH: no record`。 |
| `CRASH CLR` | 清除记录的有效标记。魔数回读为零且重新查询无记录时才回复 `CRASH: cleared`，否则回复 `CRASH: clear failed (readback)`。 |
| `CRASH TEST` | **覆盖当前记录**，写入带 `TEST` 文本的测试记录。请先保存需要分析的现场。 |

`crash::clear()` 清除当前捕获状态 `ACTIVE`，用 volatile 写将 `0x07C7F200` 的 `CRSH` 魔数置零，
按 32 B 步长对整条 420 B 记录执行 `DCCMVAC`，最后执行 `DSB SY` 并回读魔数。该操作保留其余
记录字节，不影响 §5 的 `GAID` 诊断块。

真机验收时，先用 `CRASH` 确认有记录。无记录时可用 `CRASH TEST` 建立样本。发送 `CRASH CLR`
并确认回复 `CRASH: cleared`，立即查询一次，热复位后再查询一次。期间没有新故障时，两次查询和
启动回放都应显示 `CRASH: no record`，下一次捕获应从 `generation=1` 开始。

## 4. 错误码速查

| 函数 | 返回 |
|---|---|
| `ql_uart_open(3,..)` | `0` 成功；`-2` 已 open（当成功）；`-4` port≥4；`-5` 分配失败 |
| `ql_uart_write(3,..)` | `>0` 入环字节数；`-4` port≥4；`-8` 环满/内部；`-9` 未 open；`-12` 其它 |
| `ql_uart_read(3,..)` | `0` 空；`>0` 读到字节数；`-4` port≥4；`-11` 未 open/参数错 |
| `ql_uart_get_rx_data_len(3)` | `>=0` 可读字节数 |
| `ql_rtos_task_create(..)` | `0` 成功；`<0` 失败（错误码记入诊断块 `+0x0c`，不复位） |
| `ql_rtos_task_sleep_ms(ms)` | 内部把 `<5` 当 5；`1000` = 1 s |

## 5. 诊断保留区（`0x07C7F100`，u32 LE，跨热复位保留）

| 偏移 | 字段 | 写入者 |
|---|---|---|
| `+0x00` | magic `"GAID"` = `0x44494147` | `[app+8]`（防呆通过后） |
| `+0x04` | guard 位：bit0 `r0==0x06B51BBC`，bit1 resolver 匹配（`3` = 通过） | `[app+8]` |
| `+0x08` | `[0x06BF2F84]` 实读值（BETA0905 应为 `0x06ACB071`） | `[app+8]` |
| `+0x0c` | `ql_rtos_task_create` 返回码（`0` = 成功） | `[app+8]` |
| `+0x10` | 置位前 `*(u8*)0x06B32F54` 旧值 | `rust_main` |
| `+0x14` | `ql_uart_open(3,115200,0)` 返回码 | `rust_main` |
| `+0x18` | 最近一次 `write_all` 返回码（`>0` = 已入环） | `rust_main` |
| `+0x1c` | 最近心跳 tick | `rust_main` |

`[app+0]` 不写该区域（DDR/OS 尚未就绪）；正常路径下 `+0x04` 应为 3、`+0x0c` 应为 0、`+0x14` 应为 0 或 -2。

## 6. 真机验证（`4117db09…`，行为等价于本仓库 `bringup`）

* 刷入后约 4 s 起 REPL 输出 `pure rust alive #1`、`#2`…（每秒一行，稳定）。
* 在 REPL 发送 `BOOT`：输出 `DL magic set, reset to download`，随后 USB 重新枚举出下载口。
* 门控根因验证：不置 `[0x06B32F54]` 时心跳被 `0x067D627A` 丢弃（无输出）；置 1 后正常。
* 版本防呆验证：底座不匹配（BETA0606）时不建任务、不复位，AT 口存活。
