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
| `ql_uart_write(port, buf, len)` | `0x06A55293` | 非阻塞：把数据拷入 4 KiB TX 环并返回**实际入环字节数**（`>0`）。返回 `-4`=port≥4、`-9`=未 open、`-8`=环满/内部错误、`-12`=其它。**USB 未就绪/门控关闭时仍可能返回 len**（数据随后被 TX 任务丢弃，见 §2）。 |
| `ql_uart_read(port, buf, len)` | `0x06A5552B` | 非阻塞：返回读到的字节数（`0`=空环）、`-4`=port≥4、`-11`=未 open/参数错。 |
| `ql_uart_get_rx_data_len(port)` | `0x06A55639` | 返回 RX 环中可读字节数（未 open 时 0）。 |

本仓库调用方式：`ql_uart_open(3, 115200, 0)`；写用 `write_all`（短写循环，最多 64 次）；
RX 轮询 `rx_len` → `read`（每次最多 32 B，最多 8 轮/周期）。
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

## 3. 应用层行为（`apps/bringup`）

1. `enable_tx()`（读旧值 → 写 1 → `dsb`）。
2. `open()`：`ql_uart_open(3, 115200, 0)`；rc 记诊断块 `+0x14`。
3. 循环：格式化 `pure rust alive #<n>\r\n`（`<n>` 从 1 开始，u32，`\r\n` 结尾）→ `write_all` →
   rc 记 `+0x18`、tick 记 `+0x1c` → 轮询 RX → 检查 `BOOT` → `ql_rtos_task_sleep_ms(1000)`。
4. `BOOT` 检测：RX 历史 64 B 环形缓冲（满则丢最旧字节，跨块仍可匹配）；在缓冲内找连续字节
   `B O O T`（`0x42 0x4F 0x4F 0x54`）。命中 → `ec200a_hal::download::enter_download()`（见 `boot_abi.md` §5）。
5. 失败处理：`open` 返回负值（如 `-5`）时循环继续（`write_all` 返回 `-9`，每秒仍重试），**不复位**；
   `ql_rtos_task_create` 失败时 `[app+8]` 只记录错误码并返回，**不复位**。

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
