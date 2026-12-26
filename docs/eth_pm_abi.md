# 以太网 RMII/YT8512H、低功耗 pm/autosleep 与 Flash 安全区 ABI 调研（BETA0002 / BETA0905）

> **状态**：低功耗 pm 与 Flash 文件 API（FS_U/FS_B）已落盘为 FFI（`crates/ec200a-sys/src/addr.rs` +
> `ffi.rs`）与 HAL（`ec200a_hal` 的 `periph` feature：`pm`/`fs`），并由 `apps/periph_demo` 验证；
> **以太网 RMII/PHY 仍未接 FFI**（等硬件方案确定）。归档只读，未做任何修改。
>
> * 底座：**BETA0002 / BETA0905**（FBF `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin` = 9,534,100 B）；
>   平台 ASR1803S / ARMv7-R。
> * 方法：只读归档 `../ec200a_fw/` 的 OSLO 段/APP 反汇编副本 + `tools/ida_eval.py`（ida-mcp headless/idalib）
>   + 镜像字节解析 + BLF/FBF 表项。IDA 副本：`tools/scratch/eth_ida/{app.dec, oslo_p2..p5.bin}`；
>   脚本/原始输出：`tools/scratch/eth_eth_*.py|out.txt`、`eth_pm_*`、`eth_flash_*`；
>   证据汇总（草稿）：`tools/scratch/eth_eth_findings.md`、`eth_pm_findings.md`、`eth_flash_findings.md`。
>   ABI 复核（`ql_fopen` 家族 / SPI-I2C release / PM / GPIO-EINT-UART）：IDA 副本 `tools/scratch/abi_ida/`，
>   脚本/输出 `tools/scratch/abi_verify_*.py|out.txt`，汇总 `tools/scratch/abi_verify_findings.md`。
> * 地址约定：除非特别注明，给**代码偶地址**；Thumb 函数指针 = 偶地址 `| 1`（`docs/oslo_exports.csv` 的 `fn` 即奇地址）。
>   OSLO 段基址：p2=`0x06570000`（lwIP）、p3=`0x06720000`（EMAC/PHY 驱动 + 文件系统/Flash 底层）、
>   p4=`0x069F0000`（`ql_*`/`yt8512h_*` 胶水）、p5=`0x06B02F58`（数据/BSS）；APP=`0x07330000`。
> * 证据等级：**[核]** 反汇编/反编译/字节或表项直接读到；**[推]** 由已核对事实/外部资料推断；**[未]** 静态未确认或未上电验证。
> * 关联主题：`docs/memory_map.md`（Flash/RAM 布局）、`docs/boot_abi.md`（OSLO 交接/RTOS）、
>   `docs/net_abi.md`（4G/lwIP）、`docs/oslo_exports.csv` + `docs/oslo_exports.md`、`docs/ql_symbols.csv`。

---

## 0. 决策速查

### 0.1 以太网 / PHY 选型（硬件先看这里）

| # | 结论 | 级别 |
|---|---|---|
| 1 | **整套 RMII/EMAC/PHY 驱动在 p3**（`0x06855340..0x06859xxx`，`emac.c`/`emac_if.c`/PHY 层）；p4 的 13 个 `yt8512h_ethnetif_*` 只是薄 API/胶水；`emac` 的 pinmux/时钟/复位/IO 电压全是 `emac_init`（`0x06856FE8`）私有写寄存器，**OSLO 没有任何 RMII pinmux/时钟导出**。 | [核] |
| 2 | **PHY ID 是硬门限**：驱动读完整 ID（reg2<<16\|reg3），只把低 12 位存 `emac+0x38`；`eth_phy_startup`（`0x068589DA`）只接受 **280(`0x118`)/282(`0x11A`)/296(`0x128`)** → MotorComm（280/296 = SZ18201/YT8512/YT8512B，282 = YT8521），或 `(id&0xFFF)>>4 == 2` → JL1101；**其余返回 -1**。 | [核] |
| 3 | **YT8522H 不能直接替换**：其 PHY ID 为 `0x4f51e928`（Linux mainline `motorcomm.c`；外部参考），`&0xFFF=0x928` 既不 ∈{0x118,0x11A,0x128}，`(0x928>>4)&0xFF=0x92≠2` → `eth_phy_startup` 返回 -1 → `emac_up` 失败、netif 无法 UP。**且 YT8512 分支还写 YT8512 族扩展寄存器（见 §2.3）**，YT8522H 的私有寄存器布局与之并不等价。 | [核]+[推] |
| 4 | **替换方案只推荐「OSLO 已支持的 PHY」**：`YT8512/YT8512B`（0x118/0x128）、`SZ18201`（0x128）、`YT8521`（0x11A）、`JL1101`（`(id&0xFFF)>>4==2`）。若坚持 YT8522H，必须改 OSLO 的 `eth_phy_startup`/`Motorcomm detect`（并补 YT8522 初始化），而 OSLO 是只读底座、不能改 → 不现实。 | [核] |
| 5 | **RMII 电平域**：模块引脚 73–78/81（数据/控制/REF_CLK）及 INT 120 支持 **RMII 1.8 V 或 3.3 V**；`RST_N` 119 固定 `VDD_EXT` 1.8 V 域（开机前禁止上拉）。OSLO `emac_set_io_power_domain(dev, 1)` 清 `[0xD401E804]` bit2，只支持参数 0/1（其余报 `Err: unsupported voltage!`）。**手册注明 RMII 默认 3.3 V** → 推断 `[0xD401E804]` bit2=0 为 3.3 V、bit2=1 为 1.8 V（位定义本身 [未]）。**stock OSLO 固定配 3.3 V RMII**；配 3.3 V IO 的 YT8512H 可直连、无需电平转换；1.8 V-only 的 YT8522H 还要改 IO 域，且 ID 被拒 → 双重不兼容。 | [核]+[推] |
| 6 | **PHY 地址 = 0**：`phy_device_create(..., 0, 0, 6)` 把 `a2=0` 存 `phydev+0x2C`；c22 读写薄封装实际传的是这个存储值（调用点写的 `-1` 是第 3 参 devad，被底层忽略）。底层帧 `[base+416] = (phy&0x1F) \| 32*(reg&0x1F) \| 0x8400`，轮询 bit15，数据 `[base+420]`；扩展寄存器走 reg30(地址)/reg31(数据) 间接访问。**硬件 PHYAD strap 应配 0**。 | [核] |
| 7 | **eth 是独立 lwIP netif**（对象 `0x6CC5EB0`，flags `+0xD4`=212，name `+0xBC`=188），与 4G/wan netif 并存；`set_up`/`set_down` 是**异步 `tcpip_callback`**（投递 `0x6626BC9`/`0x66278D9`），只改 netif flags，**可反复调用、幂等、不重新 netif_add、不泄漏、不动 PHY/MAC、不停 DHCP、不清 IP**。 | [核] |
| 8 | **`set_down()` 不等于断电**：它不清 PHY/MAC/时钟。真正的 PHY 省电是 `yt8512h_ethnetif_autosleep(mode)`：p4 `0x06ADB42C → 0x6AE6DB2 → p3 0x06858F0E`，读写 **PHY 扩展寄存器 `0x2027` bit15（EN_SLEEP_SW）**（mode!=0 置位、0 清零），并记 `[0x6B51BD4]=mode`；**无内部调用者**（必须由 APP/Rust 显式调用），**不碰 wakelock/PM**。 | [核] |
| 9 | **4G WAN ↔ LAN 的 NAT/转发 OSLO 已内置，不需要 Rust 层 L4 代理**：per-netif NAT 位 = netif flags `0x4000`（`netif_add_nat 0x066283E4` / `netif_remove_nat 0x066268F0`）；全局转发开关 `ipfwd`=`[0x6B34490]` 初值 **1**、`usbpath`=`[0x6B34498]` 初值 1、`wifipath`=`[0x6B34494]` 初值 0；转发决策在 `0x066517FA`/`0x0665183A`。p4 侧 `[0x6B52068]`（`lwip_mifi_flag`）初值 0 → `quec_get_nat_flag` 输出 1（**NAT 默认开**），对外入口 `AT+QCFG="nat",<0|1>` / `at*lwipctrl=switch,item,[0|1|255]`。 | [核] |

### 0.2 低功耗 pm / autosleep / wakelock

