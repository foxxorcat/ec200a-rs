# 示例串口命令

连接正常模式 `2C7C:6005` 的 **Quectel USB REPL Port**（port 3 / `MI_20`），115200 8N1、无流控。不要把命令发往 AT 口。在 SDK 根目录运行以下命令，CLI 会自动选择唯一的 REPL 口。

```text
cargo --offline ec200a monitor --timestamps --reconnect
```

每次输入一行，按回车发送，等完整应答后再继续。其他串口终端可用 CR 或 LF 结尾。按 `Ctrl+C` 退出监控并释放串口。可用 `--port COMx` 指定实际端口，用 `--log <路径>` 追加接收日志。请先创建日志目录。日志可能含设备标识、地址和短信内容，请只保存在本机并在分享前脱敏。

| 示例 | 首次连接时看什么 |
|---|---|
| `bringup` | 每秒输出 `pure rust alive #…`，不支持 `PING`。 |
| `embassy_demo` | `PING` 返回 `PONG`，`MEM` 显示堆范围及用量。 |
| `os_demo` | `PING` 返回 `PONG`，`STATS` 显示累加值、接收数及后台执行次数。 |
| [net_demo](#net_demo) | 等 `net: shell ready` 后发送 `PING`，收到 `PONG` 后用 `STATUS` 检查联网状态。 |
| [periph_demo](#periph_demo) | 每 3 秒输出心跳，`PING` 返回 `PING: PONG`。可先用 `STATUS`、`PM`、`RTC` 观察。 |

> **所有示例的 `BOOT` 都会触发复位并进入下载模式。** `bringup` 在接收缓冲区中匹配到这个子串就会触发。不要把包含该字样的测试文本粘贴进串口。下载前先退出监控，按[烧录条件](dev_debug_toolchain.md#13-一键刷机的实施条件)检查设备。

## net_demo

[网络示例](../../examples/net_demo/src/main.rs)启动后等待驻网，尝试一次 IPv4 PDP 激活。弱网或无 SIM 卡时，启动时间可能超过 CLI 的 30 秒 `PING` 探测窗口。拨号失败后不会自动重拨。先看 `STATUS` 中的 `reg` 和 `online`，二者分别表示网络注册和数据连接状态。

### 查询和联网

| 用途 | 命令 | 行为与注意事项 |
|---|---|---|
| 蜂窝诊断 | `STATUS`、`CELL`、`NITZ`、`PWR`、`EVENTS` | 查询 SIM、注册和数据会话、小区、网络时间、电源及事件统计。 |
| 设备和信号 | `INFO` | 输出完整 IMEI、ICCID、IMSI 和信号指标。公开日志前请移除标识符。 |
| 网络观测 | `USBNET`、`NETSTAT`、`FW DUMP` | 读取模式、接口统计和规则。`status=0` 描述 CID/PDP 绑定，不能据此判断 RNDIS 断开。 |
| DNS 与 HTTP | `DNS [host]`、`SYNC [host]`、`ASYNC [host]` | 默认访问 `example.com`，会产生网络流量。 |
| HTTPS | `HTTPS [host]`、`HTTPS_ASYNC [host]` | TLS 1.2，仅使用 443 端口，验证证书和主机名。`HTTPS_INSECURE [host]` 仅限手动排障，单次禁用对端认证，不自动降级。见 [TLS 客户端](../net/tls_abi.md)。 |
| 监听与转发 | `LISTEN`、`LISTEN LAN [port]`、`PROXY <lan_port> <dst_ipv4:port>` | `LISTEN` 走回环。LAN 默认在 `0.0.0.0:18101` 等待 30 秒，可能对 WAN 可见。代理只接入 `192.168.43.100` 的一条 TCP 连接，见[测试条件](../net/net_firewall_abi.md)。 |

### 短信、拨号与持久配置

| 用途 | 命令 | 行为与注意事项 |
|---|---|---|
| 短信 | `SMS`、`SMS WATCH`、`SMS WATCH OFF`、`SMS READ <index> [PDU]`、`SMS SEND <number> <text>` | 使用到达事件的原始索引。读取可能置已读，发送可能计费，提交成功不代表送达。 |
| 配置存储 | `NV READ`、`NV` | 前者只读，后者会写两次 APP 测试槽并校验，重启后可读回序号和 CRC。 |
| 重新拨号 | `DIAL` | 尝试停止并重新建立 IPv4 数据会话，可能中断现有连接。 |
| USB 网卡 | `USBNET MODE 1`、`USBNET MODE 3` | 分别选择 ECM、RNDIS。会写 NV，重启后生效，USB 端口可能变化。 |
| USB 数据会话 | `USBNET OPEN`、`USBNET CLOSE` | 操作 CID 1，也可能清除自动拨号配置。 |

更改 USB 配置前，先保存当前模式并阅读[USB 防失联与回退清单](../abi/qpy_onchip_abi.md#72-usb-防失联与回退清单)。

## periph_demo

[外设示例](../../examples/periph_demo/src/main.rs)启动时回放崩溃记录，不主动驱动外部引脚。先做只读检查，再按实际接线选择测试。`LOOP`、`PM VOTE` 和 `WDT` 系列必须按[完整命令行](../../examples/periph_demo/src/commands.rs)发送。

### 只读观测

| 用途 | 命令 | 行为与注意事项 |
|---|---|---|
| 运行状态 | `PING`、`STATUS`、`PM` | `STATUS` 显示系统 tick 和开关机原因码。`PM` 核对底座指纹后显示睡眠开关、锁票数、USB 忙状态、阻睡位、系统许可及浅睡和 D2 返回计数。 |
| 电压 | `ADC`、`ADC 0`、`ADC 1` | 默认两路。每路报告一次采样及另 10 次采样的平均、最小和最大耗时。ADC0 脚 45、ADC1 脚 44，输入范围 0…VBAT_BB。未供电时禁止外部输入。 |
| 日历 | `RTC` | 首次建立基线。至少 10 秒后再查，比较 RTC 原始计数起止值、差值和 5 ms 系统 tick 差。命令不支持校时。 |
| 随机序列 | `RNG` | 固定种子生成四个可复现的 PCG32 样本，仅用于测试。 |

### 环回与总线

**断电后接线。** 下表使用 EC200A-CNHA 模组脚号，选择模组侧 1.8 V 测试点，每根环回线建议串联 1 kΩ。先排除其他驱动，禁止直接接 3.3 V 或 5 V。详见[接线与复用冲突](../hal/pinout_periph.md#55-汇总接线表)。

| 接线 | 命令 | 验证内容 |
|---|---|---|
| 脚 1 → 2 | `LOOP GPIO`、`LOOP PWM` | 依次验证 GPIO28 驱动、GPIO29 边沿唤醒与取消，以及 PWM0 高低电平、方波轮询和 EXTI 计数。 |
| 脚 63 → 66 | `LOOP UART` | UART1 TX → RX，同步和异步环回、分拆句柄释放。 |
| 脚 38 → 39 | `LOOP SPI` | SPI0 MOSI → MISO，全双工、不等长传输、异步取消及恢复。 |
| 对应的单根环回线 | `GPIO`、`UART1`、`SPI0`、`SPI0_BLK` | 各自单项测试。`SPI0_BLK` 用于对照同步传输。 |
| 脚 41 SCL、42 SDA | `I2C [addr]`、`I2C_BLK [addr]` | 两线分别[外接上拉到 1.8 V](../hal/pinout_periph.md#54-i2c-引脚与上拉)。指定地址时读取一个字节。省略地址时，异步命令扫描 `0x08…0x77`，同步命令只测 `0x08`。 |

### 电源、文件与故障测试

| 用途 | 命令 | 行为与注意事项 |
|---|---|---|
| 睡眠投票 | `PM VOTE` | 保持 USB 连接。仅在 `USB_BUSY` 有效、自动睡眠关闭且未持有睡眠锁时测试。命令输出五个阶段的快照，最后恢复禁睡。 |
| 文件 | `FS`、`FS_KEEP`、`FS_READ` | `FS` 写入、替换并清理测试文件。用 `FS_KEEP` 留存，重启后用 `FS_READ` 核对。 |
| 崩溃记录 | `CRASH`、`CRASH CLR`、`CRASH TEST`、`DBG_MAIN` | 分别回放、清除、写入测试记录和选择另一条 [UART0 异常输出路径](../abi/uart_debug_abi.md)。[核] `DBG_MAIN` 的提示文字有误，TX 仍指向脚 12。另见 [port 3 与黑匣子](../abi/usb_port3.md)。 |
| 软件看门狗 | `WDT` 或 `WDT STALL` | 二选一，每次启动限一次。前者立即喂狗并请求停止。后者需要二次确认，**会故意停喂并等待复位**。 |

需要验证复位时，把 `WDT STALL` 安排在最后。收到提示后，须在 30 秒内用下一行 `WDT STALL CONFIRM` 确认。先阅读[验收判据](../hal/power_and_onchip_periph.md#73-单独安排的有副作用试验)，确保当前没有未完成的写入。
