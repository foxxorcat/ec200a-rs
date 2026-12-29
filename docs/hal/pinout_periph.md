# EC200A-CNHA 外设引脚与底层编号对照

> **状态**　GPIO/ExtInt、UART、SPI、I2C、ADC、RTC、软件 WDT 已接入 FFI（`crates/ec200a-sys/src/addr.rs` + `ffi.rs`）
> 与 HAL（`ec200a_hal` 片上驱动）。工程采用
> `Peripherals`/`Peri` 强类型所有权与 `Blocking`/`Async` 双模式驱动，并由 `examples/periph_demo` 验证。
> 固件底座 `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905`；
> 物理脚以 Quectel QuecPython 官方 Pin 页 `EC200A/UC200A` 表为准，并用手册 Table 6 的专用外设脚、
> 本机 `app.dec` 的 GPIO 映射表与 OSLO 反汇编交叉核对。分级：**[核]** = 反编译、字节 dump、官方文档原文或注明条件的实板记录直接确认；
> **[推]** = 多条证据推断；**[未]** = 现有证据无法确认。
>
> **来源**（网页抓取/核对日期 2026-12-25；归档只读）：
> 1. QuecPython 文档：[machine.Pin（`#label_pinmap`：`EC200A/UC200A` 30 项与 `EC200A-V1` 29 项）](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/peripherals/machine/machine.Pin.html#label_pinmap)、
>    [machine.UART](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/peripherals/machine/machine.UART.html)、
>    [machine.SPI](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/peripherals/machine/machine.SPI.html)、
>    [machine.I2C](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/peripherals/machine/machine.I2C.html)、
>    [machine.ExtInt](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/peripherals/machine/machine.ExtInt.html)
>    （ExtInt 页只有 API 说明，无独立引脚表；引脚即 Pin 页的 GPIO 表）。
> 2. 归档：`docs/Quectel_EC200A系列_QuecOpen_硬件设计手册_V1.2-1.txt`（Table 6 引脚描述、§4.4 PCM/I2C、
>    §4.6 UART、§4.10 SPI、§4.11 RMII、USB_BOOT/RST_N 备注）；`docs/EC200UA_C4-P01系列开发板原理图.txt`
>    （EC200U(A) 板；仅作 EVB 网络名参考）。
> 3. 固件：`app.dec`（`machine` 模块表 `0x73D48C8`；`Pin` `0x73D2630`、`ExtInt` `0x73D1C1C`、`UART` `0x73D2E08`、
>    `SPI` `0x73D1E0C`、`I2C` `0x73D1F20`；映射表 `0x073E7198`/`0x073E7020`/`0x73E7330`/`0x73E7F74`/`0x73E7310`）；
>    OSLO p4/p3/p5（`ql_gpio_*`/`ql_eint_*`/`ql_uart_*`/`ql_spi_*`/`ql_i2c_*`，见 `docs/abi/oslo_exports.csv`、
>    `docs/abi/ql_symbols.csv`）。
> 4. 原始调研记录（gitignored）：`tools/scratch/pin_gpio_findings.md`、`tools/scratch/pin_bus_findings.md`、
>    `tools/scratch/pin_web_tables.txt`。
>
> **编号体系（先分清 4 套）**：① 模块物理脚 1..144；② QuecPython 逻辑 GPIO 号 `Pin.GPIO1..47`（官方表只列
> EC200A-CNHA 30 个有效脚）；③ 芯片 GPIO 号 0..127（OSLO `ql_gpio_*`/`ql_eint_*` 的 `pin` 参数、`pin_to_padreg`
> 索引）；④ 手册 Table 6 的硬件 GPIO 名（`GPIO1..8`，只对应 8 个“GPIO 引脚”，与 QuecPython 编号**不同**）。
> ②→③ 由 app 层 47 项映射表完成；③→① 固件不保存，物理脚号只能查官方 Pin 页/手册。

---

## 0. 结论速查

| 主题 | 结论 |
|---|---|
| GPIO 编号 | `Pin.GPIO1..47` = 1..47；**不是直接透传**：app 先查 47 项表 `0x073E7198`（Pin）/`0x073E7020`（ExtInt，两表字节相同）→ **芯片 GPIO 号**（OSLO `pin`）。有效 31 个（官方 30 项 + `GPIO34`），invalid 16 个（表值 `0x80`）；`ExtInt` 与 `Pin` 同一编号空间（无差 1；`ExtInt.GPIO0` 无效）[核] |
| OSLO 侧 | `ql_gpio_*`/`ql_eint_*` 的 `pin` = **芯片 GPIO 号**（`<0x80` 即 0..127；`0x80` 被内部 `-93` 拒绝），**不再二次查表**；`ql_gpio_init(pin,dir,pull,value)` 4 参；`ql_eint_register(pin,trigger,pull,irq_cb,wu_cb)`；app `Pin`/`ExtInt` 都经懒绑定 wrapper 调用 [核] |
| UART | `ql_uart` port 0..3：**0 = UART0 调试**（TX 脚12/RX 脚11，`0xD4017000`；printf 输出；`ql_uart_open(0)` 仅屏蔽部分输出）；**1 = UART1**（TX 脚63/RX 脚66，“BT PORT”）；**2 = UART2 主 UART/AT**（TX 脚67/RX 脚68，流控 RTS 脚65/CTS 脚64，DTR 脚66）；**3 = 虚拟 USB CDC**。app `machine.UART(UARTn,...)` 经表 `0x73E7330`（0→0,1→1,2→2,3→3）直通 [核] |
| SPI | 硬件 SSP + DMA（非 bit-bang）。`ql_spi` port 0..2：port0=SSP0@`0xD401B000`（CS37/CLK40/MOSI38/MISO39）；port2=SSP1@`0xD401B800`（CS26/CLK27/MOSI25/MISO24）；port1=SSP2@`0xD401C000`（pad4-7，本机未引出，与 RMII pad 重叠）。**app `SPI0→ql0`、`SPI1→ql2`、`SPI2→ql1`**（表 `0x73E7F74` 0→0,1→2,2→1）；`SPI3` 失败 [核] |
| I2C | `ql_i2c` 仅 port 0/1：I2C0=base `0xD4011000`，**SCL 脚41/SDA 脚42**；I2C1=base `0xD4010800`（pad10/11；本机 143/144=GRFC，**不可用**）。app `I2C0(0)→ql0`、字面量 `1→ql1`；`bus 2/3` 必 `i2c init fail`；无 `I2C1` 常量。**必须外部 1.8 V 上拉**（手册参考 4.7 kΩ×2 到 1.8 V）[核]/[推] |
| 环回首选 | **GPIO**：`Pin.GPIO28`（脚1，输出）→1 kΩ→`Pin.GPIO29`（脚2，输入+ExtInt）；**UART**：`UART1` 脚63(TX)→1 kΩ→脚66(RX)；**SPI**：`SPI0` 脚38(MOSI)→1 kΩ→脚39(MISO)（CS37/CLK40）；**I2C**：脚41/42 + 4.7 kΩ×2 到 `VDD_EXT`(1.8 V)。全部 1.8 V 域 |
| 必须避开 | RMII/RGMII 73–84、119–122，另留脚 62（EMAC 改写 GPIO43 复用）；UART0 11/12；UART2 64–68；UART1 63/66（若用 UART1 环回）；SPI0 37–40；SPI1 24–27；I2C 41/42；USB 69–71；**USB_BOOT 115**（开机前禁上拉）；**RST_N 119**（开机成功前禁上拉）；PWRKEY 21、RESET_N 20；SIM 13–17；SD 23/28–34；状态 6/61；音频 123–126/140；WLAN 118/127/129–136；GRFC 143/144；RESERVED 18/43/47/55/113–114/116–117/128/137–138/141–142；VDD_EXT 7 |

---

## 1. 引脚表与编号体系

### 1.1 官方 Pin 页表与型号判定

QuecPython Pin 页 `#label_pinmap` 按模组分表：`EC200A/UC200A` 列 **30 个 GPIO**（`Pin.GPIO1..15,18,19,20,22,27,28,29,30,35,36,43,44,45,46,47`）；`EC200A-V1` 列 **29 个**（少 `GPIO36`/脚119，且 UART1/SPI1/I2C1 引脚不同）。本机 `EC200ACNHAR01A01M16`（EC200A-CNHA）采用 **`EC200A/UC200A` 表**：

- 固件有效集合含 `GPIO36→芯片20`（官方 `EC200A/UC200A` 的 `GPIO36→脚119`）；V1 表无 GPIO36 [核：表/字节]。
- 手册 V1.2 无 I2C1，143/144=GRFC2/GRFC1；V1 才把 I2C1 放 143/144 [核：手册]。
- QuecPython UART 页型号注：`EC200ACN_LA`、`EC200AEU_V1HA`、`EC200AAU_V1HA`、`EC200ACN_V1DA` 的 UART1 引脚与其他型号不同；EC200A-CNHA 不在例外名单 → UART1 = 脚63/66 [核：网页]。
- 结论：**物理脚号用 `EC200A/UC200A` 表**；`EC200A-V1` 的差异只列在 §1.4 供区分 [推，证据充分]。

### 1.2 EC200A-CNHA 30 个有效 GPIO 全表

列：QuecPython 逻辑号 → 物理脚 → 固件映射的芯片 GPIO 号（`app` 表值）→ 手册/EVB 复用说明 → 环回自测可用性。
“手册硬件 GPIOx”指手册 Table 6 “GPIO 引脚”分类里的硬件命名（见 §1.3）。

| QPY GPIO | 物理脚 | 芯片 GPIO | 复用/说明 | 自测可用性 |
|---:|---:|---:|---|---|
| GPIO1 | 27 | 25 | PCM_CLK；EC200A SPI1 CLK；EC200A-V1 UART1 RX | 避开（PCM/SPI1） |
| GPIO2 | 26 | 26 | PCM_SYNC；SPI1 CS；V1 UART1 TX | 避开（PCM/SPI1） |
| GPIO3 | 24 | 28 | PCM_DIN；SPI1 MISO | 避开（PCM/SPI1） |
| GPIO4 | 25 | 27 | PCM_DOUT；SPI1 MOSI | 避开（PCM/SPI1） |
| GPIO5 | 5 | 123 | 手册硬件 GPIO5；EVB `NET_MODE`；LED 任务默认驱动芯片 123（`Pin(GPIO5)` 初始化才由 `ql_check_pin_net_mode` 置 `0x6BDF087=1` 放手） | 可用但**不首选** |
| GPIO6 | 135 | 21 | WLAN_WAKE | 避开（WLAN） |
| GPIO7 | 136 | 22 | WLAN_EN；V1 SPI1 CS | 避开（WLAN） |
| GPIO8 | 68 | 51 | MAIN_RXD（UART2 RX） | 避开（UART2） |
| GPIO9 | 3 | 119 | 手册硬件 GPIO3；EVB `SLEEP_IND` | **可用**（备选） |
| GPIO10 | 40 | 33 | SPI0 CLK | 避开（SPI0） |
| GPIO11 | 37 | 34 | SPI0 CS | 避开（SPI0） |
| GPIO12 | 38 | 36 | SPI0 MOSI/DOUT | 避开（SPI0） |
| GPIO13 | 39 | 35 | SPI0 MISO/DIN | 避开（SPI0） |
| GPIO14 | 67 | 52 | MAIN_TXD（UART2 TX） | 避开（UART2） |
| GPIO15 | 13 | 19 | USIM_DET | 避开（SIM） |
| GPIO18 | 65 | 31 | MAIN_RTS（UART2 流控，模组输入） | 避开（UART2） |
| GPIO19 | 64 | 32 | MAIN_CTS（UART2 流控，模组输出） | 避开（UART2） |
| GPIO20 | 139 | 99 | 手册硬件 GPIO8；EVB(EC200U) `BT_EN` | **可用**（EVB 注意） |
| GPIO22 | 127 | 24 | WLAN_PWR_EN | 避开（WLAN） |
| GPIO27 | 28 | 37 | SD_DATA3；**ExtInt 唯一走普通 IRQ 的 GPIO**（app 对其它 GPIO 走 wakeup 路径） | 避开（SD） |
| GPIO28 | 1 | 117 | 手册硬件 GPIO1；EVB(EC200U) `WAKEUP_IN` | **首选（输出）** |
| GPIO29 | 2 | 120 | 手册硬件 GPIO2；EVB(EC200U) `AP_READY` | **首选（输入 + ExtInt）** |
| GPIO30 | 4 | 118 | 手册硬件 GPIO4；EVB(EC200U) `W_DISABLE#` | **可用**（备选） |
| GPIO35 | 42 | 50 | I2C_SDA | 避开（I2C） |
| GPIO36 | 119 | 20 | RGMII/RMII_RST_N；**开机成功前禁止上拉** | 避开（RMII/boot） |
| GPIO43 | 62 | 23 | 手册 GPIO6，EVB(EC200U) `MAIN_RI`。UART 初始化能改写电平，EMAC 初始化写 `0xD401E138 = 0x1040` [核] | **避开（EMAC 与串口辅助信号）** |
| GPIO44 | 63 | 54 | 手册硬件 GPIO7；UART1 TX；GNSS_TXD；EC200ACN_LA 不支持 | 避开（UART1） |
| GPIO45 | 66 | 53 | UART1 RX；GNSS_RXD；EVB `MAIN_DTR` | 避开（UART1） |
| GPIO46 | 6 | 126 | NET_STATUS（网络状态指示） | 避开（状态灯） |
| GPIO47 | 23 | 43 | SD_DET | 避开（SD） |
| （GPIO34） | —（官方表无） | 16 | 固件映射**有效**但官方 30 项无物理脚 | [未]/不推荐 |

> 说明：上表“物理脚”列来自官方 Pin 页 `EC200A/UC200A` 表；“芯片 GPIO”列来自 `app.dec` 表
> `0x073E7198` 字节 dump（31 个有效值互不重复）；“复用”列来自手册 Table 6、EVB 原理图与 Pin 页注。
> 物理脚 1/2/3/4/5/62/63/139 即手册 Table 6 “GPIO 引脚”分类的 8 个专用 GPIO（硬件 `GPIO1..8`，VDD_EXT 1.8 V 域），
> 对应 QuecPython 的 GPIO28/29/9/30/5/43/44/20 [核]。

### 1.3 手册硬件 GPIO 名 vs QuecPython 编号（易混点）

手册 Table 6 “GPIO 引脚”只列 8 个脚：`GPIO1=脚1`、`GPIO2=脚2`、`GPIO3=脚3`、`GPIO4=脚4`、`GPIO5=脚5`、
`GPIO6=脚62`、`GPIO7=脚63`、`GPIO8=脚139`（VDD_EXT 1.8 V 域、不用则悬空）。这是**硬件/旧命名**，
与 QuecPython Pin 页编号不同：同一批脚在 QuecPython 里是 `GPIO28/29/9/30/5/43/44/20`（上表可逐项对上）。
因此：**写代码/查表一律用 QuecPython `Pin.GPIOx` 或芯片 GPIO 号，不要拿手册的 `GPIO1..8` 当 `Pin.GPIO1..8`**。
手册其余 GPIO（如脚 27/26/24/25 的 PCM 脚、脚 64–68 的主 UART 脚等）以专用外设名出现，QuecPython 表给出其逻辑 GPIO 号 [核：手册 + 网页 + 映射表]。

### 1.4 EC200A-V1 差异（本机不适用，供来料区分）

| 项 | EC200A/UC200A（本机） | EC200A-V1 |
|---|---|---|
| GPIO 数 | 30（含 GPIO36→119） | 29（无 GPIO36） |
| UART1 | TX 脚63 / RX 脚66 | TX 脚26 / RX 脚27 |
| SPI1 | CS26/CLK27/MOSI25/MISO24 | CS136/CLK135/MOSI127/MISO62 |
| I2C | 仅 I2C0（41/42） | I2C0（41/42）+ I2C1（143/144） |
| 备注 | 手册 V1.2：143/144=GRFC | Pin 页 `EC200A-V1` 表 |

---

## 2. `machine.Pin` / `machine.ExtInt` → OSLO `ql_gpio_*` / `ql_eint_*`

### 2.1 app 层 API 行为（`app.dec`）

**`Pin(gpio, dir=-1, pull=-1, value=-1)`**（构造 `0x735D650`；`init` 实现 `0x735D59C`）[核]：
- `gpio==0 || gpio>47` → 抛 `invalid pin`；默认值：`dir=1(OUT)`、`pull=0(PULL_DISABLE)`、`value=0`。
- `init(dir=,pull=,value=)` 中 `-1` 表示不改；`dir>1`/`pull>2`/`value>1` 分别抛
  `invalid pin dir/pull/value ...`；组 `{dir,pull,value}` 调 `0x738E3DC(gpio,cfg)` → 查表 → `ql_gpio_init(pin,dir,pull,value)`
  → `ql_check_pin_net_mode(1,pin)`；失败抛 `GPIO initialization failed`。
- 方法：`read()`→`ql_gpio_get_level(pin,&v)`；`write(v)`/`on()`/`off()`→`ql_gpio_set_level(pin,v)`；
  `value(v)` 无参读/有参写；`set_dir(d)`→`ql_gpio_set_direction(pin,d)`；`get_dir()`→`ql_gpio_get_direction`；
  `__del__`→`ql_gpio_deinit(pin)` + `ql_check_pin_net_mode(0,pin)`；`blink` 由软件定时翻转 [核]。
- `Pin` 方法全部先查映射表 `0x738E3B8`（表 `0x073E7198`）；`pull` 只能通过 `init` 传入（app **未懒绑定**
  `ql_gpio_set_pull/get_pull`）[核]。

**`ExtInt(pin, mode, pull, callback, filter_time=0)`**（构造 `0x735CFA8`）[核]：
- `pin>48` → 抛 `invalid pin value`；`mode>2` → `invalid mode value`；`pull>2` → `invalid pull value`；
  `filter_time<0` → `invalid fliter time value`（原文拼写）；`filter_time>0` 建消抖定时器（表 `0x73EB2A4`）。
- `mode`：`IRQ_RISING=0`、`IRQ_FALLING=1`、`IRQ_RISING_FALLING=2`；传给 OSLO 时 `trigger = mode+1`
  （1=rising、2=falling、3=both）[核]。
- 构造走**同一张映射表**（`0x738E238` 用 `0x073E7020`，与 Pin 表字节相同）→ `ql_eint_register(pin,trigger,pull,irq_cb,wu_cb)`；
  查表失败/注册失败抛 `Interrupt initialization failed`。`ExtInt.GPIO0..47=0..47`，但表 key 只有 1..47 →
  `ExtInt(GPIO0)` 与 `ExtInt(GPIO48)` 均失败；`>48` 先抛 `invalid pin value` [核]。
- 方法：`enable()`/`disable()` → 按运行表 `0x746E3B4` 选择 `ql_eint_enable(pin, trigger)` 或
  `ql_eint_enable_wakeup(pin, trigger)`（`trigger = mode+1`，1=上升/2=下降/3=双沿）；`read_level()`→`ql_gpio_get_level`；`read_count(is_reset)` 返回
  `(上升计数, 下降计数)`（`0x73EB064+8*gpio`、`0x73EB068+8*gpio`）；`count_reset()` 清零；`line()` 返回 `gpio` [核]。
- **中断路径差异**：app 对 **除 `GPIO27`（芯片 37）外的所有 GPIO** 走 `ql_eint_enable_wakeup` + `gpio_wu_irq`
  回调；只有 `GPIO27` 走普通 `ql_eint_enable` + `gpio_irq`。
- **回调上下文（IDA 复核）**：`ql_eint_register` 的两个回调均为无参 `void cb(void)`，用户函数注册为 per-pin
  HISR entry，由硬向量激活，仍在 ISR/HISR 上下文，不是普通任务；没有 pin/level 参数，pin 必须由固定
  trampoline 保存 [核]。
- **一次触发后的屏蔽（IDA 复核）**：普通路径硬 ISR 清 `GPIOReg+0xA8` 与有效 flag，激活 HISR 后不恢复；
  wakeup 路径同样会屏蔽。重复触发必须重新 `ql_eint_enable` / `ql_eint_enable_wakeup`，不必重新 register [核]。
- `ql_eint_register` 初次配置已做边沿使能。HAL 给每个引脚分配一个静态 `WakerSlot`。HISR 先递增
  事件计数，再取出等待者，退出槽位的临界区后调用 `wake`。`ExtiInput` 在 wait 完成或取消时
  禁用中断、注销回调并清空槽位，下次 wait 再注册并使能 [核]。
- [核] GPIO29 的 `0xD401E0C0` bit6 在回调后保持屏蔽。连续计数期间保持注册，任务每次消费后显式调用 #287，GPIO27 则用普通 `ql_eint_enable`。HISR 不调用这两个函数。见[硬中断、HISR 与原厂重武装证据](power_and_onchip_periph.md#63-exti-从注册到唤醒分派)。

### 2.2 QuecPython GPIO → 芯片 GPIO 完整映射（47 项）

表地址 `0x073E7198`（Pin）与 `0x073E7020`（ExtInt），字节完全相同：47×8 B `{u32 key, u32 value}`；
`key=1..47`，`value=0x80(128)` 为 invalid 哨兵。有效 31 个，31 个 value 互不重复 [核：字节 dump]。

| key | value | key | value | key | value | key | value |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 25 | 13 | 35 | 25 | 128 | 37 | 128 |
| 2 | 26 | 14 | 52 | 26 | 128 | 38 | 128 |
| 3 | 28 | 15 | 19 | 27 | 37 | 39 | 128 |
| 4 | 27 | 16 | 128 | 28 | 117 | 40 | 128 |
| 5 | 123 | 17 | 128 | 29 | 120 | 41 | 128 |
| 6 | 21 | 18 | 31 | 30 | 118 | 42 | 128 |
| 7 | 22 | 19 | 32 | 31 | 128 | 43 | 23 |
| 8 | 51 | 20 | 99 | 32 | 128 | 44 | 54 |
| 9 | 119 | 21 | 128 | 33 | 128 | 45 | 53 |
| 10 | 33 | 22 | 24 | 34 | 16 | 46 | 126 |
| 11 | 34 | 23 | 128 | 35 | 50 | 47 | 43 |
| 12 | 36 | 24 | 128 | 36 | 20 | | |

- **invalid（16 个，值 128）**：`16,17,21,23,24,25,26,31,32,33,37,38,39,40,41,42`。
  `Pin(GPIOx)` 查表得 128 → `ql_gpio_init` 内部 `eint_cfg` 对 `>=0x80` 返回 `-93` → 抛
  `GPIO initialization failed`；`ExtInt` 同理抛 `Interrupt initialization failed` [核]。
- **有效（31 个）**：`1–15,18,19,20,22,27,28,29,30,34,35,36,43,44,45,46,47` = 官方 30 项 + **GPIO34**（→芯片 16）。
  `GPIO34` 官方 Pin 页无物理脚、手册无对应 → **不推荐/不可飞线** [未]；`GPIO23` invalid 且官方表无 23，自洽 [核]。
- 有效 value 集合（31 个互异）：`{16,19,20,21,22,23,24,25,26,27,28,31,32,33,34,35,36,37,43,50,51,52,53,54,99,117,118,119,120,123,126}`。

### 2.3 OSLO 导出与语义

OSLO 侧 `pin` = **芯片 GPIO 号**（0..127；`pin_to_padreg` 直接算 pad/MFPR 地址，如 `0xD401E0DC+4*pin` 等分组；
RMII 日志 `TX D0(GPIO6) MFPR=0xD401E0F4` 可验证；**不二次查表**）[核]。

| 导出名 | 入口（Thumb） | app wrapper | 签名（反编译） | 返回/语义 |
|---|---|---|---|---|
| `ql_gpio_init` | `0x06A53F89` | `0x7393858` | `int ql_gpio_init(int pin, int dir, int pull, int level)` | 0 / -1；`pin<0x80`；`dir=0` 先 `set_pull` 再置输入；`dir=1` 先置输出再 `set_level(level)`；随后写 pad 功能码（0x1040/41/42/43/45）+ `set_pull` [核] |
| `ql_gpio_deinit` | `0x06A5407B` | `0x739389C` | `int ql_gpio_deinit(int pin)` | 0；清 pad 功能/方向/上下拉 [核] |
| `ql_gpio_set_level` | `0x06A5409F` | `0x73938D0` | `int ql_gpio_set_level(int pin, int level)` | 0 / -1；**仅输出脚有效**（输入脚返回 -81 → app -1）[核] |
| `ql_gpio_get_level` | `0x06A540D7` | `0x7393908` | `int ql_gpio_get_level(int pin, uint8_t *out)` | 0 / -1 [核] |
| `ql_gpio_set_direction` | `0x06A540FB` | `0x7393940` | `int ql_gpio_set_direction(int pin, int dir)` | 0 / -1 [核] |
| `ql_gpio_get_direction` | `0x06A5412D` | `0x7393978` | `int ql_gpio_get_direction(int pin, uint8_t *out)` | 0 / -1 [核] |
| `ql_gpio_set_pull` | `0x06A54151` | （app 未绑定） | `int ql_gpio_set_pull(int pin, int pull)` | 0 / -1 [核] |
| `ql_gpio_get_pull` | `0x06A54183` | （app 未绑定） | `int ql_gpio_get_pull(int pin, uint8_t *out)` | 0 / -1 [核] |
| `ql_eint_register` | `0x06A541A9` | `0x73939B0` | `int ql_eint_register(int pin, int trigger, int pull, void *irq_cb, void *wu_cb)` | 0 / -1；`pin<0x80`；trigger 1=rising、2=falling、3=both [核] |
| `ql_eint_unregister` | `0x06A5435D` | `0x73939FC` | `int ql_eint_unregister(int pin)` | 0 [核] |
| `ql_eint_enable` | `0x06A545F5` | `0x7393A30` | `int ql_eint_enable(int pin, int trigger)` | 0 / -1 [核] |
| `ql_eint_disable` | `0x06A54625` | `0x7393A68` | `int ql_eint_disable(int pin)` | 0 / -1 [核] |
| `ql_eint_enable_wakeup` | `0x06A5465B` | `0x7393A9C` | `int ql_eint_enable_wakeup(int pin, int trigger)` | 0 / -1 [核] |
| `ql_eint_disable_wakeup` | `0x06A5468B` | `0x7393AD4` | `int ql_eint_disable_wakeup(int pin)` | 0 / -1 [核] |
| `ql_check_pin_net_mode` | `0x06A546B9` | `0x7393B08` | `void ql_check_pin_net_mode(int mode, int pin)` | 仅 `pin==123`（QPY GPIO5）生效 [核] |
| `ql_netlight_enable` | `0x06A546BF` | `0x7393B3C` | `int ql_netlight_enable(int state)` | 写 NVM `net_status_cfg.nvm` [核] |

- `ql_eint_register` 对若干芯片 GPIO（37..42、43、48、55–59、67/68、71–76、81–83、99、117–120、122–126 等）
  有特殊分组处理（`0x06A541A8` 内部按 `pin` 判分支）[核]。
- **GPIO5/脚5 特殊**：EVB 上叫 `NET_MODE`；OSLO LED 任务 `0x6AA846C` 默认 `quec_set_gpio_level(123,·)`
  驱动它当网络灯；只有 `Pin(GPIO5)` 初始化时 `ql_check_pin_net_mode(1,123)` 置 `0x6BDF087=1` 才放手
  （`__del__` 清 0）[核]。
- 上下拉取值：`0=DISABLE`、`1=PU`、`2=PD`（app 与 OSLO 一致）[核]。

---

## 3. UART / SPI / I2C

### 3.1 端口映射总表

| QuecPython/app | app→ql | ql 端口 | 硬件 | base | pinmux（pad/脚） | 物理脚 | 说明 |
|---|---|---|---|---|---|---|---|
| `UART.UART0`(0) | 0→0 | `ql_uart` 0 | UART0（调试） | **0xD4017000** | pad29/30 → 脚11/12 [推]，mux=1 [核] | RX 11 / TX 12 | `printf` 输出；[普通日志门控不能阻断 fatal](../abi/uart_debug_abi.md)；**勿环回** |
| `UART.UART1`(1) | 1→1 | `ql_uart` 1 | UART1（“BT PORT”；手册称第三 UART“UART2”） | `0xD4018000` [核] | pad53/54 → 脚66/63，mux=1 | TX 63 / RX 66 | 无 RTS/CTS；与 GPIO44/45、GNSS 复用；**推荐环回** |
| `UART.UART2`(2) | 2→2 | `ql_uart` 2 | UART2（主 UART/AT） | `0xD4036000` [核] | pad51/52 → 脚68/67；flow pad31/32 → 脚65/64，mux=1 | TX 67 / RX 68；RTS 65 输入 / CTS 64 输出；DTR 66 | 手册：用于数据传输和 AT 命令通信；**勿环回** |
| `UART.UART3`(3) | 3→3 | `ql_uart` 3 | 虚拟 USB CDC | — | 无 | USB | 非物理 UART；`ql_uart_open(3)` 只分配 4 KB 缓冲 |
| `SPI.SPI0`(0) | 0→0 | `ql_spi` 0 | SSP0 | **0xD401B000** | pad33–36（0x1081/0x9081） | CLK 40 / CS 37 / MISO 39 / MOSI 38 | **推荐环回** |
| `SPI.SPI1`(1) | 1→2 | `ql_spi` 2 | SSP1 | **0xD401B800** | pad25–28（0x1082/0x9082） | CLK 27 / CS 26 / MOSI 25 / MISO 24 | 与 PCM/GPIO1–4 共用；备选 |
| `SPI.SPI2`(2) | 2→1 | `ql_spi` 1 | SSP2 | **0xD401C000** | pad4–7 | 不在 Pin 表（本机未引出） | pad4–7 与 EMAC 的 MFPR 写入范围重叠 [核] |
| `SPI.SPI3`(3) | — | — | — | — | — | — | `spi init fail` |
| `I2C.I2C0`(0) | 0→0 | `ql_i2c` 0 | TWSI0 | **0xD4011000** | pad49/50 → 脚41/42，写 1 | SCL 41 / SDA 42 | OD；**必须外部 1.8 V 上拉** |
| （字面量 1；无常量） | 1→1 | `ql_i2c` 1 | TWSI1 | **0xD4010800** | pad10/11 | 本机不可用（143/144=GRFC）[推] | `machine.I2C` 无 `I2C1` 常量 |
| bus 2/3 | — | — | — | — | — | — | `i2c init fail` |

> [核] p3 `0x0683AE6C` 按端口号分支，`0x0683AE76` 取基址表 `0x06C03C10`。`0x0683AEF8`、`0x0683AEE0`、`0x0683AED0` 分别写入上表的 UART0/1/2 基址，两份 DDR 快照均一致。流控方向以模组为准，见[音频与 UART2 取证](../abi/audio_pcm_abi.md)。
> `SPI` 端口顺序注意：`ql_spi_init` 的 port0/1/2 分别是 SSP0/SSP2/SSP1，app 表 `0x73E7F74` 把
> `SPI0→ql0`、`SPI1→ql2`、`SPI2→ql1` 映射好 [核]。

### 3.2 UART

**app 层**（`machine.UART`，类型 `0x73D2E08`；构造 `0x735DF0C`，`init` `0x735DD9C`）[核]：
- 形态 `UART(UARTn, baudrate, databits, parity, stopbits, flowctl)`；常量 `UART0..UART3 = 0..3`
  （`UART4` 仅在网页列 STDOUT，本固件无该常量；app 构造允许 0..7，4..7 在 open 失败 → `UART(%d) init fail`）。
- 默认：`baud=115200, databits=8, stopbits=1, parity=0, flowctl=0`；`databits` 5..8、`parity` 0/1/2、
  `stopbits` 1/2、`flowctl` 0/1；支持波特率集合见 `pin_bus_findings.md`（含 300..921600、1M/1.842M/3.6864M/4.46875M）。
- `flowctl` 仅对 `port2`（UART2）生效；`UART1` 传 1 只做引脚重映射、不开启流控（网页注）[核]。
- `UART.GPIO1..47` 常量是 `control_485(gpio, level)` 的 RS485 方向脚（经逻辑 GPIO→芯片 GPIO 查表），
  **不是** UART 引脚重映射 [核]。
- 网页注：`uart0` 不建议使用；`UART2`/`UART1` 被初始化后“交互口”将无法使用，需 `close()` 或重启才恢复；
  EC200A 带内置 GNSS 的型号占用 UART1（TX 26/RX 27）；`EC200ACN_LA` 等型号 UART1 引脚不同 [核：网页]。

**OSLO `ql_uart_*`（p4，14 项）**[核]：

| 名称 | 入口（Thumb） | 签名 | 返回/语义 |
|---|---|---|---|
| `ql_uart_open` | `0x06A54BE5` | `int ql_uart_open(u32 port, u32 baud, u32 flow)` | 0 成功；-2 已 open；-4 port≥4；-1 配置失败；-5 缓冲分配失败；port 0 在判断已打开前就调用 #333 |
| `ql_uart_close` | `0x06A54D85` | `void ql_uart_close(u32 port)` | 释放缓冲/清 ctx；已打开的 port 0 关闭时调用 #332，未保存原状态 |
| `ql_uart_set_dcbconfig` | `0x06A54E73` | `int ql_uart_set_dcbconfig(u32 port, const u8 *dcb8)` | 0/-4/-6(NULL)/-7；port3 直接 0；flow 仅 port2 生效 |
| `ql_uart_get_dcbconfig` | `0x06A54F1D` | `int ql_uart_get_dcbconfig(u32 port, u8 *out8)` | port 3 直接返回 0，其他口读回 8 B DCB。运行表波特率为 0 时先复制 24 B 模板，有写副作用 |
| `ql_uart_write` | `0x06A55293` | `int ql_uart_write(u32 port, const void *buf, u32 len)` | 可等待内部信号量，返回入 TX 环字节数。错误 -4/-8/-9/-12。−12 的门控来自另一份配置模板，见下文 |
| `ql_uart_read` | `0x06A5552B` | `int ql_uart_read(u32 port, void *buf, u32 len)` | 0=空；>0 读出字节；-4/-11（未 open/参数错） |
| `ql_uart_get_rx_data_len` | `0x06A55639` | `int ql_uart_get_rx_data_len(u32 port)` | RX 环可读字节；未 open 0 |
| `ql_uart_disable_rx` | `0x06A55769` | `void ql_uart_disable_rx(u32 port, u32 en)` | `en=1` 时 TX 完成后把 RX 脚 MFPR 切回 GPIO（port1→pin53、port2→pin51） |
| `ql_uart_register_cb` | `0x06A54E0F` | `int ql_uart_register_cb(u32 port, void *cb)` | RX 回调（ctx+4） |
| `ql_uart_register_cb_ex` | `0x06A54E31` | `int ql_uart_register_cb_ex(u32 port, void *cb, u32 arg)` | RX 回调带参（ctx+0xC/+0x10） |
| `ql_uart_register_tx_cb` | `0x06A54E55` | `ql_uart_register_tx_cb(u32 port, void *cb)` | 写入 ctx+8，未核实返回值。两个回调阶段见 [UART TX](../abi/usb_port3.md) §2.1 |
| `ql_uart_flush_fifo` | `0x06A54F95` | `void ql_uart_flush_fifo(u32 port)` | 清 RX/TX 环 |
| `seagull_uart_putc` | `0x0683DA2F` | `void seagull_uart_putc(char c)` | 底层单字节输出（p3） |

**DCB 8 字节布局**（app→OSLO）[核]：`+0 u32 baud`；`+4 u8 databits_code`（0=5,1=6,2=7,3=8）；
`+5 u8 stop_code`（0=1,1=2）；`+6 u8 parity`（0=NONE,1=EVEN,2=ODD）；`+7 u8 flow`（0/1）。
OSLO 内部另有 28 B/端口配置（`0x6C03C1C+28*port`：`+4` baud、`+8` databits、`+9` stop、`+10` parity、`+13` flow 等）[核]。

[核] port 2 仅在 #42 首次打开且 `flow != 0` 时配置 pad31/32。#44 从 DCB 的 `+7` 更新 `0x06C03C61`，重新配置时向 `0xD4036010` 写 `0x2A`（开）或 `0x08`（关），不会补做引脚复用。#46 检查的却是 `0x06AF3D60 + 24×port + 13`。UART2 对应 `0x06AF3D9D`，仅值为 1 才检查寄存器 `+0x18` bit4 并可能返回 −12。原镜像和两份快照中该字节均为 0。[推] 不应以 DCB 读回或是否返回 −12 代替握手实测。

**[核]** `ql_uart_open` 分配 4 KiB 环。写入量表示已入环的字节数，读取时空环返回 0。
`ql_uart_close` 不释放其它端口。UART0 调试日志与 `printf` 共用 `0xD4017000` [核]。

**回调契约（IDA/raw 复核）**：
- 旧 `ql_uart_register_cb` 的精确回调是 `void cb(u32 port, u32 *readable_len)`，不是无参，也不是
  `(ind_type, port, size)`；R0=port，R1 指向 RX 任务栈上的 `u32 readable_len`，返回后不得保留该指针 [核]。
- 回调运行于 **`QlUARTRx` ThreadX 任务**，不是硬 ISR。底层先把字节写入 RX 环，`readable_len != 0`
  且已注册回调时投递 type=1/port/len 消息，任务再分发；`_ex` 才是另一 ABI：`(port, len按值, ctx)` [核]。
- port1/2/3 共用事件生产者、RX 任务和消息语义。HAL 的 RX 回调只递增计数、取出端口对应的
  `WakerSlot` 等待者，退出临界区后再唤醒。执行器先调用 `ql_uart_read`，遇到空环时注册等待者并
  立即重读，覆盖首次读取与注册之间到达的数据。接收 future 在 Drop 时清空槽位 [核]。
- **[核]** TX 任务在硬件等待后重读回调地址。**[未]** 未证实该窗口与关闭或重开互斥。HAL 暂不注册
  `ql_uart_register_tx_cb`，非空写只在返回 0 时用 Timer 等待重试，`-8` 等错误直接上报。

### 3.3 SPI

**app 层**（`machine.SPI`，类型 `0x73D1E0C`；构造 `0x735D0C0`）[核]：
- 形态 `SPI(spi, mode, clk, [group])`；常量 `SPI0=0, SPI1=1`（无 SPI2 常量）。构造校验 `spi 0..3`、`mode 0..3`、
  `clk 0..6`；`spi>3` → `port must be (0~3)`，`mode>3` → `mode must be (0~3)`，`clk>6` → `clk must be (0~6)`；
  init 失败 → `spi init fail`。`group` 仅存对象、未传 OSLO [核]。
- 方法：`write(data,len)`→`ql_spi_write`；`read(buf,len)`→`ql_spi_read`；
  `write_read(r_data,data,len)`→ 分配临时缓冲 → `ql_spi_write_read(port,rxbuf,txbuf,len)`；
  `close()` 只查表（OSLO 无 close 导出）[核]。
- 端口映射表 `0x73E7F74`：`{0→0, 1→2, 2→1}`（app SPI0→ql0、SPI1→ql2、SPI2→ql1）[核：字节 dump]。
- 时钟：app `clk 0..6` → `ql_spi_init` 的 `clk+7`（7..13）→ **812.5 k / 1.625 M / 3.25 M / 6.5 M / 13 M / 26 M / 52 M** [核/推]。

**OSLO `ql_spi_*`（p4，4 项）**[核]：

| 名称 | 入口（Thumb） | 签名 | 返回/语义 |
|---|---|---|---|
| `ql_spi_init` | `0x06AD9E75` | `int ql_spi_init(u32 port, u32 mode, u32 clk)` | 0；-1（port≥3 或 mode≥4 或 clk≥14）；port0→SSP0、port1→SSP2、port2→SSP1 |
| `ql_spi_write` | `0x06AD9EAD` | `int ql_spi_write(u32 port, const u8 *buf, u32 len)` | 0；-1（port≥3 或 buf==0）；阻塞；默认 DMA（`[0x6BF4145]==1`，1024 B 分块），否则轮询 |
| `ql_spi_read` | `0x06AD9F07` | `int ql_spi_read(u32 port, u8 *buf, u32 len)` | 同上 |
| `ql_spi_write_read` | `0x06AD9F67` | `int ql_spi_write_read(u32 port, u8 *rxbuf, u8 *txbuf, u32 len)` | 0；-1（port≥3 或任一 buf==0）；全双工，阻塞 |

**硬件**：每口一个 SSP 控制器（SSP0 `0xD401B000`、SSP1 `0xD401B800`、SSP2 `0xD401C000`）；pinmux 值
`0x1081/0x9081`（SSP0）或 `0x1082/0x9082`（SSP1/2），`0x908x` 为 CS 脚特殊配置（bit15）；时钟写
`0xD4050008`/`0xD4050044`/`0xD401501C` 等；数据寄存器 `0xD401B010`/状态 `0xD401B014`；默认 DMA 路径
`sub_6ADB75E/0x6ADB9BC/0x6ADBB9E`，轮询路径 `0x6ADC2B8/0x6ADC336/0x6ADC3C0/0x6ADC0D6` [核]。
**非 bit-bang**：硬件 SSP + DMA [核]。
**DMA 对齐/Cache（IDA/raw 复核）**：`ql_spi_write_read` 确为 4 参 `(port,out_rx,in_tx,len)`，前 4 参在 R0-R3；
公开 API 没有栈传参。`mode/clk` 是索引，不是 Hz 值。SSP0 先把用户 TX 复制到内部 `0x079D0000`，再从
`0x079D0410` 复制到用户 RX；内部缓冲在 MPU Normal Non-cacheable Shareable 区，复制例程处理非 4B 对齐，
所以调用方不需要额外 cache 操作或 32B 对齐；但用户缓冲必须在整个阻塞调用期间有效 [核]。
**复位诊断**：`SPI0_BLK` 为绕过 worker 的同步对照，`SPI0` 保留异步路径；两者都打印 init/xfer/done 并延时
20 ms 输出，以便区分 OSLO FFI 与 worker 路径问题 [核]。

[核] [HAL](hal_api.md) 的 `SpiBus<u8>` 独占四根引脚，CS 由 SSP 控制。同步 `transfer` / `transfer_in_place` 以 32 B 分片，异步 worker 每片最多 256 B。长度不等时先全双工，再补读或补写。阻塞调用或 worker 正常完成后无需额外排空。取消异步等待后可用 `flush().await` 等待后台调用结束再重配引脚。

<a id="soft-cs"></a>

**SPI0 软件片选接线**

[核] HAL 已提供 [`spi::ExclusiveDevice`](../../crates/ec200a-hal/src/spi/device.rs)，叠加 `embassy` 可用异步 `SpiDevice<u8>`。OSLO 初始化仍占用整组四脚，未核到硬件 CS 禁用入口。既有 38 ↔ 39 环回只证明数据路径和取消后排空。

| 模组脚 | [推] 接独立软件片选从机时的连线 |
|---|---|
| **37 / GPIO11 / 硬件 CS** | **必须 NC**。保留令牌给总线，绝不与软件 CS 并联、连接其他有效从机或再次配置为 GPIO |
| 40 / GPIO10 / CLK | 接目标 SCK |
| 38 / GPIO12 / MOSI、39 / GPIO13 / MISO | 分别接目标 SDI、SDO。先拆掉 38 ↔ 39 环回线 |
| 另选独立空闲 GPIO | 接目标低有效 CS，匹配 1.8 V 域并外部上拉。按板型核对启动状态、默认复用及其他占用。初始化前确保未选中 |

[核] 软件 CS 在多段操作期间持续选中。异步取消后先释放片选，残余时钟可能继续输出，下一笔选通前排空。HAL 延时按 5 ms tick 取整。[未] 分片间硬件 CS、软件 CS 的物理连续性和 SCK 停顿仍需逻辑分析仪实测。检查跨 32/256/1024 B 的整笔事务和取消时序，确认目标允许提前释放且不会误锁存截断命令。

### 3.4 I2C

**app 层**（`machine.I2C`，类型 `0x73D1F20`；构造 `0x735D2A4`）[核]：
- 形态 `I2C(bus, mode, [group])`；常量 `I2C0=0, I2C2=2, I2C3=3`、`STANDARD_MODE=0, FAST_MODE=1`；
  **没有 `I2C1` 常量**；`bus>3` → `bus id must be (0~3)`；`bus 2/3` 过构造但 `0x738E570/0x738E53C` 判
  `bus>1 → -1` → `i2c init fail`；`bus=1` 只能用字面量。表 `0x73E7310 = {0→0, 1→1}` [核]。
- 方法：`write`/`read` → `ql_i2c_write_ext`/`ql_i2c_read_ext_delay`；`close()` 只查表；`group` 未传 OSLO [核]。
- 参数：`slaveaddress` 7-bit；`addr` 长度 ≤2；`delay` 为 ms 级轮询 [核]。

**OSLO `ql_i2c_*`（p4，5 项）**[核]：

| 名称 | 入口（Thumb） | 签名 | 返回/语义 |
|---|---|---|---|
| `ql_i2c_init` | `0x06AD953B` | `int ql_i2c_init(u32 port, u32 mode)` | **仅 port 0/1**（其它 -1）；base=`*(4*port+0x6BF4134)`：0→`0xD4011000`、1→`0xD4010800`（2→`0xD403E000`、3→`0xD4037000` 不可用）；pinmux port0→pad49/50、port1→pad10/11；轮询复位（`base+16` bit28，≤10000 次） |
| `ql_i2c_write` | `0x06AD9623` | `void ql_i2c_write(u32 port, u32 slave)` | 旧式（只写地址）；app 未用 |
| `ql_i2c_read` | `0x06AD96F3` | `void ql_i2c_read(...)` | 旧式；app 未用 |
| `ql_i2c_write_ext` | `0x06AD999D` | `int ql_i2c_write_ext(u32 port, u32 slave, const u8 *cmd, u32 cmdlen, const u8 *data, u32 datalen)` | 0 成功；失败返回 `[0x6BF4120]`（`0xFFFFFECC`=-308）；写 cmd→`2*slave` 写数据 |
| `ql_i2c_read_ext_delay` | `0x06AD9A71` | `int ql_i2c_read_ext_delay(u32 port, u32 slave, const u8 *cmd, u32 cmdlen, u8 *rbuf, u32 rdlen, u32 delay_ms)` | 0 成功；失败返回 `[0x6BF4120]`；写 cmd→`2*slave+1` 读请求→读 rdlen；非零 delay 以 5 ms 向上取整调用 `ql_rtos_task_sleep_ms`，HAL 传 0 |

**ABI / 空指针 / NACK（IDA/raw 复核）**：前 4 参在 R0-R3，`write_ext` 第 6 参在调用者 `[SP+4]`，
`read_ext_delay` 第 6/7 参在 `[SP+4]/[SP+8]`；slave 是未左移的 7-bit 地址 [核]。
`cmd==NULL` 或 `cmdlen==0` 在读函数中跳过 cmd，不解引用；`rdlen==0` 不读 rbuf，但仍发读地址。
**`ql_i2c_write_ext` 的空写必须避免**：有效 cmd 长度+datalen==0 时在 `0x06AD99EE` 计算 `0-1=0xFFFFFFFF` 并继续访问
data；HAL 对空 write 返回 `-22`，不进入 OSLO。`rbuf==NULL && rdlen>0` 会在成功后写 NULL，禁止调用 [核]。
状态等待函数发现总线错误或超时后重新初始化并返回错误；没有 NACK 专用 assert/reset，无上拉/NACK
不能直接断言会复位 [核]。`I2C_BLK` 为同步对照，`I2C` 为异步 worker 对照；两者 init/read/done 分步输出，
扫描每 16 个地址打印进度，单地址异步超时 20 ms [核]。

[核] `ql_i2c_read_ext_delay` 在命令阶段依次使用 ICR `9` 和 `8`，发读地址时再用 `9`，最后一个接收字节使用 `0x0E`。`write_read` 通过单次调用完成写命令与重复 START 读，避免在中间插入 STOP。读长度为 0 会跳过最后的 STOP 请求。同步与异步入口都拒绝空阶段和大于 `0x7F` 的地址，`transaction` 对合法地址的空操作列表直接成功。连续同向段合并，分散缓冲与异步 worker 各限制到每方向 256 B。读后再写的请求在发起总线操作前返回 `-95`。`-308` 映射为 `i2c::ErrorKind::Bus`，无法据此细分 NACK、超时或仲裁丢失。

**无 deinit/close 导出**；I2C 为轮询 TWSI（`sub_6AD95AE` <0 即失败）[核]。
**上拉**：手册 Table 15：`I2C_SCL 41`/`I2C_SDA 42` 为 **OD**，“需外部 1.8 V 上拉”；图 23 参考设计为
**4.7 kΩ ×2 到 1.8 V**。固件 `ql_i2c_init` 只配 pinmux/时钟/TWSI，不配上拉 → **必须外部上拉**
（4.7 kΩ 按手册；2.2 kΩ–4.7 kΩ 均可 [推]），**不要拉到 3.3 V** [核/推]。

---

### 3.5 init 入口、FFI 绑定与执行上下文（崩溃复核）

以下结论来自 `tools/scratch/spi_init_entry_ida.md`、`i2c_init_entry_ida.md` 与
`context_ffi_audit.md` 的原始指令/最终 ELF 对照，等级为 **[核]**：

* `ql_spi_init`（`0x06AD9E75`，body `0x06AD9E74`）合法范围为 `port=0..2`、`mode=0..3`、
  `clk=0..13`；`port=0` 在 `0x06ADC5DA` 映射 SSP0 `0xD401B000`，当前 demo 传 `(0,0,7)` 合法。
  首次初始化只有 OSA flag/semaphore 创建失败才进入 `quec_spi.c:1569/1570` 断言；默认是打印、
  关 IRQ/FIQ、在 `[0x06B30660]=1` 时自旋，**不是直接 reset**。IRQ21 注册冲突的返回值被 init 忽略。
* `ql_i2c_init`（`0x06AD953B`，body `0x06AD953A`）只让 `port=0/1` 继续初始化；port0 base=
  `0xD4011000`、aux=`0xD401502C`，pad49/50 写 1 到 `0xD401E1A0/0xD401E1A4`。
  `mode=0` 符合公开标准模式。库存合法路径没有空句柄或 ASSERT/系统复位分支；I2C bus reset
  等待超时只返回错误，ql init 忽略该错误并返回 0。
* 原版 app 的两个 init 序列都直接经 resolver 进入上述入口，MFPR/pinmux、时钟和外设配置由
  OSLO 自己完成，**没有前置 `ql_pin_set_func` 或独立电源域 API**。归档未找到 `ql_spi_demo.c` 或
  `ql_i2c_demo.c`，因此不编造官方 demo 对照。
* `periph_demo` 的 `ql_spi_init`/`ql_spi_write_read`/`ql_i2c_init`/`ql_i2c_read_ext_delay`
  stub 均通过 `movw/movt r12` + `bx r12` 跳到 `0x06AD....|1` Thumb 入口。`blx` 调用点与 CSV、
  p5 `{hash,fn}` 表和 p4 序言逐项一致。APP 地址随链接布局变化，反查时使用同一构建的 ELF。
* `SPI0_BLK`/`I2C_BLK` 由 `rust_main`（16 KiB 栈）上的 Embassy `command_task` 同步执行。
  `SPI0`/`I2C` 异步传输由 `periph_async`（12 KiB 栈）执行。两条路径的外设 FFI 均在临界区外。
* `main.rs` 的 `log_ffi` 在 init/xfer/read 前打印 app stub `fn` 和当前 `SP`，并延时 20 ms；
  async transfer 前的 SP 是 executor 的 SP，不是 worker SP。诊断时先比较 `[spi] 1:init` /
  `[i2c] 1:init` 是否打印，区分 init 与 transfer 阶段。`I2C_BLK` 无参数默认只读 `0x08`，
  避免 112 地址同步扫描独占 executor 触发看门狗；完整扫描保留在异步 `I2C` 中。

### 3.6 xfer/read 调用图、原版实参与 fatal 抓现场

* **公共被调交集为空**：展开 `ql_spi_write_read`（`0x06AD9F66`）与
  `ql_i2c_read_ext_delay`（`0x06AD9A70`）后，SPI DMA/polling helper 与 I2C helper 没有共同的
  ASSERT、PM-clock、DMA-cache、OSA flag/semaphore 或全局句柄函数（剔除 init 已调用项仍如此）。
  SPI-only 候选是 `0x0680AE54([0x06BF463C],-1)` acquire 非零 → `quec_spi.c:380`，release 非零
  → line517，最终到 `0x0680958C`；I2C wait 则是忙等/log→重新 init→返回错误，无 assert。
  证据：`tools/scratch/xfer_callgraph_intersection.md` 与 raw 复核 `xfer_raw_recheck.md` [核]。
  raw 还确认 I2C delay 的真实调用是 `0x06AD9B1E → 0x06A53EA6`（旧 IDB 的
  `0x06AD9AE6 → 0x0683D1BC` 不成立）；`[0x06BF4145]=1`，SPI0 默认走 DMA
  `0x06ADBEAE → 0x06ADB75E`，不是 polling。SPI DMA 的 semaphore/ASSERT 与 I2C wait 仍无交集。
* **原版 app 实参**：SPI 链 `0x0735D1A8→0x073922E0→0x0739232E→0x06AD9F66`，临时 RX
  由 `0x0739231A` 调 calloc，成功后回拷用户 RX；OSLO 收 `(ql port,临时RX,用户TX,len)`。
  当前 Rust 等长 `(0,rx,tx,16)` 的可写缓冲与 ABI 等价，不能因未 calloc 推断非法。
  I2C 原版 `0x0735D384` 直传 cmd/rbuf，cmdlen 取对象长度且 `<=2`，经 `0x0738E5FC` 到
  `0x06AD9A70`；Rust 的 `(cmd=NULL,cmdlen=0,rbuf,1,0)` 与原版零 cmdlen 在 OSLO 内同样跳过命令阶段。
  init 与 xfer 之间没有额外 sleep/PM/pinmux 调用。证据：`tools/scratch/app_xfer_callchains.md` [核]。
* `log_spi_args` / `log_i2c_args` 打印原始 init rc 和实参（含缓冲地址、len、delay）。异步传输使用
  静态 `JOB` 中的 TX/cmd 和 RX/rbuf，取消等待也不会让 worker 访问已失效的调用者缓冲区。
* **异步完成时的任务切换**。`e19adff` 真机 SPI0 / I2C 均记录 `utilities.c:2167` 的
  `Task switch out, But INT disable`。对应 ELF 中 `R6=0x0733A8CC` 为 Embassy waker 的 `VTABLE`，
  `R7=0x0733ACE0` 为 `command_task::POOL`，`R8=3` 为 `DONE`，`R9` 是传输长度（16 / 1）。
  两次 FFI 均已返回。`periph_async` 发布 `DONE` 后在该版 `worker.rs:153` 调用 `DONE_WAKER.wake()`。
  `AtomicWaker` 在 `0x07339460` 屏蔽 IRQ，`0x07339484` 间接调用 `wake_by_ref`，直到 `0x073394A4`
  才恢复 CPSR。期间 `__pender` 释放信号量，可立即切换到优先级更高的 `rust_main`
  （100 高于 101）。详见 [启动与异常 ABI](../abi/boot_abi.md)。
* **唤醒约束**。完成通知和空闲通知都用 `WakerSlot`。临界区内只取出或替换 `Option<Waker>`，
  克隆、释放和唤醒均在临界区外执行。worker 等待信号量、传输和拷贝数据时也不持有临界区。
  共享 worker 只有一个传输槽和一个排队等待者槽。更多并发提交者需要在应用层串行化。
  [核] `5637228` 已通过真机复测，SPI0 16 B 环回成功，I2C 返回 `rc=-308`，无复位且心跳持续。该读数仅验证错误返回路径。
* **fatal 输出通道**　[核] `0x0683DADA` 在 `[0x06B21780]=0xDEAFBEED` 时经 `0x0683A09C` 选基址表第 0 项，
  其余情况直接调用 `0x0683DA2E`。两路都可能写 UART0 `0xD4017000`（TX 脚 12）并无界等待。
  详见[日志路由与异常出口](../abi/uart_debug_abi.md)。`EE@Exception` 只打印 PC/LR/SP/R0-R2，不打印 DFSR/DFAR。
* **异常帧**：统一帧 `0x06C05124`：R0=`+0x00`、R1..SP=`+0x04..+0x34`、LR=`+0x38`、
  PC=`+0x3C`（绝对 `0x06C05160`）、CPSR=`+0x40`、DFSR=`+0x44`（`0x06C05168`）、
  DFAR=`+0x48`（`0x06C0516C`）。最直接抓法是在 `0x0676E490`（fatal 格式化/复位前）halt
  并读这些地址；UART0 只能拿到格式串中的六个值 [核]。
* 增强异常记录区 `0x079A6020`（magic `0x57E2`，记录体 764 B）可在普通 fatal 路径写入，
  但启动 phase2 会校验、回放到 `EEhandlerV3_Log.bin`/ACAT（默认容量为 0 时不生成文件）后清区；
  统一帧和 `0x07C7F034` 复位标记也不能依赖 pure_app 下次启动读取（BSS 清零/启动清零）。
  证据见 `tools/scratch/crash_output_channel.md` [核]。
* **软件 ASSERT** 不刷新 `0x06C05124` 硬件帧。`periph_demo` 在 `0x0680958C` 入口捕获寄存器、
  栈顶和断言参数，写到独立保留区 `0x07C7F200`。即使增强路径跳过普通日志格式化，热复位后
  也可在 [USB port 3](../abi/usb_port3.md) 发送 `CRASH` 回放。

### 3.7 ADC、日历和软件看门狗

三项均通过 `Peripherals::take()` 发放所有权令牌，在普通任务且 IRQ 开启时调用。上电不会自动初始化 ADC、设置时间或开启看门狗。表中为 BETA0905 的 Thumb 导出指针和可见参数布局。

| 导出 | 指针 | [核] 实参与结果 |
|---|---|---|
| `ql_adc_init`、`ql_adc_deinit` | `0x06AD9D21`、`0x06AD9D3B` | 无参。单例字节 `0x06BF4144`，首次开和成对关返回 0，重复开关返回 −1 |
| `ql_adc_read` | `0x06AD9DCB` | R0 通道 0/1，R1 非空 `u16*`，读成功 **1**，失败 **0** |
| `ql_rtc_get_time`、`ql_rtc_set_time` | `0x06AB6775`、`0x06AB6787` | R0 指向 7 个 32 位字。非空返回 0，空指针 −1。按秒、分、时、日、月、年、星期排列 |
| `ql_machine_wdt_init` | `0x06ADA2F7` | R0 指向 `[0, 重装秒数, 首轮秒数]` 三个 i32。空指针会直接返回 0，整数 1 会误作指针。创建互斥量或任务失败返回非零 |
| `ql_machine_wdt_feed`、`ql_machine_wdt_stop` | `0x06ADA365`、`0x06ADA391` | 无参。feed 返回解锁状态。stop 置运行标志为 0 并返回 0，只代表已发出停止请求 |

**ADC**　[核] 原版 APP `0x0738E1E4` 按 `0x073E7010` 的 0→0、1→1 映射读数，检查返回值为 1，再读取半字。
OSLO `0x06AD9DE0..0x06AD9E2C` 使用 PMIC 通道 76/78，按整数 `((raw × 1300) >> 12) × 139 / 39` 缩放至 mV。HAL 通过 `Adc::new(p.adc.reborrow())` 独占，`read_mv(Channel::Adc0)` 或 `Adc1` 读值，成功初始化后的 Drop 才注销。
[核] 硬件手册 V1.2-1 第 4.9 节及表 21/22 给出 **ADC0 脚 45、ADC1 脚 44**。两路专用模拟脚范围均为 0 V 至 VBAT_BB。VBAT 未供电时禁止外部输入电压，分压电阻不超过 100 kΩ。[未] 绝对精度和板外分压需实测。

**RTC**　[核] `0x06AB66FE` 读取标准时间结构，月加 1，年加 1900 后取模 10000。星期表 `0x06BDF3D4` 从星期日到星期六，编号 0…6。`0x06AB673E` 仅用前六字段，`0x065D0A70` 调 `0x0684C35E` 自算星期，后续涉及 `PMIC_RTC_SETTING.nvm`。OSLO 上层返回 0 不能证明写入已持久化。
[核] `0x067BBDF4` 将月、年转换为标准偏移，`0x06938E36` 检查年份，`0x06938E54` 按四年周期处理闰日。HAL 限定 1970…2099，校验每月实际日数及 24 小时时间，避免跨入 2100 年的世纪例外。2010 年及以前，写路径的星期辅助函数直接返回 0。`Rtc::read` 原样返回日历和星期，不做时区变换。[未] 后续网络校时和掉电保持需单独核实。

**软件 WDT**　[核] 原版 APP `0x0738F36C` 用三个字构造参数并把指针传入。`0x06ADA2FE` 在创建任务前就写入运行标志。OSLO 任务 `0x06ADA294` 在锁内逐秒检查倒计时并递减，超时经 `0x06ADA2E4` 复位。`0x06ADA37E` 喂狗可无限等待锁。`0x06ADA2C6` 先标记可初始化，再删除旧互斥量和旧任务。`0x06ADA35C` 即使任务创建失败也会清除可初始化标志。
[推] 由于无导出接口等待完全退出，HAL 每次启动仅允许一次有效的初始化尝试。创建失败也请求停止，禁止重试及喂狗。成功后仅通过活跃句柄喂狗，显式 `stop` 消耗句柄，未显式停止时由 Drop 兜底。此任务依赖 OSLO 调度，硬件看门狗仍由底座管理。

## 4. 冲突与禁区（RMII / UART0 / boot strap / 保留脚）

### 4.1 按功能分组的模块脚

| 功能 | 物理脚 | 备注 |
|---|---|---|
| RMII 11 线 | 73–78、81、119–122 | [核] 73 RXD1、74 CRS_DV、75 REF_CLK 输入、76 RXD0、77 TXD0、78 TXD1、81 TX_EN、119 RST_N、120 INT、121 MDIO、122 MDC。119 固定 1.8 V，其他引脚电平见[接线与电压核对](../abi/eth_pm_abi.md#rmii-pins) |
| EMAC 额外改写 | **62** | [核] 芯片 GPIO23 / QPY GPIO43 / EVB `MAIN_RI`，详见 §4.3。[推] 用有线网时保留，不分配给业务 GPIO 或串口辅助信号 |
| RGMII 额外 | 79、80、82–84 | [核] 仅用 RMII 时全部悬空。EC200A-EL 为 RESERVED |
| UART0（调试） | 11 (RX)、12 (TX) | `0xD4017000`；`printf` 输出；勿作它用 |
| UART1 | 63 (TX)、66 (RX) | 与 GPIO44/45 共用；UART 页：GNSS 型号的 UART1 改用 26/27；Pin 页：63/66 在 GNSS 型号作 GNSS_TXD/RXD；`EC200ACN_LA` 不支持 GPIO44；EC200A-CNHA 不在例外名单 → 63/66 可用 [核：网页] |
| UART2（主/AT） | 67 (TX)、68 (RX)、64 (CTS)、65 (RTS)、66 (DTR) | [核] 主串口兼作 AT。[HAL 流控](hal_api.md#pin-ownership)占用 67/68、65 输入和 64 输出。66 与 UART1 RX 同脚（二选一） |
| SPI0 | 37 (CS)、38 (MOSI/DOUT)、39 (MISO/DIN)、40 (CLK) | 与 GPIO11/10/12/13 共用；手册默认开放的一路 |
| SPI1 | 26 (CS)、27 (CLK)、25 (MOSI)、24 (MISO) | [核] 与 GPIO2/1/4/3、PCM_SYNC/CLK/DOUT/DIN 共用。[`PcmPins::reserve`](hal_api.md#pin-ownership) 可排除并发占用，不切换 MFPR |
| I2C0 | 41 (SCL)、42 (SDA) | OD；需外部 1.8 V 上拉；42 与 GPIO35 共用 |
| USB | 69 (DP)、70 (DM)、71 (VBUS) | — |
| (U)SIM | 10 (GND)、13 (DET)、14 (VDD)、15 (DATA)、16 (CLK)、17 (RST) | — |
| SD | 23 (DET)、28–34 (DATA3..0/CLK/CMD/VDD) | — |
| 开关机/复位 | 20 (RESET_N)、21 (PWRKEY) | 1.8 V；RESET_N 开机后低有效 |
| 状态/指示 | 6 (NET_STATUS)、61 (STATUS)、5 (NET_MODE) | 5 被 LED 任务默认驱动；6 与 GPIO46 共用 |
| 音频 | 123 (SPK_N)、124 (SPK_P)、125 (MIC_P)、126 (MIC_N)、140 (MICBIAS) | — |
| WLAN/BT | 118 (SLP_CLK)、127 (PWR_EN)、129–134 (SDIO2)、135 (WAKE)、136 (EN) | 135/136 与 GPIO6/7 共用；127 与 GPIO22 共用 |
| ADC | 44 (ADC1)、45 (ADC0) | 43 按手册保留悬空 |
| 天线/射频 | 35 (ANT_DRX/BT/WIFI_SCAN)、49 (ANT_MAIN) | 47 按手册保留悬空 |
| GRFC | 143 (GRFC2)、144 (GRFC1) | 天线调谐；本机无 I2C1 |
| 保留（悬空） | 18、43、47、55、113–114、116–117、128、137–138、141–142 | 手册 RESERVED；43/47 在 EVB 被当 ADC2/ANT_GNSS |
| 电源/地 | VBAT_RF 57/58、VBAT_BB 59/60、VDD_EXT 7、GND 8/9/19/22/36/46/48/50–54/56/72/85–112 | VDD_EXT=1.8 V 输出（可作外部上拉源，建议留测试点） |

### 4.2 Boot strap / 上电约束

- **`USB_BOOT`（脚 115，VDD_EXT 1.8 V 域）**：开机前上拉到高 → 强制进入紧急下载模式（`USB_BOOT` 接口）；
  正常开机成功前**禁止上拉**到高电平 [核：手册 Table 12/§4.2 注]。
- **`RGMII/RMII_RST_N`（脚 119，1.8 V 域）**：开机成功前**禁止上拉**到高电平 [核，手册 §4.11 表 24、备注 2]。
  [核] EMAC 用芯片 GPIO20（QPY `GPIO36`）输出低有效复位，延时为 CPU 忙等。[推] 隔离 PHY 侧上拉，避免开机前反灌。[未] 脉宽须按[复位时序](../abi/eth_pm_abi.md#34-时钟复位和链路中断)实测。
- **`RESET_N`（脚 20）**、**`PWRKEY`（脚 21）**：开机控制脚，勿作 GPIO 环回 [核：手册]。
- OBM 另读 `0xD428287C` bit15（`0x8000`）作 strap/按键位（`0xD4282000+0x87C`）；该寄存器对应的物理脚
  归档未定位 → [未]。除 USB_BOOT/RST_N 外，未发现其它明确 boot strap 脚 [未]。

### 4.3 互斥与 EVB 注意

- PCM 脚（24–27 = GPIO1–4）不能同时作 SPI1/UART 复用脚；63/66（GPIO44/45）不能同时作 UART1 与
  MAIN_DCD/DTR；42（GPIO35）不能同时作 GPIO 与 I2C_SDA；119（GPIO36）不能同时作 GPIO 与 RMII_RST_N；
  6（GPIO46）不能同时作 GPIO 与 NET_STATUS；23（GPIO47）不能同时作 GPIO 与 SD_DET [核/推]。
- **EVB 是 `EC200UA_C4-P01`（EC200U(A) 板）**：脚 1–4 的网络名是 `WAKEUP_IN/AP_READY/SLEEP_IND/W_DISABLE#`，
  脚 5 `NET_MODE`、62/63 `MAIN_RI/MAIN_DCD`、139 `BT_EN`；40-pin 排针的 `*_3V3` 网络经电平转换，
  **不是 1.8 V 域**。1 kΩ 环回请从**模块脚/测试点飞线**，并确认这些网络没有外部驱动 [核：EVB 原理图 + 调研]。
- [核] **脚 62 有两条改写路径**。除 UART 辅助配置外，`emac_init` 调 `0x06856202`，在 `0x0685622E` 写 `0xD401E0DC + 4 × 23 = 0xD401E138`，值为 `0x1040`。即使原理图只接 11 根 RMII 线，仍须计入此项。[未] 额外写入的具体电路用途。
- [核] EMAC 初始化写 pad 0–7、12–18、23，复位另写 pad 20。SPI2（ql port 1，pad 4–7）与之重叠。SPI0（pad 33–36）、SPI1（pad 25–28）、UART1（pad 53/54）、UART2 TX/RX（pad 51/52）、I²C0（pad 49/50）无直接冲突。规划的 GPIO28/29（脚 1/2）、GPIO9/30（脚 3/4）与 ADC0/1（脚 45/44）也不重叠。详见[EMAC 初始化与 MFPR 表](../abi/eth_pm_abi.md#31-初始化与-mfpr-写入)。
- [核] **RMII 装板前**核对[启动条件](../abi/eth_pm_abi.md#emac-boot)和[两级探测](../abi/eth_pm_abi.md#phy-id)。`InitTask` 读 `quec_sgmii_config_params.bin`，enable 非零才尝试初始化。#430 在判空前访问 PHY，禁止试调探测。PHYAD 固定 0，首级只放行 `0x00000128` 或 `(id & 0xFF0) == 0x20`，稳定的 `0x118/0x11A` 会超时。EMAC 与 MDIO 命令地址分别是 `0xD4281800`、`0xD42819A0`。
- [核] **供电与复位**见[电源与时序](../abi/eth_pm_abi.md#rmii-power)。`0x11/0x12` 是 PMIC LDO4 寄存器号。脚 119 为 1.8 V，延时 `0x068561EC` 为 CPU 忙等。[未] 数据域实际电平和复位脉宽须在目标板测量。

---

## 5. 1.8 V 环回自测推荐接线

> 全部信号 1.8 V 域（VDD_EXT）；测试板与模块**共地**；串联 1 kΩ 仅作限流/防冲突，不是分压；
> **不要把任何脚拉到 3.3 V/5 V**；先断电接线、核对网络无外部驱动后再上电。1 kΩ 环回只验证“输出→输入”
> 与控制器路径，不验证外部器件电平兼容。

### 5.1 GPIO 读写 + ExtInt（2 个完全无冲突脚）

**首选**：`Pin.GPIO28`（物理脚 **1**，芯片 GPIO 117，输出）→ **1 kΩ** → `Pin.GPIO29`（物理脚 **2**，
芯片 GPIO 120，输入 + ExtInt）。

```
Pin 1 (GPIO28, chip117, OUT) ──[1 kΩ]── Pin 2 (GPIO29, chip120, IN + ExtInt)
GND ─────────────────────────────────── GND（测试板共地）
```

- 依据：脚 1/2 是手册 Table 6 “GPIO 引脚”分类的 8 个专用 GPIO（硬件 GPIO1/2，VDD_EXT 1.8 V 域），
  不在 RMII/UART/SPI/I2C/SIM/SD/USB/WLAN/音频/保留/strap 清单；官方 Pin 页 `GPIO28→脚1`、`GPIO29→脚2`；
  `app` 表 `28→117`、`29→120` 且 OSLO 均有效 [核]。
- 用法：`Pin(GPIO28, Pin.OUT)` 输出 0/1；`Pin(GPIO29, Pin.IN, Pin.PULL_DISABLE)` 读回；`ExtInt(GPIO29,
  ExtInt.IRQ_RISING_FALLING, ExtInt.PULL_DISABLE, cb)` 测中断；`read_count(1)` 看上升/下降计数。
  app `ExtInt` 对 GPIO29（非 GPIO27）走 `ql_eint_enable_wakeup` + `gpio_wu_irq` 路径，仍可用；直接 FFI 可用
  `ql_eint_register(120, 3, 0, cb1, cb2)` [核/推]。
- 注意：EVB（EC200U 板）上脚 1/2 网络为 `WAKEUP_IN/AP_READY`，且可能接电平转换/排针；若用 EVB 请从模块脚
  或测试点飞线，并确认无外部驱动；自制 RTU 板按纯 GPIO 留空即可。脚 1/2 的 `WAKEUP_IN/AP_READY` 功能本方案
  不使用（不用主机唤醒/AP_READY 握手）[核/推]。
- **备选 1**：`GPIO9`（脚 3，芯片 119）→ `GPIO30`（脚 4，芯片 118）（EVB 上 `SLEEP_IND/W_DISABLE#`）。
- **备选 2**：`GPIO30`（脚 4）→ `GPIO5`（脚 5，芯片 123；注意 LED 任务默认驱动，`Pin(GPIO5)` 初始化才放手）。
- **避开脚 62**。`GPIO43`（芯片 23）有[串口辅助配置](power_and_onchip_periph.md)，EMAC 也会改写其 MFPR（§4.3）。脚 139 另核 EVB 的 BT_EN。
- **不推荐**：`GPIO1/脚27`（PCM_CLK/SPI1/UART 复用）、`GPIO44/45`（脚63/66 = UART1/GNSS）、`GPIO34`（无物理脚）。

### 5.2 UART 环回（非 UART0）

**首选 UART1**：`TX = Pin 63`，`RX = Pin 66`（`ql_uart` port 1；`machine.UART(UART.UART1,115200,8,0,1,0)`）。

```
Pin 63 (UART1 TX) ──[1 kΩ]── Pin 66 (UART1 RX)
GND ───────────────────────── GND
```

- 方向：模块 TX 脚 63 → 1 kΩ → 模块 RX 脚 66；1.8 V 域；`flowctl=0`（UART1 无 RTS/CTS）。
- 理由：UART0（脚 11/12）是调试/`printf` 口，打开后仍可能有异常输出，不可环回；
  UART2（脚 67/68）是主 UART/AT 交互口（手册“用于数据传输和 AT 命令通信”，网页注“UART2 初始化后交互口
  无法使用”），环回数据可能被 OSLO AT 当命令解析 → **不推荐**；UART1 是 “BT PORT”/第三 UART，
  EC200A-CNHA 不在 UART1 例外/ GNSS 占用名单，首选 [核/推]。
- [核] 本板 UART1 已通过同步和异步环回，见第 5.5 节。[未] OSLO p3 注册了三组 DMA 回调，BT/GNSS 或其他配置下的长期独占性仍需核查。
- 备选 UART2：`TX = Pin 67 → 1 kΩ → RX = Pin 68`（ql port2；流控 RTS65/CTS64 可不用）；风险见上。

### 5.3 硬件 SPI 环回（MOSI/MISO）

**首选 SPI0**（`ql_spi` port 0，SSP0@`0xD401B000`；`machine.SPI(SPI.SPI0, 0, 0, 0)`）：

```
Pin 38 (SPI0 MOSI/DOUT) ──[1 kΩ]── Pin 39 (SPI0 MISO/DIN)
Pin 40 (SPI0 CLK)   Pin 37 (SPI0 CS)   ← 主机自产时钟/片选；不接外部从机时可只留测试点
```

- 接线：**MOSI(38) → 1 kΩ → MISO(39)**；1.8 V 域；共地。模块作主机时 CLK/CS 由模块输出（CS 可不接，
  CLK 悬空即可）；建议 `mode=0`、`clk=0`（812.5 k）或 `1`（1.625 M）[核/推]。
- 自测：`write_read(rx, b"\x55", 1)` 读回应等于发送；或 `write` 后 `read`（SSP 全双工，write 只发不收）。
- 确认**硬件 SPI**：`ql_spi_init` 配 SSP0 pinmux（pad33–36）+ SSP 寄存器 + 时钟；默认 DMA 分块（`[0x6BF4145]=1`），
  否则轮询 `0xD401B010/B014`；不是 bit-bang [核]。
- 备选 SPI1：`MOSI=Pin 25 → 1 kΩ → MISO=Pin 24`（CS 26、CLK 27；ql port2/SSP1）；与 PCM/GPIO1–4 共用，
  PCM 不用时可用 [核]。SPI2（ql port1/pad4–7）本机未引出且与 RMII pad 重叠，不用。

### 5.4 I2C 引脚与上拉

**I2C0**：`SCL = Pin 41`，`SDA = Pin 42`（`ql_i2c` port 0，base `0xD4011000`；
`machine.I2C(I2C.I2C0, I2C.STANDARD_MODE)`）。

```
Pin 41 (I2C_SCL) ──[4.7 kΩ]── VDD_EXT (Pin 7, 1.8 V)
Pin 42 (I2C_SDA) ──[4.7 kΩ]── VDD_EXT (Pin 7, 1.8 V)
```

- **必须外接 1.8 V 上拉**：手册 Table 15 明确 SCL/SDA 为 OD、“需外部 1.8 V 上拉”；图 23 参考值为
  **4.7 kΩ ×2 到 1.8 V**；固件 `ql_i2c_init` 只配 pinmux/时钟/TWSI，不启用内部上拉 [核]。
- 阻值：按手册 4.7 kΩ；短走线/低速可 2.2 kΩ–4.7 kΩ [推]；**不要上拉到 3.3 V**（会超 1.8 V 域）。
- 注意：脚 42 与 `GPIO35` 共用（I2C 与 GPIO 二选一）；I2C1（143/144）本机是 GRFC，不可用；`machine.I2C`
  的 bus 2/3 会 `i2c init fail`。I2C 无环回自测（OD 总线需从机/上拉）；可外接 1.8 V I2C 从机或仅用示波器
  看 SCL/SDA 上拉空闲高电平与起始/停止位 [核/推]。

### 5.5 汇总接线表

| 项目 | 输出/主 | 串联 | 输入/从 | 物理脚 | 底层端口 | 备注 |
|---|---|---|---|---|---|---|
| GPIO / EXTI 与 PWM0 共用一根 | GPIO28 / PWM0（脚 1，chip117，WAKEUP_IN） | 1 kΩ | GPIO29 / EXTI（脚 2，chip120，AP_READY） | **1 → 2** | `gpio28` / `gpio29` | 先 `LOOP GPIO`，再 `LOOP PWM` |
| UART1 | TX（脚 63，GPIO44，chip54，MAIN_DCD） | 1 kΩ | RX（脚 66，GPIO45，chip53，MAIN_DTR） | **63 → 66** | `ql_uart` port1 | `LOOP UART`，115200 8N1，无流控 |
| SPI0 | MOSI/DOUT（脚 38，GPIO12，chip36） | 1 kΩ | MISO/DIN（脚 39，GPIO13，chip35） | **38 → 39** | `ql_spi` port0 | `LOOP SPI`，mode 0，812.5 kHz，CS 37、CLK 40 悬空 |
| I2C | SCL 脚41 / SDA 脚42 | 4.7 kΩ×2 到 1.8 V | — | 41 / 42 | `ql_i2c` port0 | OD；必须外部上拉；勿 3.3 V |

**接线与安全**　前三行是三根环回线，另做 ADC 对照时脚 45（ADC0）接 GND，脚 44（ADC1）接同板脚 7 的 VDD_EXT 网络（标称 1.8 V）。I²C 另测。断电接线，选模组侧 1.8 V 测试点，同一块板已共地。每根环回线建议各串 1 kΩ 限流，电阻不能转换电平。表中数字是 EC200A-CNHA 模组脚号。`EC200UA_C4-P01` 的 40 针排针编号另计，`*_3V3` 在转换器另一侧，禁止直连到这些脚或接入 5 V。先排除电平转换器、DTR/DCD、GNSS、外接主机及 SPI 从机等其他驱动。无法核实测点或隔离板载输出时停在接线前。

**复测顺序**　保持 USB 连接并逐行发送，每行用 CR 或 LF 结束，等当前命令完成。先 `PING`、`STATUS`、`PM`、`RTC`，按接线情况测 `ADC`、`ADC 0`、`ADC 1`。依表执行四条 `LOOP`，每条末尾必须有自己的 `PASS`。距上次 `RTC` 至少 10 秒再查 `RTC`。另行授权投票时执行 `PM VOTE`、`PM`、`PING`，核对已恢复禁睡。仅在明确允许复位时，最后才单独发 `WDT STALL`，看见提示后，在 30 秒内以 `WDT STALL CONFIRM` 作下一条命令。不要先发裸 `WDT`。复位后再查 `PING`、`STATUS`、`PM`。任一步出现拒绝、错误或超时，保存串口时间戳和心跳，停止后续有源测试。详见[时基、投票和复位判据](power_and_onchip_periph.md#73-单独安排的有副作用试验)。

**[核] [环回代码](../../examples/periph_demo/src/loops.rs)与 EVB 实测**　`16c8915` 验证 UART、SPI 和初始 GPIO。修复版 `b8a3e58` 沿用原接线，COM19 自动探测通过后再次收到 PONG，`STATUS` 为 `ticks_5ms=1698 power_on_reason=2 power_down_reason=0`。GPIO 和 PWM 各执行一次。以下耗时用主机发送到收到完整 PASS 的单调钟差。

| 项目 | 实测 | 覆盖范围 |
|---|---|---|
| `LOOP GPIO` | PASS，117.256 ms | 两种驱动电平与输入吻合。稳定低时 40 ms 等待超时，取消后翻转不计数。重新等待时先注册 waker，再分别触发上升和下降，均在 300 ms 内到达且恰增 1。结束释放两脚 |
| `LOOP PWM` | PASS，2,330.838 ms | 静态低和高各稳定 10 ms 后，在 80 ms 内无回调且首尾读值正确。切到 Slow、div 4、period 512、high 256 后依次运行下表两个独立窗口。调用 `stop()` 并释放输入后才打印结果 |
| `LOOP UART` | PASS，49.661 ms | 115200 8N1。同步 0.7/0.6 各限 400 ms，异步两帧合计限 800 ms。`sync-0.7`、`sync-0.6`、`asyn-0.7`、`asyn-0.6` 四个 8 B 帧的收发数据各自逐字节一致。`split()` 后最后一帧写完先释放 TX，再用 RX 读齐，阻塞方式重新打开和关闭成功 |
| `LOOP SPI` | PASS，123.826 ms | 同步与异步均通过读写 8/8、3/8、8/3 的共同前缀及原地交换。帧 `A5 5A FF 00 42 81 18 77`。首轮 Pending、取消后排空和重新传输均通过 |

| PWM0 → GPIO29 | 时长 (#111 tick) | 实际观测 | 判据 |
|---|---:|---|---|
| EXTI 未武装，任务约每 5 ms 读脚 2 | 33089 | 200 个样本，高 99、低 101，最大采样间隔 218 tick | 33 次跃迁，要求 28…36 |
| 双沿 Wakeup EXTI，任务逐次使能 | 33128 | 32 次回调、32 次重武装，不计首次使能 | 28…36 沿，截止时最多差一次重武装 |

[推] 按同板 #111 标定值估算，两个标称 1 秒的窗口分别约 1.009 s 和 1.010 s，最大采样间隔约 6.65 ms。16 Hz 信号半周期约 31 ms，独立窗口的起止相位不同，计数相差 1 次符合预期。

[核] 首版由静态高切入同一方波配置时只有 1 次回调。`#303` 经 `0x06ADA148` 把 `0xD401E0B4` 写为 `0x10C2`（AF2），`0xD401A000/+4/+8` 依次写 `0x43/0x100/0x1FF`。时钟 `0xD401500C` 清 bit2，按 Slow 置 bit4，组时钟 bit0 和 `#301` 的 bit1 置位。以上来自底座指令，未直接读回 MMIO。修复只改变计数方式与诊断，未改 PWM 寄存器参数。独立窗口分别证实脚 2 能读到持续翻转、Wakeup EXTI 能连续报告低频边沿。[未] 两窗不同时采样，不能逐沿配对或测出仪器级频率、占空比、毛刺、双路时钟互扰和 D2 唤醒能力。

[核] SPI 取消用例只轮询真实传输一次，若立即 Ready 会失败。首次 Pending 后故意不再推进该 future，5 ms 超时丢弃，`flush().await` 成功且接收哨兵 `[0xcc; 8]` 未变，再次传输完整匹配，外层 flush 成功。异步总预算 1 s，超时也等 worker 排空。[未] 不能确定 Drop 时 FFI 是否仍在执行，无法证明 DMA 已中止或片选一直有效。OSLO 无 `ql_spi_release`，不能承诺还原先前的 MFPR。同步 UART 预算也无法打断正在执行的 OSLO 调用。

---

### 5.6 `periph_demo` 维护命令验收

[核] `b66f56f` 在用户实机通过 ADC0/1、RTC 读取与 WDT 初始化、喂狗、停止。RTC 显示 `2026-12-26 17:27:04 weekday=6`，该次 NITZ 自动校时已生效。以下为复测清单，建议每行带 CR 或 LF。

| 命令 | 操作与观察 |
|---|---|
| `ADC`、`ADC 0`、`ADC 1` | 每路独立单次和后续 10 次统计。ADC0 脚 45、ADC1 脚 44，输入不超过 VBAT_BB。`ADC 2` 应仅打印用法 |
| `RTC` | 只读日历及星期，再次查询显示前次日期、5 ms tick 差、#111 原始起止值与差值。串口不接受校时 |
| `STATUS`、`PM`、`RNG` | 系统 tick、只读阻睡快照、固定种子软件序列。见[验收步骤](power_and_onchip_periph.md#7-现有-evb-验收) |
| `WDT` | 独立维护试验，需行尾。配置 60 秒余量，立即 feed 并 stop。与监督复位共享每次启动唯一一次有效初始化机会。再次输入应提示 `once per boot`。持续观察心跳超过 60 秒，验证无误复位 |

## 6. 未决项

1. **UART2 背压**　[未] 分别测试首次打开和已开返回 −2 的路径，测量 64/65 电平、收发暂停和恢复、关闭后的 MFPR 状态。
2. **UART1 共用风险**　[核] 当前 EVB 与底座组合已通过环回。[未] BT/GNSS 等后台启用后是否长期占用 UART1。
3. **AT 通道归属**：`[0x6BF467C]` 不是 AT 通道号（静态值 `0x06B02EE6` → 字符串 `AT+QXGMIICFG="enable",0\r\n`；
   `sub_6AB14A6(const char *cmd,…)` 首参是命令串）；OSLO AT 引擎→`ql_uart` 的调用点未闭合；
   主 UART（UART2，67/68）为 AT/交互口目前是 [推]（手册用途 + 网页注 + 端口角色）。
4. **物理脚确认**：固件无“芯片 GPIO→模块脚”表；`GPIO34`（芯片16）无官方物理脚；`0xD428287C` strap 物理脚未定位；
   UART0 pad29/30→脚11/12 为 [推]（不在 QuecPython GPIO 表）；I2C1 pad10/11→脚映射 [未]；SPI2 模块脚 [未]。
5. **EC200A/UC200A vs V1**：按 GPIO36/119、I2C1、UART 页型号注判定为 `EC200A/UC200A` 表 [推，证据充分]；
   若来料丝印/型号确为 V1 需重查。
6. **GPIO44/45 的 GNSS/LA 原文**：Pin 页注 `EC200ACN_LA 不支持 GPIO44`、GNSS 型号作 GNSS_TXD/RXD；
   UART 页注 GNSS 型号 UART1 TX26/RX27；[核] 本机 CNHA 不在例外名单，63/66 已在当前 EVB 完成环回。[未] 不同 GNSS 版本需另查。
7. **ExtInt 去抖**。回调运行于 HISR（见 §2.1），`filter_time` 定时器消抖细节未逐一验证 [未]。
8. **EVB 限制**：EC200UA_C4-P01 是 EC200U(A) 板（40-pin 排针 3.3 V 电平转换）；1 kΩ 对测必须从模块脚/测试点
   飞线，且确认 EVB 网络无外部驱动 [核/推]。
9. **真机范围**　[核] 用户反馈 `5637228` 的 SPI0 16 B 环回通过，I²C 返回 `rc=-308`，无复位且心跳持续。
   [未] 尚未验证已知 I²C 从设备 ACK、重复 START 和末尾 STOP 的物理时序。

---

## 7. 证据索引

### 7.1 网页（Quectel QuecPython 文档，2026-12-25 抓取）
- `machine.Pin.html#label_pinmap`：`EC200A/UC200A` 30 项、`EC200A-V1` 29 项；`Pin.GPIO1..47` 常量表。
- `machine.UART.html`：UART0=DEBUG/UART1=BT/UART2=MAIN/UART3=USB CDC/UART4=STDOUT；EC200A UART 引脚表
  （uart0 12/11、uart1 63/66、uart2 67/68）；型号注（GNSS 占 UART1 26/27；CN_LA/EU_V1HA/AU_V1HA/CN_V1DA 不同）；
  “UART1/UART2 初始化后交互口不可用”；`control_485`。
- `machine.SPI.html`：EC200A `spi0` 37/40/38/39、`spi1` 26/27/25/24（CS/CLK/MOSI/MISO）。
- `machine.I2C.html`：EC200A `I2C0` 41/42；EC200A-V1 另有 I2C1 143/144；常量 `I2C0/I2C2/I2C3`。
- `machine.ExtInt.html`：API 说明（无引脚表；引脚用 Pin 页）。

### 7.2 归档手册/原理图
- 硬件手册 V1.2-1：Table 6（引脚描述；GPIO 引脚 8 个；RESERVED 列表；USB_BOOT 115、RST_N 119、PWRKEY 21、
  RESET_N 20、VDD_EXT 7）；§4.4（I2C 41/42 OD、需外部 1.8 V 上拉、图 23 4.7 kΩ×2）；§4.6（UART 1.8 V、主/调试/
  第三 UART、表 17/18）；§4.10（3 路 SPI、默认 1 路、52 MHz、表 23 脚 37–40）；§4.11（RMII 73–84/119–122）。
- EVB 原理图 `EC200UA_C4-P01`：脚 1–7/11/12/13–17/23–34/37–42/61–71/115 网络名；40-pin 排针 3.3 V 转换。

### 7.3 固件（BETA0905）
- `app.dec`：`machine` 表 `0x73D48C8`；`Pin` 类 `0x73D2630`（构造 `0x735D650`、`init` `0x735D59C`、方法 thunk
  `0x735D754/0x735D7E6/0x735D7F8/0x735D404/0x735D518/0x735D3F4` 等）；`ExtInt` 类 `0x73D1C1C`（构造 `0x735CFA8`、
  `line 0x7357BC5`、`enable 0x735CEFB`、`disable 0x735CF5D`、`read_count 0x735CF0D`、`count_reset 0x735CEE9`、
  `read_level 0x735CED9`）；`UART` 类 `0x73D2E08`（构造 `0x735DF0C`、`init 0x735DD9C`）；`SPI` 类 `0x73D1E0C`
  （构造 `0x735D0C0`）；`I2C` 类 `0x73D1F20`（构造 `0x735D2A4`）。
- 映射表：`0x073E7198`（Pin）/`0x073E7020`（ExtInt）47×8 B；`0x73E7330`（UART 0→0,1→1,2→2,3→3）；
  `0x73E7F74`（SPI 0→0,1→2,2→1）；`0x73E7310`（I2C 0→0,1→1）。
- OSLO p4：`ql_gpio_*` `0x06A53F88..0x06A54182`；`ql_eint_*` `0x06A541A8..0x06A5468A`；`ql_check_pin_net_mode`
  `0x06A546B8`；`ql_uart_*` `0x06A54BE4..0x06A55768`；`ql_spi_*` `0x06AD9E74..0x06AD9F66`；`ql_i2c_*`
  `0x06AD953A..0x06AD9A70`；`ql_uart_open` 端口 0..3 / `ql_spi_init` 端口 0..2 / `ql_i2c_init` 端口 0..1。
- OSLO p3：`pin_to_padreg` `0x67654CC`；GPIO 驱动 `0x67655B0/0x67655E0/0x6765600/0x676564A/0x6765808/0x676590C/
  0x6765A20/0x6765A60/0x6765AEA/0x6765B66`；UART 硬件写 `0x683A482`；UART0 base `0xD4017000`（`0x683B180`/`0x69FB7F0`）；
  SPI SSP base `0xD401B000/B800/C000`；I2C base 表 `0x6BF4134`（`0xD4011000/0xD4010800/0xD403E000/0xD4037000`）；
  `[0x6BF4145]=1`（SPI DMA 默认）。
- 详细证据/反编译片段：`tools/scratch/pin_gpio_findings.md`（433 行）、`tools/scratch/pin_bus_findings.md`（282 行）、
  `tools/scratch/pin_gpio_*.out.txt`、`tools/scratch/pin_bus_*.out.txt`。