| # | 结论 | 级别 |
|---|---|---|
| 1 | `ql_autosleep_enable(u32 enable)` @`0x06AB625E`（`BOOL`，1=失败/0=OK）：设/清 `quec_sleep_condition_bit`（u16 @`0x6B37EBA`）的 **bit3** 并联动 sleep 队列消息；**不是电源域开关**，APP 名表里也没有它的懒绑定。 | [核] |
| 2 | `ql_autosleep_enable_safty(u32 enable)` @`0x06AB6440`：写 `*(u8*)0x6BDF3A4=(enable!=0)`（**注意不是旧笔记的 `0x6AB65CC`**——那是该地址在代码里的字面池位置），再调内部求值器 `sub_6AB628C`（safty=0→enable(0)；表空→enable(1)；任一节点 `flags@+0x10!=0`→enable(0)）。 | [核] |
| 3 | **OSLO 内部 wakelock 表**：4 字全局块 `0x6BDF3A4`(safty)/+8(pwrkey cb)/+0xC(count)/+0x10(环形头)/+0x14(ThreadX mutex)，节点 24 B `{key, 0x514C504F"OPLQ", next, prev, flags, refcnt}`。**启动时 `quecMain 0x069F0000 → BL 0x6AB6340` 清表+建 mutex，之后没有任何内部节点插入**；唯一插入者 `sub_6AB62C8` 只被 `ql_sleep_flags_create` 调用。→ 「某模块持 wakelock 阻止休眠」在内核侧不成立。 | [核] |
| 4 | **APP `pm` 模块是另一套**：`create_wakelock` 返回 **slot 0..31**（表 `0x746FB44+48n`），`lock/unlock` 操作 app 槽标志，`get_wakelock_num` 统计占用槽；`pm.autosleep(x)` 只调 `ql_autosleep_enable_safty`（懒绑定 `0x073943CC`）。与 OSLO wakelock 表**互不引用**；原厂 APP 启动**不**调用 autosleep。纯 Rust 复刻该 32 槽表无收益。 | [核] |
| 5 | **真正决定 DRX 的是 p4 quec sleep 引擎**：`quec_pm_task_init`(`0x069F8EE0`) 置 `PMEnableSleep(0x6B3056C)=1`、`SystemSleepEnable_flag(0x6B32CC5)=0`、7 个条件位全 1；`quec_sleep_process_task`(`0x069F8920`) 阻塞等 8 B sleep 队列；`quec_sleep_flag_check`(`0x069F75FC`) 重算 bit0..bit6：**bit0=PMEnableSleep==0**、**bit6=`0x67D18BE()`(usb busy)!=0**、bit1..5 来自 AT/业务 tick 表（`0x6B37EF0`）。条件全 0 → `Wakeup_Sleep_Task`/`quec_send_sleep_msg` 投递 sleep。**该引擎不引用 `0x6BDF3xx`（与 wakelock 表无关）；其判据也未显式使用 bit3**（bit3 与 DRX 的合并点 [未]）。 | [核] |
| 6 | **eth/RMII 与 pm 零交叉**：p3 EMAC 簇与 p4 eth 区（`0x6ADB400..0x6ADC800` 共 39 函数）**没有任何** `0x6A53EAx`/`0x6AB64xx`/`0x6AE7xxx` 的调用或数据引用。开启/关闭 RMII、`set_down`、`autosleep` 都**不会**创建/持有/释放 wakelock，也不改条件位。 | [核] |
| 7 | **USB 拔掉后进入 DRX 的前提（按静态链）**：①`PMEnableSleep==1`（`quec_pm_task_init` 已置）；②USB busy 消失 → 条件 bit6=0；③其余业务/AT 条件位到期清零；④引擎给出 `SystemSleepEnable_flag` 非 0 → 投递 sleep 消息 → 进入 sclk。**不依赖 eth/RMII 状态**。USB 状态查询 `ql_usb_get_connect_state()`(`0x06ADA96E`→`0x69F5A0E`)；掉线回调 `ql_usbdect_register_cb(cb)`(`0x06ADA974`→`0x69F5A42`，**只允许 1 个**)/`unregister`；休眠后 USB 插入唤醒靠 `ql_eint_enable_wakeup(gpio,flag)`（gpio<0x81；USB 对应 EINT 编号 [未]）。 | [核] |
| 8 | **Rust 推荐**：需要允许/禁止 OSLO 侧休眠时用 `ql_autosleep_enable_safty(1/0)`（总闸）；要在业务期间压住休眠用 `ql_sleep_flags_create(&h,key)` + `ql_sleep_flags_set(h,mask,0/2)`（flags!=0 阻止休眠，safty=1 时生效）+ `ql_sleep_flags_group_delete(h)`；**不要**把 `ql_autosleep_enable(1)` 当电源开关；eth/RMII 不需要也不存在持锁操作（若转发期间要阻止 DRX，必须自己持一个 sleep_flags 投票）。 | [核]+[推] |

### 0.3 Flash 安全区

| # | 结论 | 级别 |
|---|---|---|
| 1 | `ql_norflash_do_read/write/erase/erase_4k`（p4 导出 `0x06AB6638/63E/644/64A` → p3 真身 `0x067E7606/7670/76FA/79BC`）签名均为 **`int f(u32 addr, void *buf, u32 len, u32 flag)`**；**addr=绝对 flash 偏移**；**0=成功**；每次阻塞在全局 OSA 信号量 `[0x6B2184C]`；`erase/erase_4k` 传 `buf=0`，粒度 `0x10000`/`0x1000`。 | [核] |
| 2 | **裸擦写权限闸门极宽松**：`sub_67E757E` 只保护 **TIMH `0x0..0x1FFFF`、FS_B `0x720000..0x78FFFF`、`0xF50000..0xF5FFFF`** 三段；**FS_U、OSLO、APP、UPTE、GRBI 以及整个 `0x8F0000..0xE70000` 都「允许擦」**。→ Rust 必须自建禁区表。 | [核] |
| 3 | **FS_U/FS_B 是 littlefs v2**（`block_size=0x1000`；FS_U `block_count=176`=0xB0000；FS_B `112`=0x70000；magic `"littlefs"` @+0x28）；**访问只能用 `ql_fopen` 家族**（`ql_fopen/ql_fclose/ql_fread/ql_fwrite/ql_fseek/ql_remove/ql_rename/ql_stat`），模式必须带 `b`；句柄 `u16`（0=失败，同时最多 8 个）；**`ql_fwrite` 返回元素数不是字节数**；`ql_stat` 的 `st[1]`=size。 | [核] |
| 4 | `ql_fat_*` 是 **SDIO/SD 上的 FatFs**（`FAT_MountSD`/`f_mount`），`ql_fat_device_type_switch` 是 SD 卡插拔重初始化，**与 FS_U/FS_B 无关**。 | [核] |
| 5 | **`0x8F0000..0xE70000` 不是空闲区**：p4 `0x06AFA002` 起的 27 行描述表（步长 0x20；`+0x00`=flash 起始、`+0x04` 高 16 位=size）中有 **9 项**落在该空隙：`0x8F0000/0x20BE`、`0x920000/0x1C2C`、`0x930000/0x209C`、`0x940000/0x1F48`、`0x950000/0x1DB2`、`0xAC0000/0x19FF`、`0xAD0000/0x1267`、**`0xB60000/0x1720`（TRFU）**、`0xB70000/0x0F88`；4 个子段 `0x8F0000..0xA8FFFF`、`0xA90000..0xA9FFFF`、`0xAA0000..0xACFFFF`、`0xAD0000..0xE6FFFF` 均在 OSLO 分区结构体（`0x06C95A40`）登记。**不能当空白区用。** | [核]（表项）/ [推]（NVM 命名） |
| 6 | **TRFU**：BLF/FBF/OSLO 描述表三方一致 = `Enabled=1`、Flash `0x00B60000`、Magic `0x54524657`（`"WFRT"`）、大小 `0x1720`；DFOTA `quec_fota_write_ASR_update_flag` 在 `0xB60000` 以 `0x3000` 擦写（`"ASROTA-F"`/`"WFRT"`/CRC32）。属于**绝对不可擦**。 | [核] |
| 7 | **唯一推荐持久化方式**：**FS_U 上的 littlefs 文件**（规则配置/断网缓存）。可复用 `quectel_nv_fat_*`（`quectel_nv_fat_file_is_exist` `0x06A62078` / `write_file` `0x06A6208A` / `read_file` `0x06A622E2`）：文件格式 `[16B 头][data]`，头 = `{1, ?, crc32(data), len|0x55000000}`（高字节 0x55='U'），读时校验 CRC32/lengthflag；底层即 `ql_fopen/ql_fread/ql_fwrite`，落在 FS_U。或自实现「16 B 头 + CRC32」走 `ql_fopen` + 临时文件 + `ql_rename` 原子替换。 | [核] |
| 8 | FS_U/FS_B 在 FBF 中 `enable=0` → 正常刷机/升级不清空用户数据；`*.nvm`（如 `PMIC_RTC_SETTING.nvm`、`net_status_cfg.nvm`）也存 FS_U。**任何情况下都不要对 `0x670000..0x790000` 裸擦写**（FS_U 未被 OSLO 保护，误擦直接毁文件系统）。 | [核] |

---

## 1. 以太网驱动链路（app.dec → OSLO 导出 → p3 驱动）

### 1.1 三层结构

1. **app.dec（原厂 MicroPython 层）**：`ethernet` 模块（表 `0x73D40BC`）里类 `YT8512H`（`0x73D6F58`）的 13 个方法
   （`set_addr/set_dns/set_up/set_down/dhcp/ipconfig/set_default_network_card/status/speed/node/config/__del__/...`）
   都是 Thumb 薄包装，调用 `0x07391C3C..0x07391EC0` 的**懒解析 wrapper**（名字串 `0x073E7DC6..0x073E7F07`，
   缓存槽 `0x0746EE9C..0x0746EEC4`，解析器 `0x06ACB071`；见 `docs/ql_symbols.csv` 第 258–270 行）。
2. **p4 导出层**：13 个 `yt8512h_ethnetif_*`（`0x06ADAE80..0x06ADB42C`），薄 API/胶水：
   校验/解析 IP 字符串、写 netif 字段、经 `tcpip_callback` 投递 lwIP 操作、向 AT 通道发
   `AT+QNETDEVCTL=3,<profile>`（串 @`0x06AE6E60`）并调 p3 驱动 ops。**不含 PHY/MAC 寄存器操作。**
3. **p3 驱动层**：`emac_init_task`（`0x067E22E8`）→ `emac_init`（`0x06856FE8`）/ `emac_up`（`0x06856B52`）/
   PHY 层（`0x0685844C..0x06858F5C`）。RMII pinmux、时钟、复位、IO 电压、MDIO、PHY ID/扩展寄存器全在这里。

