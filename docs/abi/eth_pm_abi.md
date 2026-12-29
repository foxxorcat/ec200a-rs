# 以太网 RMII/YT8512H、低功耗 pm/autosleep 与 Flash 安全区 ABI 调研（BETA0002 / BETA0905）

> **状态**：低功耗 pm 与 OSLO 文件 API（FDI）已落盘为 FFI（`crates/ec200a-sys/src/addr.rs` +
> `ffi.rs`）与 HAL（`ec200a_hal` 的 `pm`/`fs`），并由 `examples/periph_demo` 验证；
> [核] `ec200a_hal::net::eth` 已完成主机模拟与独立 ARM 镜像检查，见[操作边界](#eth-hal)。[未] 实板验证。
>
> * 底座：**BETA0002 / BETA0905**（FBF `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin` = 9,534,100 B）；
>   平台 ASR1803S / ARMv7-R。
> * 按[镜像与样本口径](../hal/roadmap_and_gaps.md#核对口径)直接反汇编 BETA0905 原始 Thumb 指令，交叉核对两份既有 DDR Dump 和移远《EC200A 系列 QuecOpen 硬件设计手册》V1.2 §4.11。以太网尚未上板验证。
> * 相关的 APP、低功耗与 Flash 证据来自只读归档的反汇编副本及 BLF/FBF 表项，见 §10。
> * 地址约定：除非特别注明，给**代码偶地址**；Thumb 函数指针 = 偶地址 `| 1`（`docs/abi/oslo_exports.csv` 的 `fn` 即奇地址）。
>   OSLO 段基址：p2=`0x06570000`（lwIP）、p3=`0x06720000`（EMAC/PHY 驱动 + 文件系统/Flash 底层）、
>   p4=`0x069F0000`（`ql_*`/`yt8512h_*` 胶水）、p5=`0x06B02F58`（数据/BSS）；APP=`0x07330000`。
> * **[核]** 可复查的指令、数据、手册规定或指定样本观测。**[推]** 工程推断和建议。**[未]** 缺器件资料或实测。
> * 关联主题：`docs/abi/memory_map.md`（Flash/RAM 布局）、`docs/abi/boot_abi.md`（OSLO 交接/RTOS）、
>   `docs/net/net_abi.md`（4G/lwIP）、`docs/abi/oslo_exports.csv` + `docs/abi/oslo_exports.md`、`docs/abi/ql_symbols.csv`。

---

## 0. 决策速查

### 0.1 以太网 / PHY 选型（硬件先看这里）

| 设计决策 | 证据和边界 |
|---|---|
| PHY 和地址 | [核] 固定 **PHYAD=0**。正常初探要求完整 ID 为 `0x00000128` 或 `(id & 0x00000FF0) == 0x20`。稳定读到 `0x118`、`0x11A` 会在第 52 次不匹配时超时，进不了后级分支。[推] 优先索取能确认 ID 的 YT8512H 样片，见[两级探测](#phy-id) |
| 布线 | [核] 75 为时钟输入，119 为 1.8 V 低有效复位，开机成功前禁止上拉。复位延时 `0x068561EC` 为 CPU 忙等。EMAC 还会改写脚 62 的 MFPR `0xD401E138`。[推] 接出 120 中断，保留 62，按[11 线表和等长规则](#rmii-pins)布线 |
| 供电 | [核] 手册图 31 给出默认 3.3 V，驱动配置 PMIC LDO4（寄存器 `0x11/0x12`）并清 GMAC 域 bit2。[推] 按初始化后 3.3 V 设计首板。[未] 实际电平、上电过渡及管理线容限，见[电源与时序](#rmii-power)和[器件清单](#rmii-bom) |
| 启动 | [核] `InitTask` 读取 `quec_sgmii_config_params.bin`，enable 非零才尝试建 EMAC 任务。两份样本均未启用。**#430 在判空前解引用 PHY 指针**，配置还可写 NV。[推] 禁用或未就绪时禁止试调注册，见[启动条件](#emac-boot) |
| 寄存器 | [核] EMAC 基址 `0xD4281800`，MDIO 命令 `0xD42819A0`，数据 `0xD42819A4`。忙位轮询未见超时，PHY 探测次数不保证总耗时 |
| 网络与休眠 | [核] `set_up/down` 向 TCP/IP 线程投递并等待回执。PHY 睡眠位、系统阻睡条件和 NAT/路由分别控制。[未] 实板链路、转发及睡眠电流，见 §4–6 |

### 0.2 低功耗 pm / autosleep / wakelock

| # | 结论 | 级别 |
|---|---|---|
| 1 | `ql_autosleep_enable(u32 enable)` @`0x06AB625E`（`BOOL`，1=失败/0=OK）：设/清 `quec_sleep_condition_bit`（u16 @`0x6B37EBA`）的 **bit3** 并按队列深度尝试通知；**不是电源域开关**，APP 名表里也没有它的懒绑定。 | [核] |
| 2 | `ql_autosleep_enable_safty(u32 enable)` @`0x06AB6440`：写 `*(u8*)0x6BDF3A4=(enable!=0)`（**注意不是旧笔记的 `0x6AB65CC`**——那是该地址在代码里的字面池位置），再调内部求值器 `sub_6AB628C`（safty=0→enable(0)；表空→enable(1)；任一节点 `flags@+0x10!=0`→enable(0)）。 | [核] |
| 3 | **OSLO 内部 wakelock 表**：`0x06BDF3A4` 起依次为 safty、+4 PWRKEY 回调、+8 count、+12 环头、+16 mutex。`0x06AB6340` 清环并建锁。`0x06AB62C8` 只见 create 直接调用，插入 24 B 节点。#96 直接遍历，调用方需串行管理。 | [核] |
| 4 | **APP `pm` 模块是另一套**：`create_wakelock` 返回 **slot 0..31**（表 `0x746FB44+48n`），`lock/unlock` 操作 app 槽标志，`get_wakelock_num` 统计占用槽；`pm.autosleep(x)` 只调 `ql_autosleep_enable_safty`（懒绑定 `0x073943CC`）。与 OSLO wakelock 表**互不引用**；原厂 APP 启动**不**调用 autosleep。纯 Rust 复刻该 32 槽表无收益。 | [核] |
| 5 | **自动休眠许可**由 `0x069F75FC` 汇总七位，含 bit3。只有 bit4/5 使用两项 UART tick 窗口。通过后 `0x069F89E2` 置系统许可，p3 继续判定能否进 D2。 | [核] |
| 6 | **EMAC 活动**可经 `0x06B33FB0 → 0x067E255E → 0x067CDA46` 阻睡，无须创建 wakelock。PHY 自动睡眠另有独立配置。 | [核] |
| 7 | **USB** 连接态 `#308 0x06ADA970` 与 busy 字 `0x06B32D9C` 分开。总线挂起或单独断 VBUS 还须满足其他条件。 | [核] |
| 8 | **Rust 建议**由一个普通任务串行使用 `Pm` 和 `SleepLock`，业务完成后释放。详见[片上外设与低功耗第 5 节](../hal/power_and_onchip_periph.md)。 | [推] |

### 0.3 Flash 安全区

| # | 结论 | 级别 |
|---|---|---|
| 1 | #335…338 使用绝对 Flash 偏移。对外读写各取三个参数，擦除各取两个。跳板补零后进入 p3。下层可能阻塞，返回 0 也可能是拒绝。 | [核] |
| 2 | #336、#337 的 `0x067E757E` 检查请求端点，涉及 TIMH、LOGO、OSLO、GRBI、RFBN。见 §7.1。不得据此推断其他写入安全。 | [核] 检查 / [推] 限制 |
| 3 | **原包 FS_U/FS_B 的 littlefs 盘面版本为 1.1**（`block_size=0x1000`；FS_U `block_count=176`=0xB0000；FS_B `112`=0x70000；magic `"littlefs"` @+0x28）；**OSLO 文件 API 另见 `ql_fopen` 家族**（`ql_fopen/ql_fclose/ql_fread/ql_fwrite/ql_fseek/ql_remove/ql_rename/ql_stat`），模式必须带 `b`；句柄 `u16`（0=失败，同时最多 8 个）；**`ql_fwrite` 返回元素数不是字节数**；`ql_stat` 的 `st[1]`=size。 | [核] |
| 4 | `ql_fat_*` 是 **SDIO/SD 上的 FatFs**（`FAT_MountSD`/`f_mount`），`ql_fat_device_type_switch` 是 SD 卡插拔重初始化，**与 FS_U/FS_B 无关**。 | [核] |
| 5 | **`0x8F0000..0xE70000` 不是空闲区**：p4 `0x06AFA002` 起的 27 行描述表（步长 0x20；`+0x00`=flash 起始、`+0x04` 高 16 位=size）中有 **9 项**落在该空隙：`0x8F0000/0x20BE`、`0x920000/0x1C2C`、`0x930000/0x209C`、`0x940000/0x1F48`、`0x950000/0x1DB2`、`0xAC0000/0x19FF`、`0xAD0000/0x1267`、**`0xB60000/0x1720`（TRFU）**、`0xB70000/0x0F88`；4 个子段 `0x8F0000..0xA8FFFF`、`0xA90000..0xA9FFFF`、`0xAA0000..0xACFFFF`、`0xAD0000..0xE6FFFF` 均在 OSLO 分区结构体（`0x06C95A40`）登记。**不能当空白区用。** | [核]（表项）/ [推]（NVM 命名） |
| 6 | TRFU 描述项位于 `0xB60000`，大小 `0x1720`。另有 [FOTA 参数区](fota_abi.md)位于 `0xF50000`，#105 可擦写 `0x3000` B。两处均禁用作业务存储。 | [核] 地址 / [推] 限制 |
| 7 | `ql_fopen` 和 `quectel_nv_fat_*` 经 FDI。业务配置使用 [HAL 双槽](../hal/hal_api.md)，不要从文件名推断物理分区。 | [核] 调用链 / [未] 卷映射 |
| 8 | FBF 的 FS_U/FS_B 条目为 `enable=0`。这个字段无法保证升级、恢复或特定工具的擦写范围，禁止裸擦任一卷。 | [核] 字段 / [未] 跨升级保留 |

---

## 1. 以太网驱动链路（app.dec → OSLO 导出 → p3 驱动）

### 1.1 三层结构

1. [核] 原厂 APP 的 `ethernet` 模块（表 `0x073D40BC`）提供 `YT8512H` 类（`0x073D6F58`）。包装函数 `0x07391C3C…0x07391EC0` 通过 `0x06ACB071` 懒解析驱动导出，缓存槽位于 `0x0746EE9C…0x0746EECC`，见 [QPY 懒绑定表](ql_symbols.csv) 的 idx 258–270。
2. [核] p4 的 13 个 `yt8512h_ethnetif_*` 导出处理地址、netif、内部 AT 配置和 p3 调用。接口名不能证明 PHY 已探测成功。
3. [核] p3 的 `emac_init_task`（`0x067E22E8`）调用 `emac_init`（`0x06856FE8`），经 `emac_up`（`0x06856B52`）进入 PHY 初始化。启动条件见 §1.3，PHY 分派见 §2，板级配置见 §3。

### 1.2 13 个导出（p4，全部 Thumb）

[核] 编号和偶地址来自 [OSLO 导出表](oslo_exports.csv)。表中函数均以 `yt8512h_ethnetif_` 为前缀。按 Thumb 指令重建 AAPCS 调用约定，`S` 为只读 NUL 结尾字符串 `const char *`，`I` 为 `int32_t`，`U` 为 `uint32_t`，`B` 为 `uint8_t`。`void` 表示调用方不得依赖 r0，尤其不可把尾调返回的指针当成功码。[未] 原头文件中的 typedef、限定符、并发契约及未用的形参。

| # | 入口 | [核] 可复核的 C 调用形状（省略公共前缀） | [核] 结果和副作用 |
|---|---|---|---|
| 430 | `0x06ADB0DE` | `I register(const B mac[6], S ip, S mask, S gw)` | 无效参数、内部配置失败或端口检查失败返回 −1，后级检查未找到 PHY 可返回 +1。成功置注册字为 1，返回 0，但丢弃设址结果。空指针及 NV 风险见 §1.4 |
| 431 | `0x06ADAE80` | `I set_addr(S ip, S mask, S gw)` | 无效输入返回 −1。先调 `0x066388EC` 停 DHCP，再设静态地址，返回符号扩展的 `err_t`（§4.2） |
| 432 | `0x06ADAF34` | `I set_dns(S d1, S d2)` | NULL 分别默认 `8.8.8.8`、`114.114.114.114`，空串分别用 `0.0.0.0`，非法非空串返回 −1。写入后返回 0，见 §4.1 |
| 433 | `0x06ADAF9C` | `I set_up(void)` | `0x06626BC9` 回调，正常返回 0，管理 UP 不保证链路已通 |
| 434 | `0x06ADAFA6` | `I set_down(void)` | `0x066278D9` 回调，正常返回 0，不切断 PHY 供电 |
| 435 | `0x06ADAFB0` | `I dhcp(void)` | 启动失败或轮询超限返回 −1，取得非零候选地址即提交并返回 0。详见 §4.1 |
| 436 | `0x06ADB064` | `void ipconfig(U out[8])` | 共写 32 B。前三字为 MAC 指针 `0x06BF41BC`、netif +0xBC 的原值、常数 4。后五字复制 +0x10…+0x20。`0x06ADB0BA…C4` 最后复制 4 B 到 out+0x1C |
| 437 | `0x06ADB200` | `I set_defult_network_card(S ip)` | NULL 或无匹配返回 −1。第一个匹配即调用默认路由切换并返回 0，忽略 profile 配置结果。影响蜂窝和 USB，见 §4.1 |
| 438 | `0x06ADB3C4` | `void destroy(void)` | 已注册时停 DHCP，经 `0x06AE6C90` 请求关闭配置、`0x06857C96` 操作 PHY，再清注册字。错误不可靠传播，可能改 NV |
| 439 | `0x06ADB3DE` | `void status(U out[3])` | 要先清零。已注册才经 `0x06AE6D80` 检查端口，成功置 out[0]，PHY +0x10 非零置 out[2]，管理 UP 另置 out[1]。会读中断状态 |
| 440 | `0x06ADB406` | `void tx_rx_speed(U *tx, U *rx)` | 已注册才向非空指针各写一字。`0x0658B5FA/0x0658B622` 读测速缓存，有[过期写入](../net/net_firewall_abi.md)，不代表 PHY 协商速率 |
| 441 | `0x06ADB428` | `I node_list(I *n, U *ip, B *mac, U *age)` | `0x0658B64A` 最多扫描 32 槽，可清失效项并减计数。输出步长 4/6/4，最后一组按无符号 `((tick-old)*5)/1000` 算。容量耗尽可返回 0 且不更新数量，成功更新 `*n` 并返回数量。应提供大于 32 的容量才避开边界 |
| 442 | `0x06ADB42C` | `I autosleep(U mode)` | 无 PHY 空保护。成功 0，扩展寄存器读写错误返回负值（§4.3） |

[核] #430 的 MAC 必须指向 6 B 可读存储。#430/#431 的 IP 和掩码指针为 NULL 时分别回退到 `192.168.1.100`、`255.255.255.0`。网关先调 `0x0680970C` 求长度，不能传 NULL。空串替换成 `0.0.0.0`，网关随后仍走校验。`0x06ADAE30` 对非空输入要求三个点，`0x066485C0` 结果不得为零或全 1。#430 在网关校验前已经复制 MAC 并写静态 IP 缓存，出错也可能改状态。HAL 只从 `Ipv4Addr` 生成 16 B 定长、带终止符的字符串。

<a id="emac-boot"></a>

### 1.3 EMAC 任务何时创建

1. [核] `InitTask` 在 `0x06761280 → 0x06A51B86` 调 `0x06A62832` 读取 `quec_sgmii_config_params.bin` 的 6 B 配置。成功时首字节复制到 `0x06CE6430`。`0x06761284 → 0x06A51A86` 取此 enable，`0x06761288` 的 `CBZ` 在零值时跳过建任务。文件名里的 `sgmii` 沿用原串。
2. [核] 非零时 `0x0676128A → 0x067E2420` 创建事件对象和 `emac_work_delay_task`，再由 `0x067E249A` 创建 `emac_init` 任务。入口 `0x067E22E8`（日志名 `emac_init_task`）取 `0x067E25A0` 的默认配置 `{0xCCBBAA00, 0xE5D5}`，于 `0x067E22FC` 调 `emac_init`。随后进入事件循环。**enable 非零只说明会尝试初始化**，分配、探测和协商仍可能失败。
3. [核] 已有 `real_ramdump_20261227` 和 `rust_ramdump_20261227` 两份 DDR 样本中，enable、MDIO 指针 `[0x06D8C284]`、PHY 指针 `[0x06D8C288]`、EMAC 基址槽 `[0x06D8C294]` 和注册标志 `[0x06BF41B8]` **均为 0**。[未] 样本不能证明启用后的脚电压、链路状态或其他板的出厂配置。

#### 启动配置的磁盘格式和恢复边界

[核] `0x06A518C0` 返回 RAM 结构基址 `0x06CE6430`。`0x06A51BB6…CC` 只在读成功时复制字段，RAM +1 的状态与 +4 的应用标志不在 6 B 载荷中。

| 文件偏移 | RAM 偏移 | [核] 含义 |
|---|---|---|
| +0 | +0 | `enable`。`0x06A51A4C` 接受 0、1、2，启动检查非零。[未] 模式 2 与 1 的全部差别 |
| +1 | +2 | 自动协商 0/1。`0x06A51BD0` 在启动应用时将 >1 修正为 1，存入 PHY +0x28 |
| +2 | +3 | 双工参数 0/1。单参数配置分支 `0x06A52208` 写 `0xEF`，禁用协商时 `0x06A51C1C` 将此哨兵按 1 处理 |
| +3 | — | 写入时填零，启动时不复制 |
| +4…5 | +6 | 小端 u16 速度。三参数校验接受 10/100/1000，单参数路径写 `0x00EF`。禁用协商时哨兵按 100 处理。[未] 其他值在所有重启路径中的应用效果。RMII 不应选千兆 |

- [核] `0x06A62014/2046` 用 `%s%s` 组出 `quec_f_p_r_quec_sgmii_config_params.bin` 与 `backup_quec_f_p_r_quec_sgmii_config_params.bin`。各为 16 B 头加 6 B 数据。头四个小端字为 `1`、`0`（恢复时可为 `0xAA`）、载荷 CRC-32/ISO-HDLC、`0x55000006`。CRC 入口 `0x0666A44C`，初参 0，表 `0x066F1054`。
- [核] `0x06A62832` 先读主本，失败后读备份，备份成功可经 `0x06A627B2` **回写主本**。`0x06A622E2` 校验标记和 CRC 后仅复制 `min(请求长度, 文件载荷长度)`，不能据返回 0 就认定长度是 6。HAL 的 `boot_config` 只用 `ql_stat`、只读打开、读取和关闭，要求两份均为 22 B、头和 CRC 有效、载荷一致。`ql_stat → 0x067E2EA8 → 0x0685B394 → 0x0685B28E → 0x0685AC14` 在目录查无目标时返回 −7（`0x0685ACE0`），−18 表示未挂载。仅双 −7 视为无记录。
- [核] `0x06A51950` 比较旧 enable 时忽略读取错误，失败时旧值可被当成零。不同才用 RAM +2/+3/+6 拼包。`0x06A51A4C` 即使写失败也改 RAM +0。另一路 `0x06A51AAC` 先写全零包，再视比较结果写目标包，不能把它当作安全恢复方法。`0x06A519E8` 仅按协商位决定是否保存，不能依赖它刷新全部字段。
- [核] HAL 的 `set_boot_enabled(bool)` 显式调用内部 `0x06A518F2`，参数是对齐的 6 B 载荷指针，0 成功、−1 失败。`0x06A6228E` 先主后备，`0x06A6208A` 可能按载荷相同跳过。HAL 保留已有参数，拒绝模式 2 和不明启用组合，写后双份回读。两份缺失时，关闭不写，首次启用取 `01 01 EF 00 EF 00`（[推] 采用单参数自动协商语义）。该接口不改当前 RAM，不自动复位。
- [推] 恢复前先检查原有配置。原来关闭时，显式关闭并在下一次人工重启后核对 `snapshot`，可恢复不建任务的行为。**不等于删除配置或恢复出厂字节**。需保留两份原记录备份，出现不一致应停下调查，禁止盲重试。[未] 出厂文件内容、掉电原子性、可靠删除和本板上电后的有效状态。

### 1.4 #430 的前置条件与持久化副作用

- [核] `0x06ADB1A8 → 0x06AE6D60 → 0x06AE6CCC` 在 `0x06AE6CDA` 取 `host+4` 的 PHY 指针，随即调 `0x06857CA0 → 0x06858ACA`。首条指令读取 `[phydev+0x38]`，**此处没有空指针保护**。`0x06AE6B9C` 的判空位于后续端口检查，无法保护前面的读取。#442 也经 `0x06AE6DB2` 直接传入该指针。
- [核] `0x06AE6CCC` 经 `0x06AB14A6` 顺序处理 `0x06BF467C` 表的三条内部 `AT+QXGMIICFG` 配置（`enable=0 → enable=1 → config=1`）。enable 设置路径 `0x06A51A4C → 0x06A51950 → 0x06A518F2 → 0x06A6228E` 可调 `quectel_nv_fat_write` 写上述文件，相同值可跳过。另一路 #437 在 `0x06ADB232` 调 `0x06AE6D18` 组装 `AT+QNETDEVCTL=3,<profile>`。
- [核] #430 当 IP 等于网关时还经 `0x06ADB19E → 0x06653ED8` 和 `0x06A2B738 → 0x06A6228E` 写 4 B 的 `HELIOS_DHCPCFG`。HAL 拒绝此组合、非法 MAC、非连续掩码及非同网段网关。
- [推] **禁止把 #430 当作设备存在性探针。** 先校验版本指纹，再只读检查 enable、host、PHY、初始化状态和注册标志。未启用、初始化中、指针无效或状态不明均停止。配置持久化、注册和路由修改须分别评审。[未] 空指针访问的具体异常表现、任务并发及重注册时序。

---

## 2. PHY ID 与私有扩展寄存器

<a id="phy-id"></a>

### 2.1 两级探测和超时

[核] 初次 `emac_up`（`0x06856B52`）在 `0x06856B64` 调 `phy_device_create(bus, 0, 0, 6)`。`0x0685844C` 读 Clause 22 的 reg2、reg3，拼成 `id = (PHYID1 << 16) | PHYID2`。**首级使用完整读数，不能先取低 12 位查表。**

1. [核] `0x06858618` 的正常读 ID 路径在 `0x06858652…0x0685865E` 先比 `id == 0x00000128`，再比 `UBFX(id, 4, 8) == 2`。任一成立即进入分配路径。均不匹配时，`0x06858660…0x0685867A` 先取旧计数再递增，旧值 0…50 各调一次 `0x068561EC(20)`。连续 **51 次忙等后，第 52 次不匹配**打印 `phy_id timeout` 并返回 NULL，`emac_up` 返回 −1。
2. [核] 读 ID 返回错误或 `(id & 0x1FFFFFFF) == 0x1FFFFFFF` 时，`0x0685867C` 打印 `no valid phy` 后仍尝试分配。此分支与上述超时返回分开。[推] 仅有对象指针不能证明探测成功。
3. [核] 分配成功后 `0x068586B8…BC` 才将 `id & 0xFFF` 存到 `phydev+0x38`。`0x068589DA` 据此分派到 MotorComm（`0x06858EC0`）或 JLsemi（`0x06885664`），其余返回 −1。已有 PHY 对象时 `0x06856B98` 改走状态读取。

| 完整 ID 或条件 | [核] 稳定有效读数的首级结果 | [核] 二级分支及选型限制 |
|---|---|---|
| `0x00000128` | 全 32 位相等，含版本位 | `0x128` → `SZ18201/YT8512/YT8512B detected`，走 §2.3 的 RMII 序列 |
| `(id & 0x00000FF0) == 0x20` | 仅比较 bits 11:4 | 低 12 位 `0x020…0x02F` → `JL1101 detected`，走独立 JLsemi 初始化 |
| `0x00000118`、`0x0000011A` | **均超时** | 仅二级保留 `0x118` 同族分支、`0x11A` YT8521 分支。YT8521 还在 `0x06858D6E…70` 写 iface=7（RGMII） |
| 高 20 位非零且低 12 位为 `0x128` | **超时** | 仅匹配二级 MotorComm，不能据此放行 |
| `0x4F51E928`（YT8522 系列）、`0x0000010A`（YT8511）、`0x4F51E91B`、`0x4F51E91A`（YT8531/S） | **均超时** | 也不匹配二级。型号对照取自本地 Linux `motorcomm.c`，不能据系列名推断其他修订的 ID |

[核] 按 Clause 22 编码，OUI 字段为 bits 31:10，Model 为 9:4，Rev 为 3:0。`0x00000128` 的三个字段依次为 0、`0x12`、8。JL1101 条件只要求 OUI 字段低两位为 0、Model 为 2，忽略高 20 位和 Rev。[未] 掩码命中无法保证芯片身份和私有寄存器兼容。

### 2.2 PHYAD 与 MDIO 地址链

- [核] 首次调用固定 **PHYAD=0**，`0x068586B4` 保存到 `phydev+0x2C`。`0x06858F46/0x06858F5C` 读写封装都用此值，调用处的 −1 是底层忽略的 devad。**没有 0…31 扫描**。`phydev+0x18` 初始接口号为 6。
- [核] 静态 `host = 0x06D8C284`。`[host+0]` 指向动态分配的 180 B MDIO 总线对象，`bus+0x20` 回指 host，`+0x24/+0x28` 存读写函数指针。`0x06857022…0x06857024` 将 **EMAC MMIO 基址 `0xD4281800`** 写入 `[host+0x10]`，即 `[0x06D8C294]`。`[host+4]` 保存单独分配的 68 B PHY 对象指针。
- [核] `0x06856364/0x0685639A` 通过 `bus → host → MMIO` 访问 **命令 `0xD42819A0`**（+0x1A0）和**数据 `0xD42819A4`**（+0x1A4）。命令 bits 4:0 为 PHYAD，9:5 为寄存器号，读、写分别 OR `0x8400`、`0x8000`。写先放数据，读等 bit15 清零再取数据。两条 busy 轮询都未见超时，因此首级次数上限不能保证总耗时。
- [核] `0x06858AF4/0x06858B1C` 用 reg30 选择扩展地址，经 reg31 读写数据。

### 2.3 各分支寄存器操作

[核] `0x00000128` 的 MotorComm 分支先调 `0x06858C5E`，再调 `0x06858CC8`。以下为正常路径的指令顺序。

| 位置 | [核] 操作 |
|---|---|
| `0x06858C5E` | `phydev+0x1C/+0x20` 写 `0x2CF`，`+0x18` 写 6（RMII） |
| `0x06858C06` | 扩展 `0x4000[1:0]=2`，再置 reg0（BMCR）bit15 软复位 |
| `0x06858BAC` | 扩展 `0x4001[5:4]=2`，写后回读并记录。该字段的时钟含义 [未] |
| `0x06858C82…9C` | 清扩展 `0x2027` bit15。#442 运行期操作同一位 |
| `0x068583C8`、`0x068585CC`（上层依次调用） | 写 BMCR `0x8000`，轮询 bit15，最多 500 次 `delay(1)`，随后配置协商 |
| `0x06858B48` | reg `0x12` 中断掩码 OR `0xCC20`（bits 15、14、11、10、5），中断路径读 `0x13` |
| `0x06858CC8` | `0x06858704` 按 BMSR bit5 等协商，计数 >1000 时超时返回 −110。读 `0x11` 的速度、双工位及 reg1。此处 `delay(1)` 和探测都使用 §3.4 的忙等 |

- [核] JLsemi 分支在 `0x068586DC…F4` 对接口 6 调 `0x06884156`，参数含 reg `0x1D` 和 bit7。`0x06885664` 再核 bits 11:4，依次调用 `0x06884B58`、`0x068854F4`、`0x06885520`、`0x06885616`。[未] JL1101 各修订的时钟、绑带和睡眠行为。
- [核] YT8521 的后级代码 `0x06858D62/0x06858E24` 还会清扩展 `0x27` bit15、切换 `0xA000`、清 `0x000C` bit12，经 `0x06858D38` 写 `0xA003` 低四位为 15，检查 `0xA001` bit10。该路径不在正常首探通过集合内。

### 2.4 采购判断

[推] 优先评估 YT8512H。要求供应商按具体订货号和修订确认 **PHYID1=`0x0000`、PHYID2=`0x0128`**、地址 0、RMII 和 §2.3 的寄存器语义。SZ18201、YT8512/B 也须同样核实。JL1101 备选需单独验证。排除仅报 `0x118` 的料、YT8521 和报 `0x4F51E928` 的 YT8522/H，不以同厂系列名或 QPY 类名代替 ID 检查。[未] 具体后缀、封装及批次的兼容性见[画板清单](#rmii-bom)。

---

## 3. EMAC 初始化与 RMII 画板约束

### 3.1 初始化与 MFPR 写入

[核] `emac_init`（`0x06856FE8`）依次设置 MFPR、分配 MDIO 对象并填写 host（§2.2）、配置 LDO4 和 GMAC IO 域、开时钟、复位 PHY，再停 MAC（`0x06856232`）、写 6 B MAC（`0x06856346`）、打开设备（`0x06856F78`）。host 的 `+0x08/+0x14/+0x18/+0x34/+0x4C` 依次写 1792、1518（最大帧长）、64、100、30。TX/RX 资源就绪后，`0x06856FB8` 调 `emac_up` 探测 PHY，执行链路调整、接口选择和 MAC 中断配置。

[核] `0x06856202` 按 `0xD401E0DC + 4 × n` 写下表，n 是**芯片 GPIO 号**，不能直接当作模组脚号或 QPY 逻辑号。

| n | MFPR 地址（步长 4 B） | 初写值 |
|---|---|---|
| 0 | `0xD401E0DC` | `0xB041` |
| 1…7 | `0xD401E0E0…0xD401E0F8` | `0xD041` |
| 12…16 | `0xD401E10C…0xD401E11C` | `0xB041` |
| 17…18 | `0xD401E120…0xD401E124` | `0xD041` |
| **23** | **`0xD401E138`**（`0x0685622E`） | **`0x1040`** |

[核] **脚 62 在 11 线之外，EMAC 和串口辅助配置均会改写它。** 芯片 GPIO23 对应 QPY `GPIO43`、手册 GPIO6、现有 EVB 的 `MAIN_RI`。[推] 有线网板保留该脚，勿接依赖固定电平的负载。[未] 这笔额外写入的板级用途。

[核] 复位另占芯片 GPIO20（脚 119，QPY `GPIO36`）。SPI2（ql port 1，pad 4…7）与 EMAC 冲突。当前规划的 GPIO28/29（1/2）、GPIO9/30（3/4）、SPI0（37–40）、I²C0（41/42）、UART1（63/66）和 ADC0/1（45/44）无直接引脚重叠。见[选脚与互斥表](../hal/pinout_periph.md#41-按功能分组的模块脚)。

<a id="rmii-pins"></a>

### 3.2 RMII 11 线接线表和布线规则

[核] 依据 EC200A-CNHA 硬件手册 §4.11 表 24、图 31 和备注。**方向均从模组看**，对端按 RMII 功能名列出。[未] PHY 封装脚号须按最终订货号核对。

| 模组脚 | 手册信号（省略 RGMII/RMII 前缀） | 模组方向 | 对端信号或接法 | 等长组 |
|---:|---|---|---|---|
| 73 | RX_1 | 输入 | PHY RXD1 | RX |
| 74 | CTL_RX | 输入 | PHY CRS_DV | RX |
| 75 | CLK | 输入 | REF_CLK，[推] PHY 或公共有源时钟源提供 50 MHz | RX |
| 76 | RX_0 | 输入 | PHY RXD0 | RX |
| 77 | TX_0 | 输出 | PHY TXD0 | TX |
| 78 | TX_1 | 输出 | PHY TXD1 | TX |
| 81 | CTL_TX | 输出 | PHY TX_EN | TX |
| 119 | RST_N | 输出 | PHY RESET_N，低有效，**模组侧固定 1.8 V，开机成功前禁止上拉** | — |
| 120 | INT | 输入 | PHY 中断输出，[推] 首板接出，见 §3.4 | — |
| 121 | MD_IO | 双向 | PHY MDIO，[未] 上拉电源和阻值 | — |
| 122 | MD_CLK | 输出 | PHY MDC，[未] 实际电平 | — |

- [核] **仅用 RMII 时悬空** 79（RX_2）、80（TX_2）、82（RX_3）、83（CK_TX）、84（TX_3）。脚 83 不给 RMII 提供时钟。
- [核] §4.11 备注 4 对纯 RMII 单列要求。**TX 组 77/78/81、RX 组 76/73/74/75 各自最长与最短之差 < 2 mm**，含脚 75。组内间距 > 2W，TX 与 RX 间距 > 2.5W，两组与其他信号间距 > 3W，W 为线宽。远离 VBAT、晶体、振荡器、磁性器件、射频、模拟线、其他时钟和 DC-DC 噪声源。
- [核] 手册的单端 50 Ω ±10% 条款明确指 RGMII 数据线。[推] RMII 可先按单端 50 Ω、连续参考平面布线，再按板层叠和 PHY 规范复核。

<a id="rmii-power"></a>

### 3.3 PMIC LDO4 与 GMAC IO 电压域

[核] `0x06857044…60` 的 `0x11/0x12` 是 **PMIC bank 1 的 LDO4 寄存器号**。辅助函数经 `GuilinRead/Write`（`0x0683EC2C/0x0683EC74`，读写地址字节 `0x63/0x62`）读改写。芯片 GPIO17/18 的 MFPR 写入另见 §3.1。

| [核] EMAC 调用点 | 调用（寄存器，参数） | 写入字段 |
|---|---|---|
| `0x06857048` | `0x0683F064(0x12, 0x3C)` | `0x12[5:2] = 0xF` |
| `0x06857050` | `0x0683F064(0x11, 0x0F)` | `0x11[3:0] = 0xF` |
| `0x06857058` | `0x0683EDF0(0x11, 0x20)` | `0x11[5:4] = 2` |
| `0x06857060` | `0x0683EEA8(0x12, 1)` | `0x12[6] = 1` |

- [核] PM802 通用初始化 `0x067D0338` 在 `LDO 4 en for wifi` 与 `LDO4 reg` 日志之间，对上述四字段依次写 3、3、2、1（`0x067D04F0…0x067D050C`）。两份样本 `0x06B32CA8` 均为 `0x33`，`0x06985DC0+0x0E/+0x0F` 均为 `0x33/0x80`。类型值有回退路径，不能唯一鉴定 PMIC 料号。
- [核] `0x06857068 → 0x06856450(host, 1)` 经 `0xD4015050/54` 写 `0xBABA/0xEB10` 解锁，**清 `0xD401E804`（GMAC_IO_REG）bit2**。参数 0 则置位，其他参数报错。另一路 SD 切换到 1.8 V 时，`0x067656F4` 先调 `0x067D0A7A`，再由 `0x067605E4` 置 `0xD401E81C` bit2。
- [核] 手册列出 RMII 数据、时钟、控制及 INT 的 1.8 V / 3.3 V 规格，图 31 注明 **RMII 默认 3.3 V**。119 单独标为 VDD_EXT 1.8 V。现有导出表未见独立设置 RMII 电压、时钟或复用的接口。
- [推] 综合 LDO4 由码 3 改为 15、GMAC 清位、SD 对照和手册，**EMAC 初始化后的目标数据域很可能为 3.3 V**。选支持该 VDDIO 的 PHY，给 IO 供电、上拉和隔离预留调整位。
- [未] 缺 PM802 码值电压表、GMAC bit2 专属定义及板上实测。尚不能保证上电全程为 3.3 V、MDIO/MDC 与数据线同域或所有脚可直连。须查 LDO4 与 WLAN 供电关系及初始化前后的反向灌电风险。

### 3.4 时钟、复位和链路中断

- [核] `0x068563D8` 写 `0xD4282960 = 0x30003`。后续 `0x06856BCC → 0x068564A0` 按接口 6（RMII）清该寄存器 bit2，接口 7（RGMII）置位。`0x06856298 → 0x06856270` 另将 `0xD401E124` OR `0x30`。脚 75 的输入方向见手册表 24。
- [核] `0x068563E4` 把 `0xD401E12C` 低 16 位设为 `0x1080`，置 `0xD401900C` bit20 为输出。参数 0 写 `0xD4019018` 置高，参数 1 写 `0xD4019024` 清低，掩码均为 `1 << 20`（与 `0x06765600` 的 GPIO 路径交叉核对）。手册 §4.11 备注 2 允许改用其他 GPIO 复位 PHY，BETA0905 此路径固定在脚 119 输出低脉冲。
- [核] `0x0685706C…0x06857096` 的顺序为 **开时钟 → delay(10) → 高 → delay(10) → 低 → delay(100) → 高 → delay(100)**。`delay(n)` 即 `0x068561EC`，外循环 n 次，每次内循环 `0x493E0`（300,000）次。**这是 CPU 忙等，参数没有已证实的毫秒单位。** [未] 低脉宽、首次高电平前的状态、释放至首次 MDIO 的时间及其对频率和调度的依赖。
- [核] 初次创建 PHY 对象后 `0x06856B32` 绑定 **IRQ 171**。ISR `0x06856B0C` 经 `0x06856B06 → 0x068587B2` 分派。MotorComm 在 `0x06858B74` 读 reg `0x13`，JLsemi 走 `0x06885548`。返回值大于零时经 `0x067E22AC` 投递事件，任务在 `0x067E22C8` 等待，按事件和链路状态在 `0x067E2360/0x067E2374` 投递 netif up/down。**MAC 自身另用 IRQ 170**。
- [推] 脚 120 首板接到 PHY 中断输出并留测试点，特别要验证网线热插拔。[未] 中断有效极性、开漏或推挽、上拉要求，以及不接时是否有足够的轮询兜底。

---

## 4. netif / set_up / set_down / autosleep

### 4.1 netif 身份

[核] 独立以太网 netif `0x06CC5EB0` 的名字 `et` 位于 +0xCA/CB，flags 在 +0xD4，IPv4、掩码、网关在 +0x10/+0x14/+0x18，DNS 在 +0x1C/+0x20。#430 可写 +0xC3 的接口类型及 +0xC4 的 MAC。详见[网络接口表](../net/net_firewall_abi.md)。全局 `0x06B52064` 的镜像初值为 `0xC0A80001`，#431 另有自己的默认值。默认网卡由 #437 切换，#272 `netif_get_default_nw`（`0x06ACB0A6`）另行查询。

- [核] **DNS**。`0x066282FA` 写本接口 +0x1C/+0x20。`0x066283C4…DC` 仅在本接口是全局默认时尾调 `0x06588E4A(d1,d2,1)`，另有 `0x067CDE9A` 门控。#432 的 0 不能证明全局 DNS 生效。
- [核] **DHCP**。#435 清原 IPv4，调用 #433、`0x066388EC` 停旧 DHCP，再调 `0x06638E70` 启动，要求 flags bit5 和 MTU ≥576。`0x06ADB042…62` 最多检查 31 次，中间 30 次 100 ms 睡眠。它取 `netif+0xB4` 指向对象的 +0x24 候选地址，+0x0D 状态只记录日志，未见每轮重新判空。+0x28 掩码为零则取 /24，+0x2C 网关为零则将末字节设 1。设址结果被忽略。静态路径经 `0x06ADB434` 字节翻转后写 `0x06B52064`，DHCP 路径直接复制候选地址字。[未] 租约确认、真实续租、超时后活动状态和多个接口的 DNS 取舍。
- [核] **默认出口**。#437 调 `0x06649802(2,ip,sp)` 却不检查解析结果，从 `[0x06B51F4C]` 找首个匹配 +0x10 的接口，不查 UP 或类型。+5 的字节非 `0xFF` 时，以值加一调用 `0x06AE6D18` 请求 profile，丢弃返回码。两支都调 `0x0662843C`，换接口时先清旧默认位，写 `[0x06B51F50]`，经 `0x066283E4` 置新 `0x4000` 并提交两项 DNS。蜂窝和有线共享这一全局出口，不能从默认指针推断 NAT、RNDIS 或 profile 实际状态。

### 4.2 `set_up` / `set_down` 与设址回执

[核] #433、#434 将 `0x06626BC9`、`0x066278D9` 分别传给 `0x0664F97A`。此函数与设址包装 `0x0664F960` 均在栈上构造请求，经 `0x0658A028 → 0x06589CD0` 投递消息 4。`0x065896FE(...,0)` 把 0 转为无限等待，回调 `0x0664F994` 或 `0x0664F9AE` 执行、写状态并经 `0x0664F9D0` 发信号，调用者读有符号单字节结果。若 `[0x06B34708]` 为空，`0x0658A06C` 可提前返回 −6，上层仍取栈槽，不应依赖这个错误码。**请求会阻塞等待 TCP/IP 线程，轮询次数不构成整体超时保证。**

* [核] `set_up` handler（`0x06626BC8`）：`flags=LOCK_READ(netif+212)`；若 bit0 已置 → **直接返回（幂等）**；
  否则 `LOCK_WRITE(flags|1)`；若 `!(flags & 0x10)` → 返回（需 LINK_UP 位已置）；若 bit5 → ETHARP 清理；
  若 bit7 → IGMP；最后 `sub_664DDF8` 更新 link 缓存（`+193/+194`）。
* [核] `set_down` handler（`0x066278D8`）：`flags=LOCK_READ(netif+212)`；若 bit0 已置 → `LOCK_WRITE(flags&~1)`；
  若 bit5 → `sub_6589052`（etharp 清理）；再 `sub_664DD88`：**清 5 槽 ARP 缓存（`0x6EE7110`）+ 16 组 IGMP（`0x6EE6BE0`）**。
* [核] 两个 handler 都未重新 `netif_add`，也未直接停止 DHCP、清空 IP 或切断 PHY/MAC 电源。`set_up` 可以先置管理状态 bit0，再检查链路 bit4。**管理 UP 不证明物理 link 已建立。**
* [核] #430 先走 §1.4 的配置链。后续 `0x06AE6B9C` 检查 PHY 指针，调 `0x06857BCE` 读多个寄存器，再由 `0x06857C68` 最多检查 3 次 reg1 和 reg `0x11`，任一读作 `0xFFFF` 即本次检查失败。#439 在注册标志非零时也会进入此检查。[未] 读取中断状态的副作用及 `destroy` 后重注册的完整生命周期。

### 4.3 运行期开关与省电边界

[核] #442 经 `0x06ADB42C → 0x06AE6DB2 → 0x06858F0E` 读写 PHY 扩展寄存器 `0x2027` bit15，mode 非零置位、零清位，成功后将 mode 存入 `0x06B51BD4`。此字在 p5 原始镜像、两份样本中均为 0，`0x067E2308` 也写 0。该接口未切换系统睡眠锁或 RMII 电压域。

[推] 仅在 §1.3 的初始化和 §1.4 的注册前提都满足后，再分别核对 PHY link、netif flags 和地址。暂停业务时先停止收发并复读确认 down 已生效。确认目标 PHY 支持该睡眠位后，再单独验证睡眠、唤醒与重新协商。[未] PHY 实际断电能力、不同型号的寄存器语义、恢复延迟及整机功耗。不能把 `set_down` 当作关电。

<a id="eth-hal"></a>

### 4.4 Rust HAL 操作边界

- [核] 同步和异步均可用，不自动配置或注册。按 [HAL 指南](../hal/hal_api.md#rmii)，先在普通任务调用 [`net::eth::snapshot()`](../../crates/ec200a-hal/src/net/eth.rs)，核对解析槽和驱动指纹，双读固定 RAM，返回 enable、MDIO、PHY、EMAC 基址、初始化状态和注册字。它不解引用动态指针、不读 MMIO、不打开文件、无 AT 或注册副作用。所有主动调用须在已交接、开 IRQ 的任务中使用，禁止从中断、TCP/IP 回调中调用。
- [核] `EthNetif::take()` 取得单一 HAL 令牌，Drop 只归还令牌。`0x06856FE8` 分配 0xB4 B 总线对象，其 +0x20/+0x24/+0x28 指向 host、读回调、写回调。`0x06858684` 分配 0x44 B PHY 对象，+0 指回总线，+0x18 为 6，+0x2C 为 0，+0x38 缓存低 12 位 ID，`bus+0x30` 指回 PHY。`0x06856BD2` 置 `host+0x28` 为 1，完成 IRQ 170 等配置后才在 `0x06856C2A` 置 2。
- [核] HAL 仅在 enable=1、状态 2、对象位于[已知 DDR 窗口](memory_map.md)、对象关联和回调一致、EMAC 基址匹配、时钟字读回 `0x30003` 时发 MDIO 读。`probe()` 按 2、3、0、1 读取，返回完整 ID、BMCR、BMSR。单笔命令只在本核保存并屏蔽 IRQ 的区间内检查空闲、写 `0x8400 | (reg << 5)`、最多轮询 2048 次并取数据低 16 位，恢复 CPSR。不调用 OSLO，不写 PHY 寄存器。`read_interrupt_status()` 单独显式读 `0x13`，IRQ 171 的 `0x06858B74` 也依次测试该字 bit10、11、15、14、5。[推] BMSR 与中断状态读取可能消费锁存事件，不能当作完全被动采样。[未] 实板时钟读回、轮询余量、其他执行上下文对控制器的竞争和中断清除语义。
- [核] 先 `net::init()`，再显式 `register(mac, StaticIpv4)`。控制操作检查 TCP/IP 队列、`et` 签名、注册态、实读 ID `0x00000128` 及缓存值。#430 调用前复读就绪态，已有注册、空 PHY 和其他 ID 均拒绝。`ip_config()` 只读 RAM。`set_static`、`set_dns`、`set_up(bool)`、`dhcp`、`status`、`set_default` 分别封装静态地址、DNS、管理状态、DHCP、端口诊断和全局出口。`status` 走 #439，含 `0x13` 和原厂无超时轮询。路由只选唯一匹配且管理和链路位均置位的 ETH 或已知 WAN 槽，最多遍历 64 节点，切换后核对默认指针。
- [核] 上述同步控制与 HAL 的 AT 事务互斥，**不持有套接字锁等待**。[推] 须先停止并发业务，禁止外部 AT 或其他任务同时重配、删除对象、改 NV 或停 DHCP。令牌不能锁住 OSLO 自主行为。未提供 destroy、节点表、测速缓存或 PHY 省电写入接口。[未] 新板实际初始化、配置持久化、默认路由恢复和链路可达性见 §8。
- [核] [主机测试](../../tools/tests/eth_host.rs)、[ARM 契约](../../tools/tests/hal_contracts.rs)、[独立 ARM 镜像](../../tools/tests/eth_entry.rs) 覆盖守卫、超时、配置校验与链接。镜像保留控制入口地址供静态检查，正常路径不执行控制操作，已过 IRQ1、SDK1。[未] 这些检查不替代硬件验收。

---

## 5. 4G WAN ↔ LAN 的 NAT / 转发（OSLO 已内置）

| 项 | 地址/值 | 说明 | 级别 |
|---|---|---|---|
| per-netif NAT 位 | netif `flags`(`+0xD4`) bit **`0x4000`** | `netif_add_nat`(`0x066283E4`) 置 `0x4000`；`netif_remove_nat`(`0x066268F0`) `&=~0x4000`；日志 `netif_add_nat`/`netif_remove_nat` | [核] |
| 全局 `ipfwd` | `[0x06B34490]` 初值 **0**，getter `0x0658934E` | `0x066517FA` 在值为 0 时按入接口检查路径，非零时另查 `0x066467DC` | [核] |
| 全局 `usbpath` | `[0x6B34498]` 初值 1；getter `0x0658932E`；setter `0x06589324` | USB 数据路径；netif flags bit16 (`0x10000`) 选择该路径 | [核] |
| 全局 `wifipath` | `[0x6B34494]` 初值 1；getter `0x0658933E` | WiFi 路径；netif flags bit17 (`0x20000`) | [核] |
| 其它路径名 | `ltepath`(`0x6CB9974/5`)、`apppath`(`0x6B343FC`)、`lteul/ltedl/ip6path/rxflow/ulackopt`（`0x0658F36C` 名字表） | 路径/流控选择 | [核] |
| `lwip_mifi_flag` | `u8[0x06B52068]` 镜像初值 **0** | `quec_get_nat_flag`(`0x069F5516`)：0→NAT 开(1)；1→NAT 关(0) | [核] |
| p4 配置入口 | `quec_lwip_netif_pdp_config`(`0x06A58FDE`)、`quec_set_nat_flag`（串 `0x069F5AFC`） | 写 `[0x6B52068]`、调用 `0x6589324(0)`（`lwip set forward flag 0`）、按 PDP 配 netmask/gateway | [核] |
| AT 入口 | `AT+QCFG="nat",<0|1>`（`quectel_exec_qcfg_nat_cmd`，串 `0x06A2B948`）；`at*lwipctrl=switch,<item>,[0|1|255]`（help @`0x066E30E0`） | 运行期开关 NAT/路径 | [核] |

[核] 两份未启用 EMAC 的样本中 `ipfwd/wifipath/usbpath` 为 `0/1/1`，`u8[0x06B52068]` 为 1。全局模式、接口 NAT 位、各路径许可与默认路由需分别核对，详见[网络防火墙与转发](../net/net_firewall_abi.md)。[未] 尚无这块 RMII 板的有线网到 4G 转发实测，不能依据镜像初值或 RNDIS 验收承诺开机即可转发。

---

## 6. 低功耗 pm / autosleep / wakelock（Rust 调用方式与 D2 前提）

### 6.1 导出 API（p4，Thumb；`oslo_addr` 偶地址 +1 为函数指针）

| 地址 | 名称 | 签名 | 语义/返回 | 级别 |
|---|---|---|---|---|
| `0x06AB625E` | `ql_autosleep_enable` | `BOOL f(u32 enable)` | 读/写 `quec_sleep_condition_bit`(u16@`0x6B37EBA`) **bit3**；值变化时先改位，再按队列深度尝试通知；返回 1=失败、0=成功/无动作；**不是电源开关** | [核] |
| `0x06AB6440` | `ql_autosleep_enable_safty` | `int f(u32 enable)` | 写 `*(u8*)0x6BDF3A4=(enable!=0)` 后调 `sub_6AB628C` 求值（safty=0→`ql_autosleep_enable(0)`；safty≠0 且表空/无 `flags!=0` 节点→`enable(1)`；有节点 `flags!=0`→`enable(0)`）；**返回 `ql_autosleep_enable` 的结果：0=成功、1=失败**（`sub_6AB625E` 失败返回 1） | [核] |
| `0x06AB634C` | `ql_sleep_flags_create` | `int f(void **out, u32 key)` | 成功 0 且 `*out=node`；`out==NULL` → **1**（仍先 malloc 24 B，泄漏）；`sub_6AB62C8(node,key)` 求值失败可返回 **1** 且已插环。节点 24 B：`+0 key`、`+4 magic 0x514C504F`、`+8 next`、`+12 prev`、`+16 flags`、`+20 操作计数`；**不按 `*out` 查重**（环遍历 `CMP R5,R1` 比较的是常量 0 与节点指针，正常恒不命中）→ 每次调用都新建节点，重复 create 同一 `out` 会覆盖 `*out` 并泄漏旧节点（旧节点仍在环上、`count` 只增） | [核] |
| `0x06AB63A2` | `ql_sleep_flags_set` | `int f(void *hdr, u32 mask, u32 mode)` | `hdr==NULL`→1；**`mode∉{0,2}`→1**（只接受 0 和 2）；`hdr+4 != 0x514C504F`→2；否则 `sub_6AB6300`：`操作计数(hdr+20)++`；**`mode==0` → `flags(hdr+16) \|= mask`（置位=阻止休眠）；`mode==2` → `flags &= mask`（传 0 清全部）**；再 `sub_6AB628C` 求值并返回结果（0 正常 / 1 求值失败） | [核] |
| `0x06AB63E2` | `ql_sleep_flags_group_delete` | `int f(void *hdr)` | `hdr==NULL`→0（空操作）；`hdr+4 != magic`→**2**；否则摘环、`count--`、free 并返回求值结果（0 正常 / 1 失败） | [核] |
| `0x06AB6450` | `ql_power_down` | `void f(u32 mode)`（noreturn） | mode==0 直接掉电；mode!=0 先 AT CFUN0 + 1 s 再掉电（`0x683FE14`）；不可返回 | [核] |
| `0x06AB64A2` | `ql_power_reset` | `void f(void)`（noreturn） | 停外设/延时 ~1 s 后复位；不可返回 | [核] |
| `0x06AB64EC` | `ql_get_powerup_reason` | `int f(void)` | #93 读 `0x06B215C8…CB` 的启动缓存，见[判因顺序](#boot-reason) | [核] |
| `0x06AB655E` | `ql_get_powerdown_reason` | `int f(void)` | #94 读 `0x06B215C9/CA`，表示上次关机原因 | [核] |
| `0x06AB65C4` | `ql_set_AXI_in_idle` | `void f(u32 v)` | `*(u8*)0x6B32CC7=v`（唯一写者） | [核] |
| `0x06AB6340` | 内部 `sub_6AB6340` | `int f(void)` | 启动时清 wakelock 表 + 建 mutex（`quecMain` 调用） | [核] |
| `0x06ADA970` | `ql_usb_get_connect_state` | `int f(void)` | thunk→`0x69F5A0E`：懒建 mutex `0x6B37E7C`（失败打 `"[USB Detect2]create mutex failed."` 返回 **-1**），读 `0x6B37E78`；**0=未连接 / 1=已连接**（setter `sub_69F64D0` 的 p3 调用点 `0x067CF72A`/`0x067CF778` 分别传 1/0） | [核] |
| `0x06ADA974` | `ql_usbdect_register_cb` | `int f(int (*cb)(int state))` | thunk→`0x69F5A42`：槽 `0x6B37E74` 非 0 或 `cb==NULL` → **-1**；否则存槽 → **0**；**只允许 1 个回调**；回调 `int cb(int state)`（setter `return slot(state)` 透传返回值） | [核] |
| `0x06ADA978` | `ql_usbdect_unregister_cb` | `int f(void)` | thunk→`0x69F5A56`：`0x6B37E74=0`；返回 **0** | [核] |
| `0x06A5465A` | `ql_eint_enable_wakeup` | `int f(u32 gpio, u32 flag)` | `gpio>=0x81`→日志+-1；否则 `0x6765A20(gpio)`+`0x676582A(gpio,flag)`；返回 0 | [核] |
| `0x06A5468A` | `ql_eint_disable_wakeup` | `int f(u32 gpio)` | `gpio<0x81` → `0x6765A20(gpio)`+`0x676599C(gpio,3)`、返回 **0**；`gpio>=0x81` → 日志 + **-1** | [核] |
| `0x06ADA2F6/364/390` | `ql_machine_wdt_init/feed/stop` | `int f(const int32_t cfg[3])`/`int f(void)`/`int f(void)` | 软件看门狗，配置指针指向保留字、重装秒数、初始秒数。停止异步完成，见 [外设文档第 3.7 节](../hal/pinout_periph.md) | [核] |
| `0x06AB659C` | `ql_get_battery_vol` | `u32 f(void)` | 电池电压 mv（`(6450*ADC(104))>>12`） | [核] |

> `ql_autosleep_enable`（0x06AB625E）与 `ql_sleep_flags_*` 的导出是**直接可调**的；`wakelock_*`/`create_wakelock`
> **不是 OSLO 导出**（那是 app `pm` 模块的 32 槽表封装，见 §6.2），纯 Rust 不应也无法直接调用。
> `ql_sleep_flags_create` 的节点由 OSLO 堆分配（`0x68092C2`），Rust 只需保存 `*out` 拿到的句柄指针（`set/delete`
> 的 `hdr` 就是它，不是 `&out`）。[核] create、set、delete 与匿名 #89 调
> `0x06AB624A/6256` 请求/释放 mutex `0x06BDF3B4`。`ql_autosleep_enable_safty` 直接求值，未取该锁。
>
> **外设 release 缺口**：OSLO 的 474 项静态导出里**没有** `ql_spi_release`/`ql_spi_close`/`ql_spi_deinit`/
> `ql_i2c_release`/`ql_i2c_close`/`ql_i2c_deinit`（名哈希扫描无条目、p0..p5 无对应字符串；
> SPI 导出只有 `ql_spi_init/write/read/write_read`，I2C 只有 `ql_i2c_init/write/read/write_ext/read_ext_delay`；
> 带 `deinit` 的只有 `ql_gpio_deinit`/`ql_adc_deinit`）。app 的 `SPI.close()`（`0x735D158`→`0x73922B0`）与
> `I2C.close()`（`0x735D310`）也只做表查找、不调 OSLO。因此 HAL 的 `release()` 只能是**软件状态复位**
> （清句柄/标记未初始化），需要重新使用时再调一次对应 `ql_*_init`；不能声称释放了 OSLO 内部资源。

### 6.2 自动休眠的条件

[核] 原厂 APP 的 `pm.create_wakelock` 使用自己的 32 槽表。OSLO 的 `ql_sleep_flags_*` 使用另一张环表。
`ql_autosleep_enable_safty` 对环表求值，经 `ql_autosleep_enable` 更新 `0x06B37EBA` bit3。
`0x069F7A52..0x069F7A78` 检查全部七位，任一置位都会阻止放行。通过时写 `0x06B32CC5=1`。
`0x067B9AE0..0x067B9AF0` 在系统未放行或 `0x067CDA46` 非零时把候选深度 3 降为 1。

[核] `emac_init_task` 及 EMAC 事件路径经 `0x067E2270` 置 `0x06B33FB0`，工作循环在 `0x067E240A` 清它。
这个字节参与上述汇总，影响 bit1 和 p3 的深度选择。USB busy 同时影响 bit1 和 bit6。
[未] PHY 链路空闲时是否实际进入 D2、进出时延及是否丢首包。D2、蜂窝 DRX 和 PSM 需分别验证。

### 6.3 Rust 使用顺序

[推] 初始化期间先禁止自动休眠，再取得 `Pm::sleep_lock`，随后按需放开总开关。业务期间保留 guard，
确认传输结束后在普通任务中释放。[核] HAL 的 `SleepLockGuard`（兼容名 `SleepLock`）与总开关共用任务互斥量。
`set(node,1,0)` 阻睡，`release` 或 Drop 经 `set(node,0,2)` 清位再 delete。不能绕过 HAL 直接并发改环，禁止在 IRQ 屏蔽时操作。
`Pm::snapshot` 只校验指纹并读取标量。`periph_demo` 的 `PM` 不建锁、不改位、不触发重新求值。

[核] `ql_usb_get_connect_state` 只报告连接，插拔回调只有一个槽。手册第 3.2 节要求允许睡眠、
唤醒输入处于非唤醒态且 USB 主机挂起或单独断 VBUS。USB 自身有唤醒路径。
完整调用链、串口窗口、队列载荷、时钟补偿及验收方法见[低功耗报告](../hal/power_and_onchip_periph.md)。

<a id="boot-reason"></a>

### 6.4 整机开机和复位原因

[核] [`pm::boot_reason()`](../../crates/ec200a-hal/src/pm.rs) 先核对 [11 个对齐字](../../crates/ec200a-sys/src/addr.rs)（六个指令采样、四个字面量和 resolver 槽）。任一不符立即返回 `SnapshotError::Unsupported`。匹配时只调用一次 `sys::power_on_reason()`，再将已有分类转换为 `pm::BootReason`，保留未知值的全部 32 位。**仅表示整机开机或复位原因，不代表 D2 唤醒源。**

[核] #93 的 Thumb 代码区间为 `[0x06AB64EC,0x06AB655E)`。逐条跟踪前向分支，最长路径 26 条指令，保存 r4 和 LR 占 8 B。除自身栈外，仅读取指令、字面量和最多四个状态字节，无调用、循环、锁、关中断、清标志或 NV 操作。令 A、B、C、D 依次表示 `0x06B215C8…CB`，按下表由上至下取首次命中项。各位从 0 起算，含义与[原厂 Power 表](qpy_onchip_abi.md#51-电源状态和动作)对照。

| [核] 条件 | OSLO 返回值与 HAL 分类 |
|---|---|
| A.bit1 | B=C=0 且 D.bit7 时为 2 `Reset`，其他为 1 `PowerKey` |
| A.bit6 | B=4、C=0 且 A.bit5 时为 2 `Reset`，其他为 6 `Vbus` |
| A.bit5 且 C=0 且 B 为 0 或 4 | 2 `Reset` |
| A.bit3 | 3 `Vbat` |
| A.bit4 | 4 `Rtc` |
| A.bit5 | 5 `WatchdogOrException`，不能细分 |
| 均未命中 | 0 `Unknown(0)`。本版没有返回 7…9 的分支，未知码保留为 `Unknown(u32)` |

[核] 两份既有 DDR 样本的 11 个指纹字均匹配，A…D 依次为 `20 00 00 00`（十六进制），代入上述顺序均为 2。相邻 #94 是独立叶函数，按 B 和 C 归一上次关机原因，#92 则主动复位。查询不触发这两条路径。[未] 尚未逐项覆盖供电事件，单个归一值不能还原多种供电事件的先后次序。DRX、频段和 SIMDET 走共享 AT 通道，限制见[导出清单](oslo_inventory.md#radio-queries)。

<a id="soak-reset"></a>

#### 旧板受控复位对照

[核] 2026-12-30，EC200A-CNHA 旧板、BETA0905、`453cdfc` 的 HAL 和仓库外同步固件 `SOAKLAB-1`。各项分别经 Port3 在 30 s 内另发确认行，启动时不自动注入。每次重连均核对 `VER` 的版本和空闲状态，先读 `pm::boot_reason()`，再读 `sys::power_on_reason().raw()`。下列秒数从主机发出确认行算起，最后一列单独计算 Port3 消失到首次 `PONG` 的间隔。包含 USB 枚举、轮询与重连延迟。

| [核] 各一次 | #93 原码与枚举 | Port3 消失 | 再枚举 | 首次 PONG | 消失至 PONG |
|---|---|---:|---:|---:|---:|
| 破坏测试槽后显式 #92 | 2 `Reset` | 2.172 | 11.578 | 13.578 | 11.406 |
| Rust Panic，记录后进入 BKPT 循环 | 2 `Reset` | 3.922 | 12.422 | 13.860 | 9.938 |
| 5 s 软件 WDT，启动后不喂狗 | 2 `Reset` | 6.812 | 16.265 | 19.094 | 12.282 |

[核] 第一项在输出后等 300 ms 才调用 #92。Panic 在提示后等 100 ms 再触发。Panic 和 WDT 两项均自行恢复，探针没有补发 #92 或外部复位。WDT 保持句柄存活，每 250 ms 输出一次，末条设备计时 6,500 ms，主机在 6.531 s 收到。[未] 不能由端口消失时刻反推看门狗内部判超的精确时刻。软件 WDT 依赖调度，未覆盖硬件 WDT、完全失调度、断电或多轮恢复可靠性。

[推] 故障告警不能只筛选 5，也不能把上次已消费的 [Panic 摘要](../hal/roadmap_and_gaps.md#soak-nv)归因于本次复位。结合本次转存结果、应用心跳和独立复位意图判因。

---

## 7. Flash：FS_U/FS_B、ql_norflash 与 0x8F0000..0xE70000 占用

### 7.1 `ql_norflash_do_*`（p4 veneer → p3 真身）

```c
/* p4: 0x06AB6638 / 0x06AB663E / 0x06AB6644 / 0x06AB664A
   p3: 0x067E7606 / 0x067E7670 / 0x067E76FA / 0x067E79BC */
int ql_norflash_do_read (u32 addr, void *buf, u32 len);
int ql_norflash_do_write(u32 addr, const void *buf, u32 len);
int ql_norflash_do_erase(u32 addr, u32 len);
int ql_norflash_do_erase_4k(u32 addr, u32 len);
```

* [核] 上表按 AAPCS32 的有效输入记录。p4 的 #335、#336 将 `r3` 清零，#337、#338 将 `r2` 清零，然后跳到 p3。地址为绝对 Flash 偏移。下层有全局 OSA 信号量等待。#338 经 `0x067E02B0` 按 4 KiB 向上取整。[未] 不假定 #337 固定使用 64 KiB 擦除。
* [核] #336、#337 调用 `0x067E757E` 检查 `addr` 和 `addr + len`。按 `0x067CD6BC` 初始化的分区表 `P = 0x06C95A40`，依次取 `P+0/+0xF4/+8/+0x10/+0x34`，对应闭区间 TIMH `0x000000…0x01FFFF`、LOGO `0x050000…0x05FFFF`、OSLO `0x060000…0x66FFFF`、GRBI `0x7D0000…0x8DFFFF`、RFBN `0x8E0000…0x8EFFFF`。拒绝路径也可返回 0，单看返回值不能确认写入。
* [未] 未核实 #338 有相同检查，不能将端点检查视为完整区间保护或硬件写保护。HAL 不开放裸擦写。
* 擦除记录区 `0xF00000`（64 KB，`Quec_FlashEraseRecord_step1` @`0x06A66FB0`，魔数 `0x54F7D60E`）记录对
  5 个窗口的擦除（记账回读校验窗口：`[0xAA0000,0xACFFFF]`、`[0xAD0000,0xE6FFFF]`、`[0xF80000,0xFBFFFF]`、
  `[0xA90000,0xA9FFFF]`、`[0xF60000,0xF70000]`）；**这些是记账校验窗口，不是保护闸门**。

### 7.2 FS_U / FS_B 的 littlefs 1.1 盘面与 FDI 文件 API

| | FS_U（`customer_fs.bin`） | FS_B（`customer_backup_fs.bin`） |
|---|---|---|
| Flash | `0x00670000..0x00720000` | `0x00720000..0x00790000` |
| 大小 | 720,896 = `0xB0000` | 458,752 = `0x70000` |
| superblock | `block_size=0x1000`、`block_count=176`、magic `"littlefs"` @+0x28 | `block_size=0x1000`、`block_count=112`、magic `"littlefs"` |
| [核] §7.1 所列端点检查 | 不含 FS_U | 不含 FS_B |

* 访问 API（`ql_fopen` 家族 8 个）：p4 导出全是 4 B `b.w` thunk，真身在 p3 `\softutil\softutil\src\FatwkSysWrapper.c`
  （`FDI_*`）→ `sub_67Exxxx`（FDI 层：FAT 风格 dirent/attrib/sector/cluster 元数据）：

  ```c
  /* p4 thunk → p3 真身（代码偶地址） */
  u16 ql_fopen (const char *path, const char *mode);              /* 0x06AD9BE0 → 0x06809A5C */
  int ql_fclose(u16 fp);                                          /* 0x06AD9BE4 → 0x06809C10 */
  int ql_fread (void *buf, u32 size, u32 count, u16 fp);          /* 0x06AD9BE8 → 0x06809E66 */
  int ql_fwrite(const void *buf, u32 size, u32 count, u16 fp);    /* 0x06AD9BEC → 0x0680A010 */
  int ql_fseek (u16 fp, s32 offset, int whence);                  /* 0x06AD9BF0 → 0x0680A3D4 */
  int ql_remove(const char *path);                                /* 0x06AD9BF4 → 0x0680A962 */
  int ql_rename(const char *from, const char *to);                /* 0x06AD9BF8 → 0x0680AA4A */
  int ql_stat  (const char *path, u32 st[3]);                     /* 0x06AD9BFC → 0x0680AB32 */
  ```

  **返回**：`ql_fopen` 成功 `(u16)(hFileID+1)` ∈ 1..8、失败 0；`ql_fclose`/`ql_remove`/`ql_rename` 0 成功、-1 失败；
  `ql_fread`/`ql_fwrite` **返回元素数**（字节数 / size；失败 0；`size==0` 的 write 直接 0）；`ql_fseek` **0 成功 /
  -1 失败、不返回新位置**；`ql_stat` 0 成功 / <0 错误（未挂载 -18）。
* 句柄：FD 表 `0x6CA1A30`，44 B/项 × **8 项**（`NextFreeHandle` `0x067E31F8` 扫 0..7，满 → -12）；`ql_fopen` 返回
  `idx+1` ∈ 1..8，0 恒为失败；其余调用的 `fp` 是 u16，内部取 `(u16)(fp-1)`。
* `ql_fopen` mode：`len ∈ {2,3}`；**`mode[1] ∈ {'b','B'}`（必须）**；`mode[0] ∈ {r,w,a,q,R,W,A,Q}`；`mode[2] ∈ {'+','\0'}`。
  合法写法只有 `rb/wb/ab/qb` 与 `rb+/wb+/ab+/qb+`（`"r+b"`/`"r+"` 非法）；内部 flag：`r`=1、`r+`=2、`w`/`w+`=82、
  `a`/`a+`=26、`q`/`q+`=18。
* 路径：**根目录扁平名，不含 `/`、`\`**（`"ec200a/cfg.bin"` 会被拒）。`sub_68099EE` 只改写 `www\`/`WWW\` 前缀
  （`www\a\b` → `www_a_b`，`\`→`_`；特例 `Settings_preferences.xml`）；`ql_fopen` 再用 `sub_680999C` 校验：
  非空、`strlen ≤ 0x80`、且不含 `? * \ /`（`0x06809CF8` 的 `"?*\\/"`；首字符为分隔符时先跳过）。因 128 B 缓冲
  先 strcpy 后校验 → 路径请 ≤127 字符。OSLO 全镜像无 `"U:/"`/`"B:/"` 盘符；`ql_stat` 只做 `www\` 归一化不跑校验；
  `ql_remove`/`ql_rename` 两者都不做。
* `ql_fseek` whence = 0/1/2 = SET/CUR/END；内部位置 = `off+4` / `off+cur` / `off+4+size`（FDI 文件前有 4 B 前缀），
  允许范围 `0..size`；错误位 6。
* `ql_stat` 输出 **12 B**：`st[0]`=attrib（`0x10`=目录、`0x20`=归档/普通文件）、`st[1]`=**st_size（字节）**、
  `st[2]`=time（dirent `+0x0C/+0x10/+0x14` 的 dword 直读）；`out` 不能传 NULL，只写这 12 B。
* **没有 `ql_ftell`**：474 项导出表名哈希扫描 `ql_ftell/ql_tell/ql_fgetpos/ql_fstat/ql_fsize/ql_stat_size` 全无条目；
  p0..p5 无 `"ftell"` 字符串；`ql_symbols.csv` 也无。**且 `ql_fseek(fp,0,SEEK_CUR)` 成功只返回 0，不能当 ftell**。
  替代：大小用 `ql_stat` 的 `st[1]`；当前位置只能 Rust 自己记账（累计 `ql_fread`/`ql_fwrite` 返回值×size，seek 后按
  offset 重置）——或读内部 FD 表（`0x6CA1A30+44*(fp-1)+0x20` 绝对位置含 4 B 前缀、`+0x24` 大小，[推] 非导出）。
* app 侧现状：app 的 `ql_*` 懒绑定表 FS 家族只有 `ql_fopen`/`ql_fclose`/`ql_fwrite`（无 `ql_fread/ql_fseek/ql_stat/ql_remove/ql_rename`）；
  app 自带 littlefs（`littlefs/lfs1.c`）与 `seek`/`tell` qstr → MicroPython 文件对象不走 OSLO `ql_fopen` 家族 [推]。
* [核] 原包两卷头的版本字段是 `0x00010001`。FDI 用 FAT 风格元数据（dirent、attrib、StartCluster、sector），扇区基址是 `0xAD0000`，与上述两卷不同。见[存储路径](fota_abi.md#ota-storage)。
* [核] `ql_fat_*` 共 19 项（#63…81），是单独的 FAT 路径，可到 SDIO 控制器。`ql_fat_device_type_switch` 能触发控制器重初始化，不用于识别 FDI 卷。
* `quectel_nv_fat_*` = NVM 文件 API（`file_is_exist` `0x06A62078`、`write_file` `0x06A6208A`、`read_file` `0x06A622E2`、
  `delete_file` `0x06A628CE`）：
  [核] 文件经 FDI 访问，格式 `[16 B 头][data]`，头 `{1, ?, crc32(data), len|0x55000000}`。读取校验 CRC32 和长度，写前比对相同则跳过。[实板差分升级](fota_abi.md#ab-board)保留了一条哨兵。[未] 物理块映射及其他记录的保留策略。

<a id="fdi-space"></a>

#### FDI 剩余空间查询边界

[核] #55…62 覆盖文件操作，#62 查单文件时以 `0x0680AC54 → 0x067E2EA8` 读取目录项。#444…447 管 NV 文件。核对 [475 项导出](oslo_exports.csv) 和容量相关的内部调用后，未找到能安全返回 FDI 卷剩余量与总量的导出。

| 路径 | [核] 对照结果 |
|---|---|
| #74、#75 | 均转向另一套 FAT 的 `0x0680ED96`，扫描可能修改卷状态并触发脏扇区写回，见[底层路径](oslo_inventory.md#fat-space)。不调用这组接口或 #81 探测空间 |
| FDI 内部剩余量 | `0x0680AD74` 在 `0x0680AD7E` 向 `0x0680AE54` 传 `([0x06B21848], −1, 0)`。正常等待路径经 `0x0675F088` 保留 −1，进入 `0x068483D0 → 0x06838720`，与 #62 共用信号量。获得后 `0x0680AD94 → 0x067E2BB4 → 0x0685A998`，最后在 `0x0680AD9E` 释放。无硬时限 |
| 逐簇扫描 | `0x0685A998` 从簇号 2 起扫描到当前卷的排他上限。逐项调 `0x0685A36A`，遇 −2 计一个空闲簇，结果乘每簇扇区数再左移 9 位。分支可至 `0x0685C9AA → 0x0685C91E`，在 `0x0685C95C…66` 写全局扇区缓冲指针及当前卷、扇区号。内部 `quec_ufs_storage_freespace_get`（`0x06A93674`）直接走 `0x067E2BB4`，未见同一锁保护 |
| 分区总量 | `0x0680ADB8` 对分区表 `P=0x06C95A40` 的 `+0x58/+0x5C` 两端点算末减首加 1。`0x06A93D5A` 的内部信息查询则直接相减，少算 1 字节。两者均未扣除卷开销，后者另调上述簇扫描 |

[核] 两份 DDR 样本中，FDI 均已挂载，端点为 `0xAD0000…0xE6FFFF`，物理窗口长 3,801,088 B。卷索引 `[0x06B51BD9]=0`，`[0x06B51C18]=8` 扇区/簇，`[0x06B51C28]=920`。即使扫描的 918 个簇全部空闲，也只得到 3,760,128 B。**这个算术上限不能当成设备当前可用空间。**

[推] 不开放 `Fs::space_info()`。绕开锁会与 OSLO 争用全局扇区缓冲，关中断遍历会干扰实时任务。业务需限制暂存量、处理短写及关闭错误，完整回读确认后再进入提交阶段。[未] 剩余可用字节、卷元数据开销及其他任务新增占用。

### 7.3 分区表与 0x8F0000..0xE70000 占用

**FBF/BLF 权威镜像表（13 条 check32 全部复算 MATCH）**：

| 镜像 | 起始 | 结束(erase) | 大小 | 类型 |
|---|---|---|---|---|
| TIMH | `0x000000` | `0x018698` | 0x18698 | RAW |
| RBLI / RBLR / LOGO | `0x030000` / `0x040000` / `0x050000` | 各 0x10000 | 0x10000 | RAW |
| **OSLO** | `0x060000` | `0x670000` | 0x610000 | LZMA |
| **FS_U** | `0x670000` | `0x720000` | 0xB0000 | RAW(littlefs) |
| **FS_B** | `0x720000` | `0x790000` | 0x70000 | RAW(littlefs) |
| WIFI / CALW | `0x790000` / `0x7C0000` | `0x7C0000` / `0x7D0000` | 0x30000 / 0x10000 | RAW |
| GRBI / RFBN | `0x7D0000` / `0x8E0000` | `0x8E0000` / `0x8F0000` | 0x110000 / 0x10000 | LZMA |
| **空隙（非空闲！）** | **`0x8F0000`** | **`0xE70000`** | 0x580000 | 保留数据页 + OSLO 分区 |
| APP（本仓库窗口） | `0xE70000` | `0xF00000` | 0x90000 | LZMA |
| 擦除记录区 | `0xF00000` | `0xF10000` | 0x10000 | RAW |
| UPTE | `0xF10000` | `0xF40000` | 0x30000 | RAW |
| 尾部/保留 | `0xF40000` | `0x1000000` | — | — |

* OSLO 分区结构体 `0x06C95A40`（`sub_67CD6BC`）把 `0x8F0000..0xE6FFFF` 登记为 4 个子段：
  `0x8F0000..0xA8FFFF`、`0xA90000..0xA9FFFF`、`0xAA0000..0xACFFFF`、`0xAD0000..0xE6FFFF`（约 5.5 MB）。
* p4 描述表 `0x06AFA002`（27 行、步长 0x20）：`+0x00`=flash 起始、`+0x04` 高 16 位=size；**9 行落在空隙**：

| flash 起始 | size | 结束 | 行 VMA | 说明 |
|---|---|---|---|---|
| `0x008F0000` | 0x20BE | `0x008F20BE` | `0x06AFA0A2` | 保留数据页 |
| `0x00920000` | 0x1C2C | `0x00921C2C` | `0x06AFA342` | 保留数据页 |
| `0x00930000` | 0x209C | `0x0093209C` | `0x06AFA322` | 保留数据页 |
| `0x00940000` | 0x1F48 | `0x00941F48` | `0x06AFA262` | 保留数据页 |
| `0x00950000` | 0x1DB2 | `0x00951DB2` | `0x06AFA282` | 保留数据页 |
| `0x00AC0000` | 0x19FF | `0x00AC19FF` | `0x06AFA1E2` | 保留数据页 |
| `0x00AD0000` | 0x1267 | `0x00AD1267` | `0x06AFA202` | 保留数据页 |
| **`0x00B60000`** | **0x1720** | `0x00B61720` | `0x06AFA222` | **TRFU** |
| `0x00B70000` | 0x0F88 | `0x00B70F88` | `0x06AFA242` | 保留数据页 |

* 其余 18 行：16 行为 RAM 侧地址（`0xC0330000..0xC0AA0000`）+ `0x008E0000`（RFBN）+ 终止行。字段 `+0x08/+0x0C`
  语义未证实（[未]）；该表是否字面意义 NVM 表为 [推]（地址与 BLF TRFU 完全一致，紧邻 DFOTA 代码）。
* [核] BLF 的 `[Reserved_Data]`、FBF TIM OPTION 的 `UFRT`（启用、地址 `0x00B60000`、标志 `0x54524657`）与 p4 的 TRFU 描述项一致。9 项长度不一，多项超过一页。[未] 不能仅凭描述表判断实际写入内容。
* [核] `0x067CD6EE` 的存储带基址回写。按原始 `P` 计算，#105 在 `0x06A90BF2` 读取 `P+0x10C`，两份既有快照均为 `0xF50000`，与 updater 读取 `ASROTA-F` 的偏移一致。后两页含 `WFRT` 及页末 XOR32。详见 [FOTA 核查](fota_abi.md)。

### 7.4 禁止裸擦写的区域

[推] 下列范围按左闭右开列举。表外空隙也未获分配授权。

| 区间 | 理由 |
|---|---|
| `0x000000..0x020000` | TIMH 及其保留空间，含 OPTION/TRFU/HTFX |
| `0x030000..0x060000` | RBLI/RBLR/LOGO |
| `0x060000..0x670000` | OSLO |
| `0x670000..0x720000`、`0x720000..0x790000` | FS_U、FS_B 文件系统 |
| `0x790000..0x7D0000` | WIFI、CALW |
| `0x7D0000..0x8F0000` | GRBI、RFBN |
| `0x8F0000..0xE70000` | OSLO 分区及 9 项保留数据，含 TRFU |
| `0xE70000..0xF00000` | APP |
| `0xF00000..0xF10000` | 擦除记录区 |
| `0xF10000..0xF40000` | UPTE |
| `0xF40000..0x1000000` | 尾部保留区，含 `[0xF50000,0xF53000)` 升级参数及其他记账窗口 |

[推] 业务配置优先走 `NvStoreV2` 的 A/B 文件与回读校验。先删除目标再重命名临时文件会留下目标缺失窗口。[未] 任一文件方案的实际断电恢复与跨升级保留均须单独验证。

---

<a id="rmii-bom"></a>

## 8. RMII 首板器件清单与验收顺序

### 8.1 原理图和采购复核

| 器件或网络 | [推] 首板方案 | [未] 定料或投板前须确认 |
|---|---|---|
| 百兆 PHY 与绑带电阻 | 优先评估满足 §2 的 YT8512H。按器件表将 PHYAD 各位绑为 0，选 RMII 模式，预留上下拉电阻焊位 | 订货号、封装、修订、寄存器 2/3 实值、各绑带极性和阻值、复位释放时的采样窗口、LED 或其他复用负载的影响 |
| PHY VDDIO、稳压及隔离 | 选支持 3.3 V IO 的型号，VDDIO 按器件手册单独供电并去耦。预留可选供电及隔离，避免未上电侧被驱动 | 模组各组实际电平、PM802 LDO4 码表、WLAN 共用关系、PHY 内核电源与 VDDIO 先后次序、双向 VIH/VIL 和 VOH/VOL 裕量 |
| 晶体或有源时钟 | 若 PHY 支持，配 25 MHz 晶体和负载电容，由 PHY 向 75 输出 50 MHz。可预留外部 50 MHz 有源振荡器同时供两端，时钟源互斥装配 | 晶体负载、频差、起振时间、时钟模式绑带、`0x4001[5:4]` 含义、复位前后输出时机、占空比与抖动。禁止两路输出并驱 |
| 119 复位缓冲 | 用支持断电隔离的同相缓冲或 1.8 V → PHY IO 域转换器。检查 OE 默认态，PHY 侧默认保持复位，隔离 PHY 侧上拉。避免单管反相或把 3.3 V 上拉带回模组 | PHY 内部上拉、最小低脉宽、释放门限、时钟稳定时间和上电反灌 |
| 120 中断、121/122 管理线 | 接出 INT、MDIO、MDC 测试点。按器件 IO 类型为 INT、MDIO 分别预留可选上拉 | 中断电气类型和极性、管理线电压、MDIO 电阻及上升时间、MDC 频率、读状态是否清中断 |
| 线侧器件 | 按最终 PHY 参考设计选磁性器件、RJ45、端接和 ESD 保护 | 变比、中心抽头、偏置、隔离耐压、浪涌和 EMC 指标。模组 RMII 手册不覆盖 PHY 到网线侧设计 |

### 8.2 实板最小验收

1. [推] 核实启动配置及持久化授权。关闭或状态不明时先只读确认 §1.3 的状态，不试调 #430。首次上电检查 119 无提前上拉，示波器同时记录供电、复位、75 时钟和 MDC 首次访问，分别量出模组侧和 PHY 侧电平。
2. [推] 在明确启用的板上被动解码 MDIO，核 PHYAD=0、reg2/3、扩展配置、协商和 IRQ 171。验证冷启动、无网线启动、插拔、掉链恢复，并确认 62 没有与外部电路争用。
3. [推] 在隔离 LAN 验证注册、静态地址、实际双向收发和 up/down 回执。分别核对 4G/RNDIS 默认路由与 NAT，测 PHY 睡眠和系统 D2 的电流、时延及首包。软件分阶段验收见 [HAL 路线图](../hal/roadmap_and_gaps.md#rmii-和-phy)。

---

## 9. 未决项

1. [未] §8 的具体器件和电气时序，启动配置缺失时的板型差异、任务就绪判定、重复注册及真实链路行为。
2. [未] `set_defult_network_card` 在 profile 绑定失败时的行为、`node_list` 各字段语义及有线网与 4G/RNDIS 共存时的路由恢复。
3. [未] 允许自动休眠后至真正进入 D2 的时延、PHY 转发对 D2 驻留和蜂窝 DRX 的实际影响。
4. [未] 不同主机挂起策略下 USB remote wakeup、RNDIS 首包与复枚举行为。
5. [未] 9 个保留项的实际内容、FS 文件 `name_max`、`Quec_FlashEraseRecord` 的 `X` 与块号换算关系、描述表 `+0x08/+0x0C` 字段语义。
6. [未] FDI 实际剩余容量、文件到物理块的映射及 `*.nvm` 实际归属，见[容量查询边界](#fdi-space)。

---

## 10. 证据索引

[核] RMII 指令地址按只读归档 `../ec200a_fw/oslo/oslo_p0.bin` 至 `oslo_p5.bin` 定位。两份样本只读 `tools/scratch/{real_ramdump_20261227,rust_ramdump_20261227}/com_DDR_RW.bin`，DDR 基址 `0x06000000`。下表的临时文件均在已忽略的 `tools/scratch/`，归档和仓库内表格另列路径。

| 主题 | 汇总（草稿） | 脚本/原始输出 |
|---|---|---|
| 以太网/PHY | `eth_eth_findings.md` | `eth_eth_*.py`、`eth_eth_*.out.txt`（p2/p3/p4 扫描、PHY ID/ext-reg、netif、NAT、hw、PM 交叉）；外部参考 `_motorcomm.c` |
| 低功耗 | `eth_pm_findings.md` | `eth_pm_s*.py`、`eth_pm_s*.out.txt` |
| Flash | `eth_flash_findings.md` | `eth_flash_*.py`、`eth_flash_*.out.txt`（FBF/LFS/描述表/闸门/DFOTA/NVM） |
| ABI 复核（FS/SPI-I2C release/PM/UART-GPIO） | `abi_verify_findings.md` | `abi_verify_*.py`、`abi_verify_*.out.txt`（导出表名哈希扫描、p3/p4 反编译反汇编、路径校验、FD 表/stat 布局、UART dcb/cb） |
| 归档依据 | `../ec200a_fw/{REPORT.md,REPACK_FORENSICS.md,QL_SYMBOLS.md,modules_full.txt,docs/Quectel_EC200A系列_QuecOpen_硬件设计手册_V1.2-1.txt}` | 只读引用 |
| 导出/符号表 | `docs/abi/oslo_exports.csv`、`docs/abi/ql_symbols.csv` | `yt8512h_*` 13 项、`low_power`/`flash_fs` 各接口 |