### 1.2 13 个导出（p4，全部 Thumb；地址=CSV `oslo_addr` 偶地址）

| 地址 | 导出名 | 签名（反编译 ABI） | 关键动作 |
|---|---|---|---|
| `0x06ADAE80` | `yt8512h_ethnetif_set_addr` | `int(const char *ip, const char *mask, const char *gw, void*)` | 空参默认 `192.168.1.100` / `255.255.255.0` / `192.168.1.1`（同网段 .1）；`ip4addr_aton` 后 `[0x6B52064]=sub_6ADB434(ip)`，经 `0x664F960` 异步设址 |
| `0x06ADAF34` | `yt8512h_ethnetif_set_dns` | `int(const char *d1, const char *d2, ...)` | 默认 `8.8.8.8`/`114.114.114.114`；`sub_6ADAE30` 校验格式；写 DNS |
| `0x06ADAF9C` | `yt8512h_ethnetif_set_up` | `int(void)` | `tcpip_callback(0x6CC5EB0, 0x6626BC9, 0)`（= lwIP `netif_set_up`；幂等） |
| `0x06ADAFA6` | `yt8512h_ethnetif_set_down` | `int(void)` | `tcpip_callback(0x6CC5EB0, 0x66278D9, 0)`（= lwIP `netif_set_down`；幂等） |
| `0x06ADAFB0` | `yt8512h_ethnetif_dhcp` | `int(a1,a2,a3,a4)`（按 `0x06CC5EC0` 控制块） | 读/改 DHCP 控制块 `0x06CC5EC0` 后 `tcpip_callback` |
| `0x06ADB064` | `yt8512h_ethnetif_ipconfig` | `int(out_struct*)` | **只读**：`out[0]=0x06BF41BC`，`out[1]=0x683CA90(0x06CC5EC4)`，`out[2]=4`，`out[3..6]=[0x06CC5EC0..0x06CC5ECC]`（netif IP/mask/gw/DNS 快照） |
| `0x06ADB0DE` | `yt8512h_ethnetif_register` | `int(const u8 mac[6], const char *ip, const char *mask, const char *gw)` | 存 MAC/默认路由；`sub_6AE6D60`=phy_config_init（AT+QNETDEVCTL=3 + p3 ops）→ 失败返回；MAC 非全 0 时置 netif iface=`6`（RMII）并写 MAC；置已注册标志 `[0x6BF41B8]=1` |
| `0x06ADB200` | `yt8512h_ethnetif_set_defult_network_card` | `int(...)`（含 `AT+QNETDEVCTL=3,%d`、`sub_6AE6D18`） | 设默认网卡/默认路由；`+QNETDEVCTL=3,<n>` 绑定 profile |
| `0x06ADB3C4` | `yt8512h_ethnetif_destroy` | `int(void)` | 若已注册：`0x66388EC(netif)` → `sub_6AE6C90`（AT 关 PHY 配置 + p3 `0x6857C96`）→ `[0x6BF41B8]=0` |
| `0x06ADB3DE` | `yt8512h_ethnetif_status` | `int(out*)` | `sub_6AE6D80(out,out+8)` 读 PHY link/duplex；`flags=0x683CA90(netif+0xD4)`，`bit0`→`out[1]=1` |
| `0x06ADB406` | `yt8512h_ethnetif_tx_rx_speed` | `int(out*)` | 读 lwIP 字节计数器（`0x658B5FA`/`0x658B622`）——**不是链路速率** |
| `0x06ADB428` | `yt8512h_ethnetif_node_list` | `int(...)` | netif 列表/节点相关（控制流未完全识别 [未]） |
| `0x06ADB42C` | `yt8512h_ethnetif_autosleep` | `int(mode)`（thunk → p3 `0x06858F0E`） | **PHY 扩展寄存器 `0x2027` bit15（EN_SLEEP_SW）置/清** + `[0x6B51BD4]=mode`；无内部调用者；不碰 PM/wakelock |

> `yt8512h_ethnetif_dhcp` 的偶地址是 `0x06ADAFB0`（`ql_symbols.csv` 的 `oslo_addr` 同为 `0xeafb0`）。
> p4 胶水还经 `sub_6AB14A6(*(0x6BF467C), …)` 发送 AT 命令字符串：`[0x6BF467C]` 静态值 = `0x06B02EE6`，
> 指向 `AT+QXGMIICFG="enable",0\r\n`；`sub_6AB14A6(const char *cmd, …)` 首参是命令字符串（不是 AT 通道号；
> AT 通道归属/OSLO AT 引擎调用点见 `docs/pinout_periph.md` §3，[未]）。`AT+QNETDEVCTL=3,<n>` 是 eth netdev
> 与 PDP/profile 的绑定入口（与 NAT/路由路径开关配合）。[核]（命令串/调用点）/ [推]（语义）

### 1.3 p3 内部关键函数

| 地址 | 名称/作用 |
|---|---|
| `0x067E22E8` | `emac_init_task`：构造 cfg `{0xCCBBAA00,0xE5D5}` → `emac_init` → 循环等 flag 调 `emac_up`/link 刷新；任务名串 `emac_init_task` @`0x06986650`（创建点未定位；推断随 OSLO 启动运行 [推]） |
| `0x06856FE8` | `emac_init`：pinmux → `malloc(180)` dev (`[0x6D8C284]`) → 装 MDIO vtbl (`+36`=读 `sub_6856364`，`+40`=写 `sub_685639A`) → 常量 → GPIO17/18 复用 → **IO 电压域** → APMU 时钟 → PHY 复位脉冲 → MAC 停止/写 MAC → `emac_dev_open`→`emac_up` |
| `0x06856B52` | `emac_up`：建 PHY dev（`sub_6858618(...,0,0,6)`）→ `eth_phy_startup` → `emac_adjust_link` → RX/TX desc → MAC 开 → 中断 170 |
| `0x06858618` | `phy_device_create(emac, phy_addr=0, 0, iface=6)`：循环读 ID（51×20 ms），`*(+56)=ID & 0xFFF`，`*(+44)=phy_addr` |
| `0x068589DA` | `eth_phy_startup`：按 `+56` 分派到 MotorComm/JL1101；其它 **-1** |
| `0x06858EC0` | MotorComm detect：282→YT8521（`0x06858D62`+`0x06858E24`）；280/296→SZ18201/YT8512/YT8512B（`0x06858C5E`+`0x06858CC8`） |
| `0x06885664` | JL1101 驱动（`[emac]=== phy: JL1101 detected` @`0x06885750`；`(id&0xFFF)>>4==2`） |
| `0x06856364` / `0x0685639A` | MDIO c22 读/写底层：`[base+416]=phy&0x1F\|32*(reg&0x1F)\|0x8400/0x8000`，轮询 bit15，数据 `[base+420]`；base=`*(dev+16)`（来源 [未]） |
| `0x06858F46` / `0x06858F5C` | c22 读/写薄封装（自动用 `*(phydev+0x2C)` 作 phy 地址，忽略调用点的 -1） |
| `0x06858AF4` / `0x06858B1C` | 扩展寄存器读/写（reg30=ext 地址，reg31=数据） |
| `0x068583C8` / `0x06858704` | PHY 软复位（BMCR bit15，轮询≤500×1 ms）/ 自协商等待（BMSR bit5，≤1000×1 ms，超时 -110） |
| `0x06858F0E` | PHY 软件睡眠：ext `0x2027` bit15 置/清 + `[0x6B51BD4]=mode` |
| `0x06856450` | `emac_set_io_power_domain(dev, a2)`：`a2==0`→`[0xD401E804]\|=4`；`a2==1`→`&=~4`；其它报错；日志 `init GMAC_IO_REG`/`after set GMAC_IO_REG` |
| `0x068564A0` | 接口选择：idx `6`(RMII)→`[0xD4282960]&=~4`；`7`(RGMII)→`\|=4`；`emac_up` 用 phydev+24 的 iface（=6）调用 |
| `0x06856202` | RMII pinmux（写 MFPR：`[0xD401E0DC]=0xB041`、`[0xD401E0E0..0xF8]=0xD041`、`[0xD401E10C..0x114]=0xB041`） |

---

## 2. PHY ID 与 YT8512H 私有扩展寄存器

### 2.1 ID 读取与分派

```c
/* 0x0685844C */ id = mdio_read(reg2) << 16 | mdio_read(reg3);      // 完整 32 位
/* 0x06858618 */ phydev[+0x38] = id & 0xFFF;                        // 只保留低 12 位
/* 0x068589DA */ v = phydev[+0x38];
                 if (v == 282 || v == 296 || v == 280)  MotorComm;
                 else if ((v >> 4) & 0xFF == 2)         JL1101;
                 else                                   return -1;
/* 0x06858EC0 */ v == 282            -> "YT8521 detected"               -> 0x06858D62 + 0x06858E24
                 v == 280 || v == 296 -> "SZ18201/YT8512/YT8512B detected" -> 0x06858C5E + 0x06858CC8
```

| `id & 0xFFF` | 完整 PHY ID（示例） | OSLO 判定 | 初始化路径 |
|---|---|---|---|
| `0x118` (280) / `0x128` (296) | SZ18201 / YT8512 / YT8512B 族 | 接受 | `sub_6858C5E` + `sub_6858C06` + `sub_6858B48` + `sub_6858CC8` |
| `0x11A` (282) | YT8521（`0x0000011A`） | 接受 | `sub_6858D62` + `sub_6858E24` |
| `(id&0xFFF)>>4 == 2` | JL1101（JLSemi） | 接受 | `sub_6885664` 簇 |
| `0x928`（`0x4F51E928`） | **YT8522 / YT8522H** | **拒绝（-1）** | —（`phy_device_create` 快速路径也不接受） |

* `phy_device_create` 循环内置的“提前接受”条件是 `full_id == 296 || (u8)(full_id>>4)==2`；否则重试 50×20 ms
  后打印 `no valid phy` **仍建对象**，最终由 `eth_phy_startup` 决定成败。[核]
* Linux mainline `drivers/net/phy/motorcomm.c`（外部参考；副本 `tools/scratch/_motorcomm.c`）：
  `YT8511=0x0000010a`、`YT8521=0x0000011a`、**`YT8522=0x4f51e928`**、`YT8531=0x4f51e91b`、
  `YT8531S=0x4f51e91a`。YT8522H 属 `0x4f51e9xx` 族，OSLO 的 `eth_phy_startup` 不接受。[核]
* **结论**：`YT8522H` 在 `emac_up → eth_phy_startup` 处返回 -1；`set_up()` 不会把 netif 拉起
  （PHY 未 start/未 link）。stock OSLO 无 YT8522 支持（p2/p3/p4 全串扫描无 `8522`/`8531`/`4f51` 相关驱动）。

### 2.2 PHY 地址与 MDIO 帧

* `phy_device_create(..., 0, 0, 6)` → `*(phydev+0x2C) = 0`；c22 薄封装把 `*(phydev+0x2C)` 作为 phy 地址传入，
  调用点写的 `-1` 落到第 3 参（devad，底层忽略）。底层帧 `[base+416] = (phy&0x1F) | 32*(reg&0x1F) | 0x8400`；
  即**PHY 地址 = 0**，硬件 PHYAD strap 需配 0。[核]
* 扩展寄存器间接访问：先写 reg30=ext 地址，再读/写 reg31（`sub_6858AF4`/`sub_6858B1C`）。
* MII 基址取自 `*(emac+16)`（`emac_init` 未赋值；其它初始化路径来源 [未]），不影响以上协议结论。

### 2.3 驱动写过的 PHY 寄存器（按分支）

**YT8512 / YT8512B / SZ18201 分支**（`sub_6858C5E` + `sub_6858C06` + `sub_6858BAC` + `sub_6858B48` + `sub_6858CC8`）：

| # | 位置 | 操作 | 值 | 说明 |
|---|---|---|---|---|
| 1 | `sub_6858C5E` | 内存能力位 | `*(+28)=*(+32)=719 (0x2CF)`；`*(u8*)(+24)=6` | adv=719；iface=6(RMII) |
| 2 | `sub_6858C06` | **ext 读 `0x4000`** | — | 取旧值 |
| 3 | `sub_6858C06` | **ext 写 `0x4000`** | `old & 0xFFFC \| 2` | **bit1 = RMII_EN**（Linux `YT8522_RMII_EN` 同义） |
| 4 | `sub_6858C06` | c22 读 reg0(BMCR) → 写 reg0 | `old \| 0x8000` | **BMCR 软复位** |
| 5 | `sub_6858BAC(a1,2)` | **ext 读/写 `0x4001`** | `old & 0xFFCF \| 0x20`（bits5:4=2） | RMII 参考时钟/模式字段；写后回读日志 |
| 6 | `sub_6858C06`→`sub_68583C8` | c22 写 reg0=`0x8000`；轮询 reg0 bit15≤500×1 ms | — | 复位完成 |
| 7 | `sub_6858C5E` | **ext 读/写 `0x2027`** | `old & 0x7FFF` | **bit15=EN_SLEEP_SW 清 0（关 PHY 睡眠）** |
| 8 | `sub_6858B48` | c22 读 reg`0x12`(18) → 写 reg18 | `old \| 0xCC20` | YT8512 厂商特殊控制（bits 15/14/13/11/5） |
| 9 | `sub_6858CC8` | c22 读 reg1(BMSR)（经 `sub_6858704` 等自协商，≤1000×1 ms） | — | 等 auto-neg 完成 |
| 10 | `sub_6858CC8` | c22 读 reg`0x11`(17)、reg1 | — | 读 link/speed/duplex 日志 |

**YT8521 分支**（`sub_6858D62` + `sub_6858E24` + `sub_6858D38`）：

| # | 操作 | 值 | 说明 |
|---|---|---|---|
| 1 | ext `0x27` &=`0x7FFF` | 清 bit15 | 关 sleep（Linux `YT8521_EXTREG_SLEEP_CONTROL1_REG`） |
| 2 | ext `0xA000` = 0 | 0 | 寄存器空间选择 = UTP（Linux `YT8521_REG_SPACE_SELECT_REG`） |
| 3 | ext `0x000C` &=`0xEFFF` | 清 bit12 | clock gating（Linux `YT8521_CLOCK_GATING_REG`） |
| 4 | `sub_68583C8`/`sub_68585CC`/`sub_6858D38(a1,15)` | — | 复位/模式；`sub_6858D38` 读/写 ext `0xA003` 低 4 位 = 15 |
| 5 | `sub_6858E24`：ext `0xA000`=0 → 读 ext `0xA001` 的 bit10；ext `0xA000`=2 → 读 `0xA001` bit10；两者都有则回 0 | — | UTP/Fiber 双链路判定（有 Fiber 时优先 UTP） |

> `yt8512h_ethnetif_autosleep(mode)` 只改 **ext `0x2027` bit15**（`0`→清、非 0→置），与 YT8512 初始化里的
> “清 bit15”同字段：即运行期软件让 PHY 进入 sleep。Linux 同字段 `YT8522_EXTREG_SLEEP_CONTROL=0x2027` /
> `EN_SLEEP_SW=bit15`，可作语义旁证。[核]+外部参考

### 2.4 YT8522H 替换结论（硬件选型）

* **不能直接替换（stock OSLO）**：①PHY ID `0x4f51e928` 被 `eth_phy_startup` 拒绝；②即使改 ID 通过，YT8512
  分支会按 YT8512 的扩展寄存器序列初始化（`0x4000/0x4001/0x2027`/reg0x12/BMCR 等），YT8522 的私有寄存器
  布局并不等价（Linux 的 `yt8522_config_init` 只做 `0x4000` RXDV_SEL + `0x2027` sleep，而 OSLO 还写
  `0x4001`/reg0x12/reg18 等 YT8512 专属项）；③OSLO 固定 RMII 3.3 V 域（§3.3），YT8522H 为 1.8 V IO。
* **可行方案（按推荐排序）**：
  1. **YT8512H（3.3 V IO 版）/ YT8512B / SZ18201**：OSLO 原生支持（ID 0x118/0x128），RMII 3.3 V 域直连，
     无需电平转换；驱动已含 `EN_SLEEP_SW`/`RMII_EN` 等配置。硬件选型时优先确认 PHY 的 IO 电压为 3.3 V。
  2. **YT8521（0x11A）**：OSLO 原生支持（走 YT8521 分支）；需确认其 RMII 能力/1.8 V 版本与板级电压域
     （OSLO 仍配 3.3 V 域；若用 1.8 V 需另行改 `0xD401E804` bit2，stock OSLO 不做）。
  3. **JL1101**：OSLO 原生支持（`(id&0xFFF)>>4==2`），需确认 1.8/3.3 V 版本。
  4. **YT8522H 免电平转换**：不可行；除非改 OSLO（不现实/破坏底座）。若未来一定要用，需在 Rust 侧
     完全绕过 OSLO EMAC（不可取）或做 OSLO 补丁（违背只读底座约束）。
* **硬件注意**：`RST_N`（119）固定 1.8 V 域、上电前禁止上拉到高；INT（120）支持 1.8/3.3 V RMII 规格，
  若接 PHY 中断需按所选 RMII 电压域设计；`MD_IO`/`MD_CLK`（121/122）手册未给独立 DC 规格（归 RMII 域 [推]）。

---

## 3. 初始化 / RMII / 时钟 / IO 电压

### 3.1 `emac_init`（`0x06856FE8`）顺序 [核]

1. `sub_6856202()`：RMII MFPR pinmux（`[0xD401E0DC]=0xB041`；`[0xD401E0E0..0xF8]=0xD041`；`[0xD401E10C..0x114]=0xB041`）。
2. `[0x6D8C284]=malloc(180)`（EMAC dev）；装 MDIO vtbl：`+36=mdio_read 0x06856364`、`+40=mdio_write 0x0685639A`、`+32=dev`。
3. 常量：`[0x6D8C294]=0xD4281800`、`[0x6D8C28C]=1792`、`[0x6D8C298]=1518`（max frame）、`[0x6D8C29C]=64`、`[0x6D8C2B8]=100`、`[0x6D8C2D0]=30`。
4. GPIO17/18 复用配置（`0x683F064(18,60)`、`(17,15)`、`0x683EDF0(17,32)`、`0x683EEA8(18,1)`）。
5. **`sub_6856450(dev, 1)`**：IO 电压域——`[0xD401E804]` **清 bit2**（见 3.3）。
6. `sub_68563D8()`：`[0xD4282960]=0x30003`（APMU/EMAC 时钟门控开）；`sub_6856270` 另 `[0xD401E124]|=0x30`。
7. PHY 复位脉冲：`sub_68563E4(0/1)`：`[0xD401E12C]&0xFFFF0000|0x1080`、`[0xD401900C]|=0x100000`，按 10/10/100/100 ms 时序；`[0xD4019024]`/`[0xD4019018]`。
8. `emac_mac_stop`（清 dev+256）→ `emac_set_mac`（6 B）→ `emac_dev_open`（TX/RX desc → `emac_up`）。
9. `emac_up`：`phy_device_create(...,0,0,6)` → `eth_phy_startup` → `emac_adjust_link` → 装 RX/TX desc → MAC 开 → 中断 170。

### 3.2 RMII 引脚（手册 §4.11 表 24 + 驱动 pinmux）

| 模块引脚 | 信号 | 方向 | 备注 |
|---|---|---|---|
| 73 / 74 / 75 / 76 | RX_1 / CTL_RX(CRS_DV) / CLK(REF_CLK) / RX_0 | DI | RMII 1.8 或 3.3 V 域 |
| 77 / 78 / 81 | TX_0 / TX_1 / CTL_TX | DO | 同上 |
| 120 | INT | DI | 1.8 V 或 3.3 V RMII 规格 |
| 121 / 122 | MD_IO / MD_CLK | DIO/DO | MDIO 管理；归 RMII 电压域 [推] |
| 119 | RST_N | DO | **固定 `VDD_EXT` 1.8 V 域**；开机成功前禁止上拉；可用其它 GPIO 替代 |

* 驱动侧 MFPR 写 0..7/12..14 号 → 对应 **GPIO6/7/12/13/14/15**（p3 日志 `[emac]GMAC1 TX D0(GPIO6)` 等；
  `[emac]GMAC1` 日志串 @`0x067E268C..`）。[核：写寄存器/串存在；推：引脚→GPIO 映射]
* `REF_CLK`（75）方向为 **DI**（模块作为时钟输入）→ 50 MHz 参考时钟由**外部 PHY/晶振提供** [推]；
  手册框图未画外部时钟源细节 [未]。
* `emac_init_task` 的默认 MAC 配置 `{0xCCBBAA00, 0xE5D5}`（`emac_set_mac` 拷贝 6 B）[核]；实际可用 `register(mac, ...)` 覆盖。

### 3.3 IO 电压域 / 时钟 / 复位

| 项 | 值 | 级别 |
|---|---|---|
| `emac_set_io_power_domain(dev, a2)`（`0x06856450`） | `a2==0` → `[0xD401E804] \|= 4`；`a2==1` → `&= ~4`；其它 → `Err: unsupported voltage!`；写前/后打印 `GMAC_IO_REG` | [核] |
| 调用点 | `emac_init` 固定 `(dev, 1)` → **清 bit2** | [核] |
| 位编码 | 手册：RMII 1.8/3.3 V、**默认 3.3 V** → 推断 **bit2=0 → 3.3 V；bit2=1 → 1.8 V**（位定义本身 [未]） | [推] |
| 接口选择 `sub_68564A0` | idx 6(RMII)：`[0xD4282960]&=~4`；idx 7(RGMII)：`\|=4`；`emac_up` 用 iface=6 | [核] |
| 时钟 | `[0xD4282960]=0x30003`（`sub_68563D8`）；`[0xD401E124]\|=0x30`（`sub_6856270`）；`[0xD401E0E0..]` 等 MFPR | [核] |
| 外设复位 | `[0xD401900C]`、`[0xD4019024]`/`[0xD4019018]`、`[0xD401E12C]`、`[0xD401E124]`（见 §3.1） | [核] |
| **OSLO 导出** | **无** pinmux/RMII 时钟/电压域导出；`ql_gpio_*` 只是通用 GPIO；`ql_eint_*` 可用于 PHY INT；`ql_power_reset` 是系统复位 | [核] |

→ RMII 板级只需按模块引脚接 PHY；pinmux/时钟/复位/电压域由 OSLO `emac_init` 完成（3.3 V 默认）。
**Rust 侧无法单独配 RMII 电压域/pinmux**；要改 1.8 V 只能改 OSLO 或硬件另选（不推荐）。

---

## 4. netif / set_up / set_down / autosleep

### 4.1 netif 身份

* 独立 lwIP netif `0x6CC5EB0`；flags `+0xD4`(212)，name `+0xBC`(188)；IP/mask/gw 字段 `+0x1C..+0x28`；
  MAC `+0xC4`（`0x6CC5F74`）；iface 类型 `+0xC3`（`0x6CC5F73`，=`6` RMII）。
* 初始 IP 全局 `[0x6B52064]`（p5 初值 `0xC0A80001`=192.168.0.1）；`set_addr` 默认 `192.168.1.100/255.255.255.0`；
  `set_up` 的 handler 打印 `netif_set_up` + name；与 4G/wan netif 并列（`quec_lwip_netif_pdp_config` 按 netif 循环配 PDP/网关）。
* 默认网卡切换：`set_defult_network_card` / `netif_get_default_nw`（`0x06ACB0A6`，导出表 272）。

### 4.2 `set_up` / `set_down`（异步 tcpip_callback）

```text
0x06ADAF9C set_up   : r0=0x6CC5EB0, r1=0x6626BC9(netif_set_up),   r2=0 -> b.w 0x664F97A (tcpip_callback)
0x06ADAFA6 set_down : r0=0x6CC5EB0, r1=0x66278D9(netif_set_down), r2=0 -> b.w 0x664F97A
```

* `set_up` handler（`0x06626BC8`）：`flags=LOCK_READ(netif+212)`；若 bit0 已置 → **直接返回（幂等）**；
  否则 `LOCK_WRITE(flags|1)`；若 `!(flags & 0x10)` → 返回（需 LINK_UP 位已置）；若 bit5 → ETHARP 清理；
  若 bit7 → IGMP；最后 `sub_664DDF8` 更新 link 缓存（`+193/+194`）。
* `set_down` handler（`0x066278D8`）：`flags=LOCK_READ(netif+212)`；若 bit0 已置 → `LOCK_WRITE(flags&~1)`；
  若 bit5 → `sub_6589052`（etharp 清理）；再 `sub_664DD88`：**清 5 槽 ARP 缓存（`0x6EE7110`）+ 16 组 IGMP（`0x6EE6BE0`）**。
* **不停 DHCP、不清 IP/mask/gw**；**不改 PHY/MAC/时钟/电压**；**无内存分配/无 netif_add**；**可反复调用**。
  `set_up` 依赖链路已 UP（EMAC link 刷新置 bit4 = LINK_UP），若 PHY 未 link/被拒则 `set_up` 不会真 UP。
* 其余导出：`dhcp` 操作 `0x06CC5EC0` 控制块后投递 callback；`ipconfig`/`status`/`tx_rx_speed` 为查询；
  `register` 触发 `phy_config_init`（AT+QNETDEVCTL + p3 `0x6857BCE/0x6857C68` 等，3 次重试）并置注册标志；
  `destroy` 停 PHY 配置并清注册标志。`destroy` 后再 `register` 是否可完整重注册 [未]（不建议运行期 destroy）。

### 4.3 运行期开关与省电流程（Rust 侧建议）

```text
上电：OSLO 启动链初始化 EMAC（pinmux/时钟/3.3V 域/PHY 复位/MAC）[推：emac_init_task 随 OSLO 启动]
使用：yt8512h_ethnetif_register(mac, ip, mask, gw)  →  yt8512h_ethnetif_set_up()  →  netif UP（等 link 后）
软关：yt8512h_ethnetif_set_down()                // 只关 lwIP netif（ARP/IGMP 清理），PHY 仍工作
省电：yt8512h_ethnetif_set_down();  yt8512h_ethnetif_autosleep(1)   // PHY EN_SLEEP_SW=1
恢复：yt8512h_ethnetif_autosleep(0);  yt8512h_ethnetif_set_up()
```

* `autosleep(mode)`：`mode!=0` 置 ext `0x2027` bit15、`0` 清除；`[0x6B51BD4]=mode`（初值 7，语义 [未]）。
  它**不改变** RMII 时钟/pinmux/IO 电压，也不动 wakelock；PHY 唤醒后需重新自协商/等 link（[推]，需上板验证）。
* 若需要真正切断 RMII 时钟/电源：OSLO 没有导出；只能靠 PHY 自身 sleep/断电引脚（硬件控制），或后续自行
  通过内部寄存器（无导出、不建议）。**`autosleep` + `set_down` 是 OSLO 能提供的最小功耗路径**。

---

## 5. 4G WAN ↔ LAN 的 NAT / 转发（OSLO 已内置）

| 项 | 地址/值 | 说明 | 级别 |
|---|---|---|---|
| per-netif NAT 位 | netif `flags`(`+0xD4`) bit **`0x4000`** | `netif_add_nat`(`0x066283E4`) `|=0x4000`；`netif_remove_nat`(`0x066268F0`) `&=~0x4000`；日志 `netif_add_nat`/`netif_remove_nat` | [核] |
| 全局 `ipfwd` | `[0x6B34490]` 初值 **1**；getter `0x0658934E` | IP 转发总开关；`0x066517FA`/`0x0665183A` 在 `ipfwd!=0` 时走 `sub_66467DC` IP 转发 | [核] |
| 全局 `usbpath` | `[0x6B34498]` 初值 1；getter `0x0658932E`；setter `0x06589324` | USB 数据路径；netif flags bit16 (`0x10000`) 选择该路径 | [核] |
| 全局 `wifipath` | `[0x6B34494]` 初值 0；getter `0x0658933E` | WiFi 路径；netif flags bit17 (`0x20000`) | [核] |
| 其它路径名 | `ltepath`(`0x6CB9974/5`)、`apppath`(`0x6B343FC`)、`lteul/ltedl/ip6path/rxflow/ulackopt`（`0x0658F36C` 名字表） | 路径/流控选择 | [核] |
| `lwip_mifi_flag` | `[0x6B52068]` 初值 **0** | `quec_get_nat_flag`(`0x069F5516`)：0→NAT 开(1)；1→NAT 关(0) | [核] |
| p4 配置入口 | `quec_lwip_netif_pdp_config`(`0x06A58FDE`)、`quec_set_nat_flag`（串 `0x069F5AFC`） | 写 `[0x6B52068]`、调用 `0x6589324(0)`（`lwip set forward flag 0`）、按 PDP 配 netmask/gateway | [核] |
| AT 入口 | `AT+QCFG="nat",<0|1>`（`quectel_exec_qcfg_nat_cmd`，串 `0x06A2B948`）；`at*lwipctrl=switch,<item>,[0|1|255]`（help @`0x066E30E0`） | 运行期开关 NAT/路径 | [核] |

**结论**：4G WAN ↔ LAN 的 NAT/IP 转发**在 OSLO/lwIP 内已经实现并默认开启**（`ipfwd=1`、`usbpath=1`、
`lwip_mifi_flag=0`→NAT 开、eth netif 可挂 `0x4000` NAT 位）；`yt8512h_ethnetif_*` 导出本身没有独立转发 API，
但 `AT+QCFG="nat"` / `AT*lwipctrl` / 内部 `quec_set_nat_flag` 提供控制。**不需要为了基本 NAT 在 Rust 层做
L4 代理**；若 RTU 需要按端口做应用层代理/过滤（例如只允许摄像头 RTSP/ONVIF 端口转发），那是应用层策略，
可与 OSLO NAT 并存（或关掉 NAT 后自做 L4 代理）。

---

## 6. 低功耗 pm / autosleep / wakelock（纯 Rust 调用方式与 DRX 前提）

### 6.1 导出 API（p4，Thumb；`oslo_addr` 偶地址 +1 为函数指针）

| 地址 | 名称 | 签名 | 语义/返回 | 级别 |
|---|---|---|---|---|
| `0x06AB625E` | `ql_autosleep_enable` | `BOOL f(u32 enable)` | 读/写 `quec_sleep_condition_bit`(u16@`0x6B37EBA`) **bit3**；值变化时投递 sleep 队列消息；返回 1=失败、0=成功/无动作；**不是电源开关** | [核] |
| `0x06AB6440` | `ql_autosleep_enable_safty` | `int f(u32 enable)` | 写 `*(u8*)0x6BDF3A4=(enable!=0)` 后调 `sub_6AB628C` 求值（safty=0→`ql_autosleep_enable(0)`；safty≠0 且表空/无 `flags!=0` 节点→`enable(1)`；有节点 `flags!=0`→`enable(0)`）；**返回 `ql_autosleep_enable` 的结果：0=成功、1=失败**（`sub_6AB625E` 失败返回 1） | [核] |
| `0x06AB634C` | `ql_sleep_flags_create` | `int f(void **out, u32 key)` | 成功 0 且 `*out=node`；`out==NULL` → **1**（仍先 malloc 24 B，泄漏）；`sub_6AB62C8(node,key)` 求值失败 → **1**。节点 24 B：`+0 key`、`+4 magic 0x514C504F`、`+8 next`、`+12 prev`、`+16 flags`、`+20 refcnt`；**不按 `*out` 查重**（环遍历 `CMP R5,R1` 比较的是常量 0 与节点指针，正常恒不命中）→ 每次调用都新建节点，重复 create 同一 `out` 会覆盖 `*out` 并泄漏旧节点（旧节点仍在环上、`count` 只增） | [核] |
| `0x06AB63A2` | `ql_sleep_flags_set` | `int f(void *hdr, u32 mask, u32 mode)` | `hdr==NULL`→1；**`mode∉{0,2}`→1**（只接受 0 和 2）；`hdr+4 != 0x514C504F`→2；否则 `sub_6AB6300`：`refcnt(hdr+20)++`；**`mode==0` → `flags(hdr+16) \|= mask`（置位=阻止休眠）；`mode==2` → `flags &= mask`（清位=放行）**；再 `sub_6AB628C` 求值并返回结果（0 正常 / 1 求值失败） | [核] |
| `0x06AB63E2` | `ql_sleep_flags_group_delete` | `int f(void *hdr)` | `hdr==NULL`→0（空操作）；`hdr+4 != magic`→**2**；否则摘环、`count--`、free 并返回求值结果（0 正常 / 1 失败） | [核] |
| `0x06AB6450` | `ql_power_down` | `void f(u32 mode)`（noreturn） | mode==0 直接掉电；mode!=0 先 AT CFUN0 + 1 s 再掉电（`0x683FE14`）；不可返回 | [核] |
| `0x06AB64A2` | `ql_power_reset` | `void f(void)`（noreturn） | 停外设/延时 ~1 s 后复位；不可返回 | [核] |
| `0x06AB64EC` | `ql_get_powerup_reason` | `u32 f(void)` | 读 `0x6B215C8/C9/CA` 拼位 | [核] |
| `0x06AB655E` | `ql_get_powerdown_reason` | `u32 f(void)` | 读掉电原因寄存器/变量 | [核] |
| `0x06AB65C4` | `ql_set_AXI_in_idle` | `void f(u32 v)` | `*(u8*)0x6B32CC7=v`（唯一写者） | [核] |
| `0x06AB6340` | 内部 `sub_6AB6340` | `int f(void)` | 启动时清 wakelock 表 + 建 mutex（`quecMain` 调用） | [核] |
| `0x06ADA96E` | `ql_usb_get_connect_state` | `int f(void)` | thunk→`0x69F5A0E`：懒建 mutex `0x6B37E7C`（失败打 `"[USB Detect2]create mutex failed."` 返回 **-1**），读 `0x6B37E78`；**0=未连接 / 1=已连接**（setter `sub_69F64D0` 的 p3 调用点 `0x067CF72A`/`0x067CF778` 分别传 1/0） | [核] |
| `0x06ADA974` | `ql_usbdect_register_cb` | `int f(int (*cb)(int state))` | thunk→`0x69F5A42`：槽 `0x6B37E74` 非 0 或 `cb==NULL` → **-1**；否则存槽 → **0**；**只允许 1 个回调**；回调 `int cb(int state)`（setter `return slot(state)` 透传返回值） | [核] |
| `0x06ADA978` | `ql_usbdect_unregister_cb` | `int f(void)` | thunk→`0x69F5A56`：`0x6B37E74=0`；返回 **0** | [核] |
| `0x06A5465A` | `ql_eint_enable_wakeup` | `int f(u32 gpio, u32 flag)` | `gpio>=0x81`→日志+-1；否则 `0x6765A20(gpio)`+`0x676582A(gpio,flag)`；返回 0 | [核] |
| `0x06A5468A` | `ql_eint_disable_wakeup` | `int f(u32 gpio)` | `gpio<0x81` → `0x6765A20(gpio)`+`0x676599C(gpio,3)`、返回 **0**；`gpio>=0x81` → 日志 + **-1** | [核] |
| `0x06ADA2F6/364/390` | `ql_machine_wdt_init/feed/stop` | `int f(const int32_t cfg[3])`/`int f(void)`/`int f(void)` | 软件看门狗，配置指针指向保留字、重装秒数、初始秒数。停止异步完成，见 [外设文档第 3.7 节](pinout_periph.md) | [核] |
| `0x06AB659C` | `ql_get_battery_vol` | `u32 f(void)` | 电池电压 mv（`(6450*ADC(104))>>12`） | [核] |

> `ql_autosleep_enable`（0x06AB625E）与 `ql_sleep_flags_*` 的导出是**直接可调**的；`wakelock_*`/`create_wakelock`
> **不是 OSLO 导出**（那是 app `pm` 模块的 32 槽表封装，见 §6.2），纯 Rust 不应也无法直接调用。
> `ql_sleep_flags_create` 的节点由 OSLO 堆分配（`0x68092C2`），Rust 只需保存 `*out` 拿到的句柄指针（`set/delete`
> 的 `hdr` 就是它，不是 `&out`）；四个 `ql_sleep_flags_*`/`ql_autosleep_enable_safty` 都先取 OSLO 内部 mutex
> `0x6BDF3B4`（`sub_6AB624A`/`sub_6AB6256`）再操作环表 [核]。
>
> **外设 release 缺口**：OSLO 导出表 474 项里**没有** `ql_spi_release`/`ql_spi_close`/`ql_spi_deinit`/
> `ql_i2c_release`/`ql_i2c_close`/`ql_i2c_deinit`（名哈希扫描无条目、p0..p5 无对应字符串；
> SPI 导出只有 `ql_spi_init/write/read/write_read`，I2C 只有 `ql_i2c_init/write/read/write_ext/read_ext_delay`；
> 带 `deinit` 的只有 `ql_gpio_deinit`/`ql_adc_deinit`）。app 的 `SPI.close()`（`0x735D158`→`0x73922B0`）与
> `I2C.close()`（`0x735D310`）也只做表查找、不调 OSLO。因此 HAL 的 `release()` 只能是**软件状态复位**
> （清句柄/标记未初始化），需要重新使用时再调一次对应 `ql_*_init`；不能声称释放了 OSLO 内部资源。

### 6.2 三套“休眠/持锁”机制（不要混）

| 机制 | 位置 | 谁在用 | 与 DRX 关系 |
|---|---|---|---|
| **A. OSLO 内部 wakelock 环表** | `0x6BDF3A4..`（p4 BSS）；节点 24 B | `ql_autosleep_enable_safty`/`ql_sleep_flags_*`；启动清空，**stock 固件运行期无内部插入** | `safty=1` 且表空 → `ql_autosleep_enable(1)`；任一节点 flags!=0 → `enable(0)` |
| **B. APP `pm` 模块 32 槽表** | app BSS `0x746FB44+48n` | 原厂 MicroPython `pm.create_wakelock/lock/unlock/...`（`0x7361504` 等 Thumb 方法） | 与 OSLO/DRX **无关**；`pm.autosleep(x)` 只调 `ql_autosleep_enable_safty`（懒绑定 `0x073943CC`）；APP 启动不调用 |
| **C. quec sleep 引擎（真正决定 DRX）** | p4 `0x69F8EE0`/`0x69F8920`/`0x69F75FC`；全局 `0x6B3056C`(PMEnableSleep)、`0x6B32CC5`(SystemSleepEnable_flag)、`0x6B37EBA`(condition_bit)、`0x6B37EC4`(sleep 队列)… | OSLO 启动链自动创建（`quec_pm_task_init`）；USB/AT/业务事件驱动 | USB busy(`0x67D18BE`)→bit6；PMEnableSleep==0→bit0；AT/业务 tick→bit1..5；**不引用 A/B 表，也不显式比较 bit3**（bit3 与 DRX 合并点 [未]） |

### 6.3 USB 拔掉后进入 DRX 的前提

1. `PMEnableSleep`（`[0x6B3056C]`）=1：`quec_pm_task_init` 已置 1；若被 AT 关掉则 bit0 挂起。
2. USB 不再 busy：`quec_sleep_flag_check` 调 `0x67D18BE()`；busy 非 0 → bit6=1 阻止休眠；USB 拔出后 bit6 清零。
3. 其余业务/AT 条件位（bit1..5）按 tick 表（`0x6B37EF0`，由 `quec_ats_cmd_sleep_process` 等设置）到期清零。
4. 引擎判定 `SystemSleepEnable_flag` 非 0 → `Wakeup_Sleep_Task`/`quec_send_sleep_msg` 投递 sleep 消息 → 进入 sclk/DRX。
5. 不依赖 eth/RMII 状态；不需要 `ql_autosleep_enable`（`bit3`）也能由引擎进入睡眠（[未] 真机确认 bit3 是否在
   别的消费点影响 DRX；p4 引擎判据里未引用）。
6. USB 插入唤醒：`ql_eint_enable_wakeup(gpio,flag)`（USB 对应 gpio 编号/flag 语义 [未]）；`ql_usbdect_register_cb`
   用于收到拔插通知（仅 1 个回调）。

### 6.4 纯 Rust 建议调用序列

```text
/* 允许/禁止 OSLO 侧休眠（总闸；建议开机后调用一次，避免依赖 OSLO 默认状态） */
ql_autosleep_enable_safty(1);         // 表空 -> 求值为 enable(1)（清 condition bit3 + 通知）
/* 业务期间压住休眠（转发/传输时）： */
let h = ql_sleep_flags_create(&mut hdr, KEY);   // 0=成功
ql_sleep_flags_set(hdr, MASK, 0);              // flags |= MASK（置位=阻止休眠；safty=1 时生效）
... 业务 ...
ql_sleep_flags_set(hdr, MASK, 2);              // flags &= MASK（清位=放行）；mode 只接受 0/2
ql_sleep_flags_group_delete(hdr);              // 摘环 + free（hdr==NULL 为 0 空操作）
/* 观测 USB： */
ql_usb_get_connect_state();  ql_usbdect_register_cb(cb);
/* 电源/看门狗： */
/* 软件看门狗通过 HAL Wdt::start、feed 和 stop 使用，每次启动只尝试一次 */
ql_set_AXI_in_idle(0/1);  ql_eint_enable_wakeup(gpio,flag);
/* 不要：把 ql_autosleep_enable(1) 当开关；在常规业务误调 ql_power_down/reset（noreturn） */
```

* **eth/RMII 无需任何持锁/解锁**：无自动 wakelock；若转发期间不希望 DRX，用 sleep_flags 投票（或依赖
  `safty(0)` 强制禁止），否则 USB 拔掉+业务位到期后引擎可能进 DRX，以太网转发会中断（[推]，需上板验证）。
* 需要「RMII 开启/关闭是否影响休眠」的答案：**不影响**（无引用、无 wakelock）；硬件断电省电应走
  `set_down + autosleep(1)`（PHY EN_SLEEP_SW），与 DRX 各自独立。

---

## 7. Flash：FS_U/FS_B、ql_norflash 与 0x8F0000..0xE70000 占用

### 7.1 `ql_norflash_do_*`（p4 veneer → p3 真身）

```c
/* p4: 0x06AB6638 / 0x06AB663E / 0x06AB6644 / 0x06AB664A
   p3: 0x067E7606 / 0x067E7670 / 0x067E76FA / 0x067E79BC */
int ql_norflash_do_read (u32 addr, void *buf, u32 len, u32 flag);
int ql_norflash_do_write(u32 addr, const void *buf, u32 len, u32 flag);
int ql_norflash_do_erase(u32 addr, void *unused, u32 len, u32 flag);
int ql_norflash_do_erase_4k(u32 addr, void *unused, u32 len, u32 flag);
```

* **addr = 绝对 flash 偏移**（如 DFOTA 用 `0xB60000`）；**0 = 成功**，非 0 = 失败；`write/erase` 被拒时打印
  `"not allow erase"` 并返回 **0（=失败）**（不要按 POSIX 习惯读）。每次调用阻塞在全局 OSA 信号量
  `[0x6B2184C]`（`wait(-1)`/release，非递归）；无 RAM cache（[推]）。擦除粒度：erase=0x10000、erase_4k=0x1000。
* **唯一权限闸门 `sub_67E757E`**：只保护 **TIMH `0x0..0x1FFFF`、FS_B `0x720000..0x78FFFF`、`0xF50000..0xF5FFFF`**；
  其余全部允许擦（包括 FS_U/OSLO/APP/0x8F0000.. 空隙）。Rust 必须自建禁区表。
* 擦除记录区 `0xF00000`（64 KB，`Quec_FlashEraseRecord_step1` @`0x06A66FB0`，魔数 `0x54F7D60E`）记录对
  5 个窗口的擦除（记账回读校验窗口：`[0xAA0000,0xACFFFF]`、`[0xAD0000,0xE6FFFF]`、`[0xF80000,0xFBFFFF]`、
  `[0xA90000,0xA9FFFF]`、`[0xF60000,0xF70000]`）；**这些是记账校验窗口，不是保护闸门**。

### 7.2 FS_U / FS_B = littlefs v2；文件 API

| | FS_U（`customer_fs.bin`） | FS_B（`customer_backup_fs.bin`） |
|---|---|---|
| Flash | `0x00670000..0x00720000` | `0x00720000..0x00790000` |
| 大小 | 720,896 = `0xB0000` | 458,752 = `0x70000` |
| superblock | `block_size=0x1000`、`block_count=176`、magic `"littlefs"` @+0x28 | `block_size=0x1000`、`block_count=112`、magic `"littlefs"` |
| 裸擦保护 | **无**（`sub_67E757E` 不保护）→ 误擦即毁 | 有（OSLO 拒绝） |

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
* FDI 层用 FAT 风格元数据（dirent attrib/StartCluster/sector），OSLO p0..p5 无 `littlefs` 字符串（app 段才有）；
  `ql_fopen` 与 FS_U littlefs 卷是否同一卷 **未证实 [未]**，不要默认它必然落到 FS_U。
* `ql_fat_*` 22 个 = **FatFs over SDIO/SD**（`FAT_MountSD`）；`ql_fat_device_type_switch` = SD 卡拔插重初始化；
  与 FS_U/FS_B 无关。
* `quectel_nv_fat_*` = NVM 文件 API（`file_is_exist` `0x06A62078`、`write_file` `0x06A6208A`、`read_file` `0x06A622E2`、
  `delete_file` `0x06A628CE`）：
  底层 `ql_fopen/...`，落 FS_U；格式 `[16 B 头][data]`，头 `{1, ?, crc32(data), len|0x55000000}`（高字节 0x55='U'），
  读校验 CRC32/lengthflag；写时先读回比对相同则跳过。`*.nvm`（`PMIC_RTC_SETTING.nvm`、`net_status_cfg.nvm` 等）都在 FS_U。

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
* **TRFU**：BLF `[Reserved_Data]` + FBF TIM OPTION 表（`0x011C 'UFRT'`/`0x0124 Enabled=1`/`0x0128 Flash=0x00B60000`/
  `0x012C Magic=0x54524657`）三方一致；DFOTA 在 `0xB60000` 以 `0x3000` 擦写（`"ASROTA-F"`+`"WFRT"`+CRC32）。
* 9 项均占 1 个 4 KiB 页（描述表性质）；**是否逐页已写非空取决于实机，但布局已登记，不能当空白区**。

### 7.4 绝对不可擦禁区与唯一安全用法

| 区间 | 理由 |
|---|---|
| `0x000000..0x018698` | TIMH（TIM/OBM 启动记录，含 OPTION/TRFU/HTFX）+ OSLO 硬保护（`0x0..0x1FFFF`） |
| `0x030000..0x060000` | RBLI/RBLR/LOGO |
| `0x060000..0x670000` | **OSLO**（全部 `ql_*`）；OSLO 自身不保护，必须自己守 |
| `0x670000..0x720000` | **FS_U（littlefs）**；**无保护，裸擦即毁** |
| `0x720000..0x790000` | **FS_B（littlefs）** + OSLO 硬保护 |
| `0x790000..0x7D0000` | WIFI + CALW |
| `0x7D0000..0x8F0000` | GRBI + RFBN |
| **`0x8F0000..0xE6FFFF`** | OSLO 分区（4 子段）+ 9 项保留数据页/TRFU；**全部不要碰** |
| `0xE70000..0xF00000` | **APP**（本仓库；OSLO 不保护） |
| `0xF00000..0xF0FFFF` | 擦除记录区 |
| `0xF10000..0xF40000` | UPTE |
| `0xF50000..0xF5FFFF` | OSLO 硬保护（独立项） |
| `0xF60000..0xF6FFFF`、`0xF80000..0xFBFFFF` | OSLO 分区尾段/记账窗口 |

**唯一推荐**：规则配置/断网缓存全部走 **FS_U 上的 littlefs 文件**（`ql_fopen` 家族或 `quectel_nv_fat_*`）。
示例（掉电安全，文件名用**扁平名**，`ql_fopen` 不接受 `/`）：
`ql_fopen("eth_cfg.tmp","wb")` → `ql_fwrite(buf,1,len,fp)`（检查返回 == len）→ `ql_fclose(fp)`（close 才 flush）→
`ql_remove("eth_cfg.bin")` → `ql_rename("eth_cfg.tmp", "eth_cfg.bin")`；上电 `ql_stat` 存在性/大小校验（`st[1]`=size）；
可加 CRC32（复用 `quectel_nv_fat_*` 的 16 B 头格式）。**禁止** `ql_norflash_do_erase/write` 指向
`0x670000..0x790000` 或 `0x8F0000..0xE70000` 或任何上表区间。

---

## 8. 对「RMII 摄像头转发 RTU」的直接建议（硬件 + 固件）

1. **PHY 选型**：首选 **YT8512H（3.3 V IO）/ YT8512B / SZ18201**（OSLO 已支持，RMII 3.3 V 直连，无需电平转换）；
   不要选 YT8522H（ID 被 OSLO 拒绝 + 1.8 V 域与 OSLO 默认 3.3 V 冲突）；YT8521（0x11A）也可作备选但需确认 RMII/电压版本。
   硬件 PHYAD strap = **0**；`RST_N`（119）按 1.8 V 域处理（上电前禁上拉）；`REF_CLK` 由 PHY/外部 50 MHz 提供 [推]。
2. **固件路径**：OSLO 启动后 `emac_init_task` 完成 pinmux/时钟/3.3 V 域/PHY 复位 [推]；Rust 只需通过 FFI 调
   `yt8512h_ethnetif_register`（MAC/IP/mask/gw）→ `yt8512h_ethnetif_set_up`（等 link）→ 用 lwIP socket
   （`ec200a_hal::net` 已有 `lwip_*` 封装）做 TCP/UDP/HTTP 转发；`set_up/down` 可反复开关用于省电；
   硬件省电 = `set_down + autosleep(1)`，恢复 `autosleep(0) + set_up`。
3. **NAT/转发**：OSLO 已内置 4G↔LAN NAT（`ipfwd=1`、NAT 默认开）；基本转发无需 Rust L4 代理；若需要按端口做
   应用层代理（RTSP/ONVIF 端口白名单、断网缓存转发等），在 Rust 应用层实现 L4/TCP 代理即可（与 OSLO NAT 并存，
   或关 NAT 后独占转发）。
4. **低功耗**：eth/RMII 不持 wakelock；USB 拔掉后 DRX 由 quec 引擎按 `PMEnableSleep`/USB busy/AT 业务位决定。
   若转发业务进行中不希望休眠：用 `ql_sleep_flags_create/set` 持一个 flags!=0 的投票（或 `safty(0)` 硬压）；
   不转发/空闲时可释放并让引擎进 DRX。`ql_autosleep_enable_safty(1)` 建议显式调一次以清 bit3。
5. **存储**：规则配置/断网缓存只放 **FS_U littlefs**（`ql_fopen`/`quectel_nv_fat_*`）；绝不裸擦 flash；
   FS_U/FS_B 在升级时 `enable=0`，用户数据保留（但升级流程/回滚是否碰 FS 需真机确认 [未]）。
6. **FFI 落盘（下一步，不在本轮）**：`yt8512h_ethnetif_*` 13 个 + `ql_autosleep_enable_safty`/`ql_autosleep_enable`/
   `ql_sleep_flags_*`/`ql_usb_get_connect_state`/`ql_usbdect_register_cb`/`ql_eint_enable_wakeup`/
   `ql_fopen` 家族/`quectel_nv_fat_*`/`ql_norflash_do_*`（按需）→ `ec200a-sys` 常量 + 跳板 + `ec200a-hal` 封装；
   届时另提交并按铁律跑 4 个 app 的 `build.ps1`。

---

## 9. 未决项

1. `emac_init_task`（`0x067E22E8`）的创建点/是否由 OSLO 启动链自动创建（任务名串存在；未找到直接调用/指针表）[未]。
2. `[0xD401E804]` bit2 的 1.8 V/3.3 V 编码：仅由「手册默认 3.3 V + emac_init 传 1（清 bit2）」推断为 bit2=0→3.3 V [推]；无寄存器手册 [未]。
3. MDIO 底层 `*(dev+16)`（MII base）来源未在 `emac_init` 赋值；实际 PHY 地址已证实为 0（非 31）[核]，但 base 初始化路径 [未]。
4. `REF_CLK` 50 MHz 确切来源（外部 PHY/晶振）与 MDIO 上拉/PHYAD strap 电路需按所选 PHY 数据手册确认 [推]/[未]。
5. `set_defult_network_card`/`node_list` 的完整控制流（IDA 未识别完整函数边界，关键常量已确认）[未]。
6. YT8522H 是否在某个未导出/未扫描的 OSLO 路径被支持：p2/p3/p4 字符串与 `eth_phy_startup` 均无 0x4f51/8522/8531 证据 [核→否]；但其 Linux 驱动初始化细节未在 OSLO 中；外部 ID 依据 Linux mainline [外部]。
7. `[0x6B51BD4]` 镜像初值 = 7 的语义（autosleep 状态标志）[未]。
8. `condition bit3`（`ql_autosleep_enable` 目标）在 quec/DRX 引擎之外的消费点未定位；bit3 与 DRX 的合并关系 [未]。
9. 原厂 usb-detect 回调（`0x69F5A42` 注册的 `+0x0C`）实际调用点、USB 唤醒 EINT 编号/flag 语义 [未]。
10. 9 个保留数据页的实际内容（NVM/校准？）需实机 dump；FS 文件 `name_max` 需实机测（`ql_fopen` 路径已确认只接受无分隔符的扁平名）[未]。
11. `Quec_FlashEraseRecord` 的 `X`↔块号换算关系、描述表 `+0x08/+0x0C` 字段语义 [未]。
12. `ql_fopen`（FDI 层，FAT 风格 dirent/attrib/cluster 元数据）与 FS_U littlefs 卷**是否同一卷**未证实：OSLO p0..p5 无 `littlefs` 字符串（app 段才有），`ql_fopen` 的落盘目标与 `*.nvm` 归属需实机确认 [未]。

---

## 10. 证据索引（均在 `tools/scratch/`，已 gitignore）

| 主题 | 汇总（草稿） | 脚本/原始输出 |
|---|---|---|
| 以太网/PHY | `eth_eth_findings.md` | `eth_eth_*.py`、`eth_eth_*.out.txt`（p2/p3/p4 扫描、PHY ID/ext-reg、netif、NAT、hw、PM 交叉）；外部参考 `_motorcomm.c` |
| 低功耗 | `eth_pm_findings.md` | `eth_pm_s*.py`、`eth_pm_s*.out.txt` |
| Flash | `eth_flash_findings.md` | `eth_flash_*.py`、`eth_flash_*.out.txt`（FBF/LFS/描述表/闸门/DFOTA/NVM） |
| ABI 复核（FS/SPI-I2C release/PM/UART-GPIO） | `abi_verify_findings.md` | `abi_verify_*.py`、`abi_verify_*.out.txt`（导出表名哈希扫描、p3/p4 反编译反汇编、路径校验、FD 表/stat 布局、UART dcb/cb） |
| 归档依据 | `../ec200a_fw/{REPORT.md,REPACK_FORENSICS.md,QL_SYMBOLS.md,modules_full.txt,docs/Quectel_EC200A系列_QuecOpen_硬件设计手册_V1.2-1.txt}` | 只读引用 |
| 导出/符号表 | `docs/oslo_exports.csv`、`docs/ql_symbols.csv` | `yt8512h_*` 13 项、`low_power`/`flash_fs` 各接口 |

> 本轮为静态只读调研；所有 **[核]** 结论来自反编译/字节/表项，**未上电验证**；硬件打样后需按 §8 做真机
> 核对（PHY 探测日志 `[emac]...`、link 状态、`set_up/down` 反复开关、`autosleep` 省电、NAT 转发、FS_U 读写、
> USB 拔插 DRX）。
