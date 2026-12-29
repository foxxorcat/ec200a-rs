# 4G 驻网 / PDP / lwIP 最小闭环 ABI 调研（BETA0002 / BETA0905）

> 实测蜂窝 PDP IPv4 已替换为 RFC 5737 文档地址，跨记录保持一一对应。

> 范围：纯 Rust APP 替换 QuecPython APP 后，要打通「SIM → 驻网 → PDP 数据拨号 → lwIP TCP/UDP」所需的
> OSLO 导出函数、精确签名、结构体布局、常量与调用顺序。静态证据与实板记录分列。
>
> 底座：BETA0002（FBF `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin`）/ OSLO `FALCON_CP_MIFI_TX_lzma.bin`。
> 导出入口取自 [`docs/abi/oslo_exports.csv`](../abi/oslo_exports.csv)（`oslo_addr` 为偶地址，运行期函数指针 = `oslo_addr | 1`，
> 即 CSV 的 `fn`）；OSLO 段基址：p2=`0x06570000`（lwIP）、p4=`0x069F0000`（`ql_*` 与数据拨号）、
> p5=`0x06B02F58`（数据/BSS），见 [`docs/abi/memory_map.md`](../abi/memory_map.md) §3.1。
>
> 证据等级标注（全文统一）：
> * **[核]** 由 IDA 反编译/反汇编或原始字节直接核对（给出地址），或有标明版本的真机记录。
> * **[推]** 由 APP 调用点 / OSLO 调用链推断（给出调用点地址），签名或语义未逐条反汇编确认；
> * **[未]** 静态无法确认，或本轮未追到，下一轮需实测/补查。
>
> IDA 工作副本（只读归档的拷贝，归档原 DB 未打开）：`tools/scratch/net_ida/{oslo_p2,oslo_p4,app}.dec*`
> （headless `ida_eval.py` + idalib；本机 `mcp__ida__*` 连接被拒）。脚本与输出：`tools/scratch/net_*.py` /
> `net_*.out.txt`（第一轮 `net_{p2,p4,app}_*`；第二轮 `net_ida_p{2,p4}*.py`、`net_ida_app*.py`、
> `net_{p2,p4,app}*.out.txt`、`net_find*.py` / `net_scan_imm.py`，清单见 §6）。
>
> 对应 FFI 落盘：`crates/ec200a-sys/src/{addr.rs,ffi.rs}`（`QL_*`/`LWIP_*`/`NETIF_GET_DEFAULT_NW` 常量 +
> `OSLO_THUMB_STUB` + 声明，含 `ql_nw_wait_register`）。
>
> 真机状态：`examples/net_demo` 的 4G 驻网与显式 PDP 拨号已实测成功（分配 `ip=198.51.100.11`）；
> `DNS example.com` 645 ms、`SYNC example.com` 1350 ms、`ASYNC example.com` 640 ms 均返回 HTTP 200 OK。
> 在 `0a23218` 构建上，`[async] 7:recv` 期间 `net alive` 心跳持续输出、`reactor` 计数稳定递增。
> `4721b65` 已在 RNDIS 上验证本地监听、HTTP 转发和连续 3 次 HTTPS 转发，PC 严格校验证书，见 [§4.5](#45-ipv4-tcp-监听与接入)。
> 以太网 RMII/低功耗/Flash 安全区另见 `docs/abi/eth_pm_abi.md`。

---

## 0. 结论速查

1. **驻网（attach/register）是自动的**：OSLO 自己管 modem/RIL；原 APP 的 `net`/`sim` 模块只**查询**状态
   （`ql_nw_get_reg_status`、`ql_sim_get_card_status`），不存在「APP 调某函数去注册」的路径。**[核]**
2. **「驻网成功」判据 [核]**：`ql_nw_get_reg_status(out48)`（`0x06AB1FAA`）的 48B = 两块 24B；两块各自的
   第一个字段就是 3GPP `stat`：**`out[0]`（u32，取低字节）** 与 **`out[24]`（u8）**，值 **`1`=本地注册、
   `5`=漫游注册** → 成功；`0/2/3/4` = 未注册/搜索中/拒绝/未知（标准 `+CEREG`/`+CGREG` stat 语义）。
   证据：OSLO 自己的 `ql_nw_wait_register(timeout_s, domain)`（`0x06AB3536`）与自动拨号监听
   `datacall_connect_network_listen_task`（`0x06AB5402`）都只认 `==1 || ==5`；`domain 0` 只查 `out[24]`、
   `domain 1` 只查 `out[0]`、`domain 2` 两者。`out[24]` = **PS（分组域）** 注册状态（拨号任务用它；
   对应 `AT+CGREG?`），`out[0]` = **LTE/EPS** 注册状态（对应 `AT+CEREG?`；两域命名对应关系 **[推]**）。
   判据：`(out[0]&0xFF)∈{1,5} && out[24]∈{1,5}`，或直接 `ql_nw_wait_register(timeout_s, 2)==0`
   （内部按 ≤20 s 分片睡眠；0=只查一次；`0xFFFFFFFF`=永久；0=成功/1=超时）。详见 §3.2。
3. **PDP 不是无条件自动激活的**：OSLO 有自动拨号监听线程（`datacall_connect_deel_task`，日志
   `listening network!` / `start datacall!` / `datacall reconnect!`），但它受**每 SIM 的 auto-connect 标志**
   `[0x6F11B74 + 436*(sim-1)]` 控制；该标志**只由 `ql_set_auto_connect(sim, enable)` 写**，
   镜像里没有静态初始化（位于 OSLO 运行期 RAM，未核对 BSS 清零/NV 加载）。原 APP 的 **C 启动代码从不调用
   `ql_start_data_call`/`ql_set_auto_connect`**；只有 Python 层 `dial.start(...)` / `dial.setAutoConnect(...)`
   才会调用。**[核]**
4. 因此纯 Rust APP **必须显式拨号**（推荐直接 `ql_start_data_call`，或先 `ql_set_auto_connect(sim,1)` 再轮询）。
   最稳的最小序列（默认同步模式，内部等驻网 + 激活 PDP 后返回）：

   ```text
   ql_nw_wait_register(60, 2)                                               // 等两域都注册（1/5）；0=成功
   ql_start_data_call(sim_id=1, ip_version=0, apn, user, pass, auth_type)  // 0=成功，-1=失败（阻塞）
   ql_get_data_call_info(1, 2, &info84)                                     // info.v4.state==1 即已激活；取 IP/DNS
   lwip_socket / lwip_connect / lwip_send(to) / lwip_recv(from) / lwip_close
   ```

   详见 §1、§4。
5. 原 APP 的拨号实现链（可直接照抄调用顺序）：`dial` 模块表 `0x73D3EF4` → `dial.start` `0x736093C` →
   `app_datacall_start` `0x738FF88` → `ql_get_data_call_info`（查状态）→ `ql_set_data_call_asyn_mode` →
   `ql_stop_data_call` → `ql_wan_start(回调)` → `ql_start_data_call(6 参)`。**[核]**
6. **第一参是 1 基数据槽索引（1..8）**。HAL 的 `sim_id` 沿用原有命名，第二参 `ip_version` 选择 IP 协议。`ql_start_data_call`
   校验 `1..8`；`ql_get_data_call_info`/`ql_set_auto_connect` 还接受 `0xFF`（但 `ql_get_data_call_info` 传 255
   会越界，别传）；`ql_stop_data_call` 只接受 `1..8`。三者与 `ql_set_auto_connect` 共用同一张 8 槽 × 436 B 表
   `0x6F11B74`。默认用 `1`。详见 §2.2/§5.3。
7. lwIP 侧不需要 APP 做 `lwip_init`（OSLO 启动即初始化）；`lwip_*` 失败返回 `-1`，错误码用
   `ql_get_soc_errno()` 读（`0x06AD9C50`，无参，返回 `*(u16*)0x6B521F0`）。**[核]**
8. **lwIP fd / fd_set / 非阻塞 connect [核]**：`lwip_socket` 从 128 项 × 44 B 的 socket 表
   （`0x6EEA4F8`）里 **从索引 0 起**分配 → **fd = 0..127，无 `LWIP_SOCKET_OFFSET`**（fd 可以等于 0；
   无效用 -1 表示）。`fd_set` = 32 B 位图，**位下标就是 fd 本身**（`bits[fd>>3] |= 1<<(fd&7)`，
   不减去 offset）；`maxfdp1 = fd+1`。`lwip_select` 的**写就绪** = socket 的 `sendevent` 计数 != 0
   （`sock+12`；事件回调 `0x65FB53C` 在 SENDPLUS(2) 置 1、SENDMINUS(3) 清 0）；连上后
   HAL 等到写/异常就绪后同时检查 `lwip_getTcpState(fd)==4`（ESTABLISHED）和 `SO_ERROR==0`。
   原厂 APP 建连路径仅等待 `select`。详见 §3.5、§4.2。
9. `ql_sim_get_card_status` 的 `*status` 是 0..20 的复合码（由 modem 内部 `gSimStatus` + SIM 状态机
   映射，上电初值 `20`）。APP `sim.getStatus()` 基本透传（20→21）。**[核]** 查询 IMSI、ICCID 要求
   该状态等于 1，实际驻网以 `ql_nw_wait_register` 成功为准。详见 §3.2 及 [蜂窝诊断](cellular_abi.md)。

---

## 1. 启动后网络状态与 PDP 激活责任

### 1.1 原 APP 的模块分工（谁调用了拨号 API）

`app.dec` 是原 QuecPython APP 的 C 镜像（`0x07330000`），模块表见归档 `modules_full.txt`：

| 模块 | 表地址 | 与本主题相关的入口 | 说明 |
|---|---|---|---|
| `dial` | `0x73D3EF4` | `start` `0x736093D`(5..7 参)、`stop` `0x73608A5`、`setAutoConnect` `0x7360835`、`setAsynMode` `0x7360521`、`setCallback` `0x7360545`、`getInfo` `0x7360619`、`getApn` `0x7360491`、`setDnsserver` `0x73603E1`、`getAddressinfo` `0x736031B`、`useAttachApn` `0x736037D` | **PDP/APN 的唯一显式入口**（Python 用户脚本调用） |
| `net` | `0x73D4E34` | `getState` `0x7363635`、`getApn` `0x73627A5`、`setApn` `0x73628E9`、`getConfig`/`setConfig`、`setModemFun`、`getSignal`… | 只读状态/配置；`getState` 返回 2 个 6 元组（见 §3.2） |
| `usocket` | `0x73D5B7C` | `socket`/`connect`/`send`/`recv`/`close`/`settimeout`… | 直接包 `lwip_*` 与 `netif_*`（见 §2.3） |
| `sim` | `0x73D5374` | `getStatus`/`getImsi`/… | 只读 SIM 状态 |

关键结论（均为 **[核]**）：

* **`ql_start_data_call` 的 APP 侧调用点只有一处**：`0x7390118`（`ldr r4,=0x07392BB9; blx r4`，即懒绑定
  wrapper `0x07392BB8`），位于函数 `app_datacall_start` `0x738FF88`（`0x738FF88..0x7390026`）。
  该函数只被 `0x7360A72`（`dial.start` 的 C 实现 `0x736093C`）调用；`dial.start` 只经 `dial` 模块表暴露给
  Python，**启动路径不调用**。
* `app_datacall_start` 内各 wrapper 调用点（`ldr r3,=wrapper|1; blx r3` 形式）：

  | 调用点 | 目标（wrapper → OSLO） | 说明 |
  |---|---|---|
  | `0x738FFA0` | `ql_get_data_call_info`（`0x07392C74` → `0x06AB587E`） | 先查 `info.v4.state`/`v6.state` 是否已激活 |
  | `0x7390040` / `0x739005C` | `ql_set_data_call_asyn_mode`（`0x07392CE8` → `0x06AB6008`） | 若全局异步标志 `[0x746EDE8]==1`：先切 0（同步）→ 停旧呼叫 → 再切回 1 |
  | `0x7390050` | `ql_stop_data_call`（`0x07392C04` → `0x06AB5E5E`） | `ql_stop_data_call(sim, ip_version)` |
  | `0x73900FE` | `ql_wan_start`（`0x07392CB4` → `0x06AB5874`） | 注册数据呼叫状态回调（仅一次） |
  | `0x7390118` | `ql_start_data_call`（`0x07392BB8` → `0x06AB59A4`） | 6 个实参，见 §2.2 |
  | `0x73901B0` | `ql_set_auto_connect`（`0x07392C3C` → `0x06AB5FBC`） | `dial.setAutoConnect` 路径（`0x7390180` 起的小函数） |
  | `0x73901C6` | `ql_set_data_call_asyn_mode` | `dial.setAsynMode` 路径 |

* 回调注册：`sub_738FF58` `0x738FF58`（由 `0x7360570` 调用）在 `[0x746EDE9]==0` 时执行
  `ql_wan_start(sub_738FF10)`，并把上层回调存到 `[0x746EDEC]`。`sub_738FF10` `0x738FF10` 是 OSLO 回调的
  APP 适配层：日志 `"call_cb: profile%d status=%d"`，`*(u8*)(216*profile + 0x746E725) = (status==1)`，
  再转给 `[0x746EDEC]`。[核] `0x06AB3C30` 保存 R0 到 R5，在 `0x06AB3C44` 以 `(R5-1)*436` 查槽，
  `0x06AB3C8C` 分支将 R5 原值放回 R0 再尾调 #127。此路径返回 1 基数据槽号，Rust 保留原 CID 和状态。
* 原 APP 的 `dial` 模块 C 入口 **没有任何启动期调用者**（`dial.start` `0x736093C` 的 BL 调用者扫描为 0，
  只被模块表以函数指针引用）；`app_datacall_start` 只被 `dial.start` 调用（BL 扫描：唯一调用点 `0x7360A72`）。

### 1.2 OSLO 侧：自动拨号监听线程与 auto-connect 标志

在 p4（`0x06AB3C00..0x06AB6200`）反编译出数据拨号状态机（均为内部函数，不在导出表）：

| 地址 | 名称（日志串） | 作用 |
|---|---|---|
| `0x06AB420E` | `quec_check_datacall_param` | 校验 sim/profile/ip_version/auth/apn（`AT+QICSGP=%d` 读回、`ims.` APN 拒绝等）；写 400 字节参数块 |
| `0x06AB496E` | `quec_start_data_call` | 组装 `+QICSGP` 命令、`datacall_mutex_lock [cid=%d]`，日志 `profile_idx:%d; ip_version:%d; apn_name:%s; username:%s; password:%s; auth_type:%d` |
| `0x06AB4EF8` | `datacall_connect_task` | 拨号线程体：`data call network register wait ... [cid=%d]` → `data call connecting ... [cid=%d]` → `AT+QICSGP`/`get pdn info` |
| `0x06AB54C0` | `datacall_connect_deel_task` | **自动拨号监听线程**（线程名 `network_listen_task`）：`listening network! [cid=%d]`；满足条件时 `start datacall! [cid=%d]` 并创建 `connect_task`（`sub_6AB4EF8`）；断线时 `stop datacall!`/`datacall reconnect!` |
| `0x06AB5874` | `ql_wan_start`（导出） | 10 字节：`[0x6BDF390] = arg; return 0`（保存 WAN 状态回调） |
| `0x06AB5FBC` | `ql_set_auto_connect`（导出） | `auto_connect[sim-1] = enable`（sim 1..8；`0xFF` = 8 个 SIM 全写） |
| `0x06AB6008` | `ql_set_data_call_asyn_mode`（导出） | `[0x6BDF38C] = (u8)mode; [0x6BDF394] = arg2; return 0` |
| `0x06AB59A4` | `ql_start_data_call`（导出） | 见 §2.2；创建/复用监听线程 `datacall_connect_deel`（`0x6AB54C0`），向队列 `0x6BDF39C` 投递 `start` 消息；**同步**等结果（默认）或异步立即返回 |

* 每 SIM 数据拨号控制块：`base = 0x6F11B74 + 436*(sim-1)`（`0x6AB5AD0`: `movs r0,#109; muls r4,r0;
  ldr r0,=0x6F11B74; add r5,r0,r4,lsl #2`，`109*4=436`）；`+0` = auto-connect 字节；`+432`/`+428` 等为
  信号量/队列指针。**[核]**
* 全局异步/回调块 `0x6BDF38C`（p5 初值 **`00 00 01 00 00 00 00 00 ...`**，`oslo_p5.bin` 偏移 `0xDC434`）：
  `+0` = asyn_mode（初值 0 = **同步**）；`+2` = 懒初始化标志（初值 1，首次 `ql_start_data_call` 建
  mutex/queue 后清 0，`0x6AB5A9C`）；`+4` = `ql_wan_start` 保存的回调；`+8` = `ql_set_data_call_asyn_mode`
  第 2 参；`+12/+16/+20` = mutex/queue 句柄。**[核]**
* 自动拨号标志 `[0x6F11B74+436*(sim-1)]` 在镜像中**没有静态初值**：全 6 段扫描 `0x6F11B74` 字面量只出现在 p4 的
  7 处（`0x6AB3F8C/0x6AB4538/0x6AB4BB0/0x6AB50D4/0x6AB55D8/0x6AB5BD4/0x6AB61B8`，均在上述数据拨号函数与
  `ql_set_auto_connect` 的常量池里），没有任何启动代码写它。该地址在 OSLO 镜像末 `0x06BF9854` 之外
  （运行期 RAM），**默认值是 0（BSS）还是由 NV/文件系统加载，本轮无法静态确认 → [未]**。
* 因此：**不能假定上电自动激活 PDP**。建议 Rust APP 显式调用（顺序与结果见 §4.1）。
  * 若希望沿用 OSLO 的自动重连/监听：先 `ql_set_auto_connect(1, 1)`，再轮询 `ql_get_data_call_info` 直到
    `v4.state==1`（`0x6AB54C0` 的监听线程会在驻网后 `start datacall!`）。
  * 若自己掌控时序：直接 `ql_start_data_call(1, 0, apn, user, pass, auth)`（默认同步，阻塞到成功/失败）。
    该函数自己会创建监听线程 `datacall_connect_deel` 并触发 `start datacall!`（投递消息为 **[推]**）；
    监听线程 `case 2`（`start datacall!`）不检查 auto-connect 标志（**[核]**，只查
    `436*(sim-1)+0x6F11D14` 任务已运行标志），故显式调用不依赖 auto-connect（**[推]**）。
    `ql_set_auto_connect` 的唯一写者仍是 APP/`dial.setAutoConnect`；监听线程在 `0x6AB54D6` 取 `0x6F11B74`
    基址，重连分支使用该标志。
* 反向证据：全 OSLO 6 段扫描（Thumb BL 目标 + 32-bit 字面量）显示 **OSLO 内部没有任何代码调用
  `ql_start_data_call`/`ql_stop_data_call`/`ql_wan_start`/`ql_set_auto_connect`/`ql_set_data_call_asyn_mode`/
  `ql_datacall_get_apn`/`ql_set_lwip_dns`/`ql_get_lwip_dns`**——这些只是给 APP/外部用的 API；自动拨号走的是
  内部 `quec_*`/`datacall_*` 函数。**[核]**（扫描脚本 `tools/scratch/net_oslo_scan.txt` 思路见 §6）

<a id="qiact-cid1"></a>

#### COM15 激活 CID 1 与 APP 状态核对

[核] BETA0905 的 `+QIACT` 描述表在 `0x06B25680`，入口 `0x06A171C6`。区分三个状态，驻网成功后仍须核对后两项。

| 观测 | 依据 | 判定范围 |
|---|---|---|
| SIM 与注册 | `sim=1 reg=1/1 registered=true` | 可驻网，仍可能没有业务 IPv4 |
| `AT+QIACT?` | `0x06A17248 → 0x06A89628` 提交消息 7，`0x06A8A70C` 遍历 `0x06EFF650 + 652×(cid−1)` 的 `+0x221` 活动态 | 只列运行表中的活动上下文。仅返回 `OK` 时没有活动项 |
| APP #126 | `0x06AB5916 → 0x06A8B332(cid)` 取 netif 绑定态，`0x06AB5928 → 0x06A5F3D8` 取 IPv4 | `ip_version=0` 与 `2` 共用 `+8`、`+16` 这条 IPv4 路径。要求 `v4.state=1` 和非零地址。v6 状态位单独不足以证明 IPv6 可达 |

[核] `AT+QIACT=1` 只给 CID。`0x06A172B8 → 0x06A16E8E` 比对当前 APN 和 RAM profile，失配分支可解除旧绑定、清理运行态。工作线程 `0x06A15CF8` 按需经 `0x06A8B8D2 → 0x06A8B790 → 0x06A8BE98` 查询 `CGCONTRDP`，必要时发起 `CGACT`。`0x06A15DC6/0x06A15E46` 与 #126 调用相同的 `0x06A8B332`，需要绑定时经 `0x06A8B630` 请求，事件回调经 `0x06A8B308` 更新 `0x06EFF340 + 49×(cid−1) + 0x2D`。底座内部有等待和重试，主机只提交一次激活。

[核] `CGACT` 入口 `0x065AD3F8` 经 `0x06610C34` 提交组 7 的 `0x0D`，或经 `0x066104F8` 用已有参数提交 `0xD1`。该调用链未见设置 profile、#123 的改配分支或 [#200 的持久化请求](../hal/roadmap_and_gaps.md#cellular)（组 7 的 `0xAA → 0x90F3B → 0x0601E90A`，记录 `0x2D10`）。[推] 对现有配置仅作本次会话激活。应先确认共享 CID 无其他控制者，已有活动项就不再激活。[未] 未跟踪基带后台全部介质写入，也未通过断电验证配置留存。

[核] 2026-12-28，BETA0905 EVB 的外部 `accept-demo` 未主动拨号。首次 `NET` 已注册，CID 1 的 `v4=0 v6=0 ip_present=false`，因此返回 `WouldBlock`。保持同一镜像，COM15 首查无活动项，单次激活后回查为 `1,1,1` 且取得 IPv4。APP 以 `ip_version=2` 回读 `v4=1 v6=1 ip_present=true`，随后通过[公网 UDP 验证](#43-udp-收发)。两次 `NET` 均以 `0xA5` 预填 100 B，`read_default_apn` 返回 5 B，余下 95 B 全零。两次 LTE 快照均为原始 1、flag 0 一条、服务 1、邻区 0、未知 0。未记录 APN 内容。[未] 本次无重复服务项或非零 flag，无法用这两次观测验证真实邻区判重。

### 1.3 APN 从哪来

| 途径 | 函数 | 行为（[核]） |
|---|---|---|
| modem 默认 APN（`AT*CGDFLT`） | `ql_nw_get_apn(buf, idx<2)` `0x06AB3960` | 发 `AT*CGDFLT?`，取字段 1 拷入 `buf`；0=成功，1=失败 |
| 写回 modem 默认 APN | `ql_nw_set_apn(apn, idx<2)` `0x06AB3898` | 读 `AT*CGDFLT?` 各字段，把字段 1 换成 `apn`，再 `AT*CGDFLT=1,...` 写回；0=成功，1=失败（`idx` 只做 `<2` 校验，具体含义 **[未]**） |
| PDP 上下文 APN（`AT+CGDCONT?`） | `ql_datacall_get_apn(src, idx, out, sim_id)` `0x06AB608C` | `src==2`：读 `AT+CGDCONT?` 第 2 字段到 `out`；`src==3`：从缓存（`436*(sim-1)+0x6F11D0C` 标志）拷 APN；0=成功，-1=失败；`idx` 必须 0/1 |
| 调用方直接给 | `ql_start_data_call(..., apn, user, pass, auth)` | APN/user/pass 各最多 128 字节（`strncpy` 到 436 字节控制块：`+16`/`+145`/`+274`，auth 在 `+404`） |

原 APP 的 `net.getApn`/`dial.getApn` 走 `ql_nw_get_apn`（wrapper `0x07394310`，调用点 `0x7390BC0`）；
`ql_datacall_get_apn` 的 wrapper `0x07392D62` 在 APP 中**无调用者**（只有常量池/名字引用）→ 该 API 在本
APP 中未使用。

[核] BETA0905 #201 的 `0x06AB39AA…39BA` 从 100 B 临时区取字段 1，向外复制最多 99 B **不含尾零**，没有目标容量参数。[HAL](../../crates/ec200a-hal/src/net/cellular.rs) 在共享 AT 事务内只传清零的 `[u8;100]`，用首个 NUL 截定内容。成功返回字节数并清零目标余部，短切片报 `BufferTooSmall`，异常填满 100 B 无 NUL 报 `InvalidArg`，所有错误保持目标不变。`APN_CAPACITY` 为 99，返回值不保证输出切片内另留 NUL。`net_demo` 只在成功且为空时使用网络默认值，读取失败或非 UTF-8 时不拨号，手动 `DIAL` 也不先停已有连接。日志隐藏配置值。

[核] #200 固定写 `AT*CGDFLT=1,...` 并请求持久更新 NVRAM 记录 `0x2D10`。HAL 不提供运行态写 APN 的封装。#123 自身也可能改 `QICSGP` 并请求 CFUN 4→1，#124 可中断链路。详见[配置副作用与证据链](../hal/roadmap_and_gaps.md#cellular)。[未] #132 两条路径的实际最大写长仍须单独确认，不作为读取失败的回退。

---

## 2. 最小函数清单（地址 + 精确签名 + 返回/阻塞语义）

> 约定：地址为 BETA0905 导出表 `oslo_addr`（偶）；调用时用 `oslo_addr | 1`（Thumb）。
> 签名中 `u8/u32` 为寄存器宽度；AAPCS：r0..r3 + 栈。凡标 **[推]** 的签名由 APP 调用点/参数校验反推，
> 未做完整反编译确认。

### 2.1 SIM / 驻网 / 网络状态（p4）

| 函数 | oslo_addr | 签名 | 返回 | 证据 |
|---|---|---|---|---|
| `ql_sim_get_card_status` | `0x06A56208` | `int ql_sim_get_card_status(int *status)` | 恒返回 0；`*status` 为 0..20 的复合码（内部 `gSimStatus`+SIM 状态机→码表，上电初值 20，见 §3.2） | 反编译 `0x6A56208`（switch + 映射）**[核]**；APP 包装 `0x7390C94` 把 `!=0` 当错误、把 20→21 透传 **[核]**；「就绪」码 **[未]** |
| `ql_nw_get_reg_status` | `0x06AB1FAA` | `int ql_nw_get_reg_status(void *out48)` | 0=成功；1=`out48==NULL`；填 48B=两块 24B；`out[0]`/`out[24]` 为两域 3GPP stat（1/5=已注册），见 §3.2 | 反编译 `0x6AB1FAA`：`if(a1==0) return 1;` 拷 24+24B **[核]**；字段语义由 `ql_nw_wait_register`/拨号任务用法确认 **[核]** |
| `ql_nw_wait_register` | `0x06AB3536` | `int ql_nw_wait_register(u32 timeout_s, u32 domain)` | 0=已注册，1=超时/错误；`domain 0`→查`out[24]`、`1`→查`out[0]`、`2`→两者；`timeout_s`：0=单次检查、`0xFFFFFFFF`=永久、其它按 ≤20 s 分片睡眠 | 反编译 `0x6AB3536`；调用 `ql_nw_get_reg_status` 并判 `==1||==5` **[核]**；导出 CSV idx 对应 `0x06AB3537` |
| `ql_nw_get_apn` | `0x06AB3960` | `int ql_nw_get_apn(char *buf, u32 idx)` | 0=成功，1=失败（`idx>=2` 或 AT 失败） | 反编译 `0x6AB3960` **[核]** |
| `ql_nw_set_apn` | `0x06AB3898` | `int ql_nw_set_apn(const char *apn, u32 idx)` | 0=成功，1=失败 | 反编译 `0x6AB3898` **[核]** |
| `ql_nw_get_signal_strength` | `0x06AB2150` | `int ql_nw_get_signal_strength(i32 *out9)` | 0 成功，1 失败 | **[核]** 36 B，4 B 对齐，见 [九字信号快照](cellular_abi.md) |
| `ql_nw_get_csq` | `0x06AB1E36` | `int ql_nw_get_csq(u32 *out)` | 0 成功，1 失败 | **[核]** 同步 AT，返回首个数值，99 表示未知 |
| `ql_nw_get_operator_name` | `0x06AB1F40` | `int (Operator *out)` | 四字段全空时失败 | [核] 74 B，长名、短名、MCC、MNC 各 33、33、4、4 B |
| `ql_nw_get_config` / `ql_nw_set_config` | `0x06AB1DC0` / `0x06AB1EC6` | **[未]** | — | 仅登记 |
| `ql_nw_add_event_handler` | `0x06AB352C` | `int (void (*cb)(u32,const void*,u32,void*),void *ctx)` | 0 | [核] 仅存 cb 和 ctx，注册事件 1/2 各借用 24 B 载荷 |
| `ql_sim_add_event_handler` | `0x06A56BB8` | `int (void (*cb)(u32,void*),void *ctx)` | 0 | [核] flag 1 插入、2 移除，详见 [回调 ABI](../abi/qpy_onchip_abi.md#44-三类回调的调度和所有权) |
| `ql_sim_get_imsi` / `ql_sim_get_iccid` | `0x06A562C6` / `0x06A56312` | 均为 `int (u8 *out, u32 capacity)` | 0 成功，1 失败 | **[核]** 要求 `ql_sim_get_card_status` 输出 1，容量不足可截断，见 [蜂窝诊断](cellular_abi.md) |
| `ql_dev_get_imei` | `0x06AC9EA4` | `int ql_dev_get_imei(u8 *out, u32 capacity)` | 0 成功，1 失败 | **[核]** 按实际长度复制，不保证尾零 |

> 注：`ql_nw_get_reg_status` 的 48B 来源（反编译 `0x6AB1FAA`）：块 1 取 `24*v7 + 0x6F110D0`（新鲜）或
> `24*v7 + 0x6F11160`（陈旧），块 2 取 `0x6F11100/0x6F11118`（新鲜）或 `0x6F11190/0x6F111A8`（陈旧），
> 两组基址各 `+48*v7`；`v7 = (*(u8*)0x6B378D5 == 0)`（0/1 两套状态），新鲜度 = `now_sec - [0x6BDF2B8] <= 20`
> （`now_sec` 由 `0x66695BC` 取；块 1 另看 `[0x6BDF2B0]`、块 2 看 `[0x6BDF2A8]`）。字段语义见 §3.2。
>
> [核] `ql_nw_add_event_handler` 的 `bx lr` 在 `0x06AB3534`，相邻的 `ql_nw_wait_register` 从 `0x06AB3536` 独立开始。

### 2.2 数据拨号 / PDP / APN（p4）

| 函数 | oslo_addr | 签名 | 返回 / 阻塞 | 证据 |
|---|---|---|---|---|
| **`ql_start_data_call`** | `0x06AB59A4` | `int ql_start_data_call(u8 sim_id, u8 ip_version, const char *apn, const char *username, const char *password, u8 auth_type)` | **0=成功，-1=失败**；默认**同步阻塞**（等 `connect_task` 结果）；`ql_set_data_call_asyn_mode(1,0)` 后立即返回 | 反汇编 `0x6AB59A4..0x6AB5E5E`：`r7=a1`（先原样传给 `ql_get_data_call_info(a1,a2,&info84)`，随后 `subs r0,r7,#1; cmp r0,#8; bcc` → **1..8**）、`r6=ip_version`(0/1/2)、`r2=apn`→`+16`、`r3=user`→`+145`、`[sp+0xA0]=pass`→`+274`、`[sp+0xA4]=auth`(<4)→`+404`；`r4=109*(a1-1); base=[0x6F11B74]+(r4<<2)` = `0x6F11B74+436*(a1-1)`；APP 调用点 `0x739010A..0x739011A` 完全一致 **[核]** |
| **`ql_stop_data_call`** | `0x06AB5E5E` | `int ql_stop_data_call(u8 sim_id, u8 ip_version)` | 0=成功，-1=失败 | 反汇编 `0x6AB5E5E`：`(a1-1)<8`（**无 255**）且 `a2<=2` 且 `[0x6BDF398]!=0`；`436*(a1-1)` 槽里读 event flag（`+0x1AC`/`+0x1B0`）并投递 `{sim, cmd=3, ip_version}` 到 `[0x6BDF39C]` 队列；APP 调用点 `0x7390050` 传 `(sim, state+4)` **[核]** |
| **`ql_get_data_call_info`** | `0x06AB587E` | `int ql_get_data_call_info(u8 sim_id, u8 ip_version, void *info84)` | 0=成功，-1=失败（`sim` 非 1..8 且非 255、`ip_version>2`、`info==NULL`）；`memset(info,0,84)` 后填 §3.3；**`info[0]=a1` 回显** | 反编译 `0x6AB587E`：`(a1-1)<8 \|\| a1==255`；**注意 255 通过范围检查后会按 `436*(255-1)` 越界索引**（别传 255）；APP 调用 `0x7390134`→`0x738FFA0`（`sim, 2, &info`）**[核]** |
| `ql_set_auto_connect` | `0x06AB5FBC` | `int ql_set_auto_connect(u8 sim_id, u8 enable)` | 0=成功，-1=失败；`sim_id` 1..8 或 `0xFF`（全部） | 反编译 `0x6AB5FBC`：`(a1-1)<8 \|\| a1==255`；255 → `for v3 in 0..7: *(u8*)(0x6F11B74+436*v3)=a2`；否则 `*(u8*)(0x6F11B74+436*(a1-1))=a2`。**与 start/stop/info 同一张 8 槽表、同一 1 基语义** **[核]** |
| `ql_set_data_call_asyn_mode` | `0x06AB6008` | `int ql_set_data_call_asyn_mode(u8 mode, u32 arg)` | 0（恒成功）；`mode=1` 异步、`0` 同步；`arg` 存 `0x6BDF394`（APP 恒传 0，语义 **[未]**） | 反汇编 `0x6AB6008`：`[0x6BDF38C]=mode; [0x6BDF394]=arg; return 0` **[核]** |
| `ql_wan_start` | `0x06AB5874` | `int (void (*cb)(u32 cid,int status))` | 0，写 `0x06BDF390` | [核] 只注册，典型 1 上线、0 离线或失败。外层事件锁可能仍持有 |
| `ql_datacall_get_apn` | `0x06AB608C` | `int ql_datacall_get_apn(int src, u32 idx, char *out, int sim_id)` | 0/-1；`src` 2=`AT+CGDCONT?` 读，3=缓存；`idx<2` | 反编译 `0x6AB608C`（varargs 是 `push {r0-r3}` 造成的伪影） **[核]** |
| `ql_get_lwip_dns` | `0x06AB603C` | `int ql_get_lwip_dns(u32 sim_id, char *out64)` | 0/-1；`AT*NETDNS=%d` 应答拷入 `out`（字符串） | 反编译 `0x6AB603C` **[核]** |
| `ql_set_lwip_dns` | `0x06AB6012` | `int ql_set_lwip_dns(u8 sim_id, u32 dns1, u32 dns2)` **[推]** | 0/-1；先调 `0x06602F1A(sim-1, dns1, dns2)`，再 `sub_6A89BA2(sim, dns1, dns2)` | 反编译 `0x6AB6012`：`if (MEMORY[0x6602F1A]((u8)(a1-1), a2, a3)) return -1; sub_6A89BA2(a1,a2,a3); return 0;`；APP 包装 `0x73902F4` 要求 `a2==0` 后传 `(sim, dns1, dns2)` **[推]** |
| `ql_get_netif_data_speed` | `0x06AB613C` | `(u32 *rx, u32 *tx)`，上层返回值 [未] | [核] `0x06585BEC/0x06585BB0` 先写 RX、再写 TX，过期可清缓存 | 被动观测使用 [驱动计数器](net_firewall_abi.md) |
| `ql_get_soc_errno` | `0x06AD9C50` | `int ql_get_soc_errno(void)` | 返回 `*(u16*)0x6B521F0`（lwIP errno） | 反汇编 6 字节 **[核]** |

补充说明（**[核]**）：

* `ql_start_data_call` 先 `ql_get_data_call_info(sim, ip_version, &info)`（`0x6AB59C8`）；若
  `info.v4.state==1 || info.v6.state==1`（`[sp+0x1c]`/`[sp+0x30]`）→ 日志
  `please stop current PID` 并返回 -1（**必须先 `ql_stop_data_call`**）。
* 校验顺序：`sim_id` 1..8 → `ip_version` 0/1/2 → `auth_type` < 4 → 按 `[0x6BDF38C+2]` 懒建
  mutex/queue/flag（`datacall_mutex create fail` / `datacall_connect_queue create fail` /
  `datacall_context flag create fail`）→ 校验参数（`quec_check_datacall_param`）→ **创建监听线程
  `datacall_connect_deel`**（`0x6AB5A86`：`ql_rtos_task_create` 风格，栈 4096，优先级 74，名字串 `0x6AB5C90`，
  入口 `0x6AB54C0`）→ 向队列投递 `start` 消息（**[推]**，队列与监听线程共享 `0x6BDF39C`）→ 同步等待
  （`0x6AB5DE8` 附近）或异步直接返回（`0x6AB5E0A`: `ldrb r0,[0x6BDF38C]; if (mode!=0) return 0`）。
* 监听线程 `datacall_connect_deel_task` `0x6AB54C0` 是消息分发器（`sub_6A85D5E(0x6BDF39C, msg16, 16, -1)`）：
  `type=1` → `listening network!` 起 `network_listen_task`（`0x6AB5402`）；`type=2` → `start datacall!`
  起 `connect_task`（`0x6AB4EF8`）；`type=3` → `stop datacall!` 起 `disconnect_task`（`0x6AB53AA`）；
  `type=0` → `datacall reconnect!`。`connect_task` 内先 `data call network register wait ...`（等驻网，带
  `data call network register wait timeout`），再 `data call connecting ...`。**[核]**
* 同步等待超时值本轮未追（`sub_6A86D90` 的参数 3/8 语义 **[未]**）；若等待超时/失败返回 -1。**建议 APP 侧再包一层
  总超时（如 30–60 s）并重试**。
* 成功路径返回 0（`0x6AB5E54` 附近）；所有失败路径 `mov r0, r5`（r5=-1）。

### 2.3 lwIP socket API（p2）

> 这些函数是 lwIP 2.x `sockets.c` 的移植（命名 `lwip_*`）；签名按 AAPCS + APP 调用点/反编译确认。
> 失败统一返回 `-1`，errno 由 `ql_get_soc_errno()` 读取（lwIP 惯例）。**[核]**（除非另标）

| 函数 | oslo_addr | 签名 | 说明 |
|---|---|---|---|
| `lwip_socket` | `0x065FD884` | `int lwip_socket(int domain, int type, int protocol)` | 返回 **fd=0..127**（socket 表 `0x6EEA4F8`，128×44 B，从索引 0 起分配；**无 `LWIP_SOCKET_OFFSET`**；fd 可为 0）或 -1（errno 105 ENOBUFS / 22 EINVAL / 9）；`type` 1=STREAM、2=DGRAM（反编译 switch） **[核]** |
| `lwip_bind` | `0x065FBBBA` | `int lwip_bind(int s, const struct sockaddr *name, socklen_t namelen)` | `namelen` 必须 16 或 24；family 必须 2/10（`0x65FBC8E`/`0x65FBC92`） **[核]** |
| `lwip_connect` | `0x065FC0C2` | `int lwip_connect(int s, const struct sockaddr *name, socklen_t namelen)` | 0=已连接；-1+errno。非阻塞时 netconn 返回 `-5 (ERR_INPROGRESS)` → `errno=115`（EINPROGRESS）；APP 判据 `v9==-1 && errno!=115`（`0x7365390` 区域）；阻塞 socket 等握手完成 **[核]** |
| `lwip_listen` | `0x065FC4C6` | `int lwip_listen(int s, int backlog)` | **[核]** TCP 成功返回 0，负值失败时读 errno。backlog 限在 0..255，见 §4.5 |
| `lwip_accept` | `0x065FB662` | `int lwip_accept(int s, struct sockaddr *addr, u32 *addrlen)` | **[核]** 成功返回新 fd（可为 0）。非阻塞且队列空时返回 -1、errno=11。IPv4 地址长 16 B，见 §4.5 |
| `lwip_send` | `0x065FD6AE` | `int lwip_send(int s, const void *data, size_t size, int flags)` | 标准 |
| `lwip_sendto` | `0x065FD358` | `int lwip_sendto(int s, const void *data, size_t size, int flags, const struct sockaddr *to, socklen_t tolen)` | APP 调用点 `0x73651A6`：`(fd, data, len, 0, &sa, 16)`；`tolen` 用 16 **[核]** |
| `lwip_recv` | `0x065FCF66` | `int lwip_recv(int s, void *mem, size_t len, int flags)` | = `lwip_recvfrom(s,mem,len,flags,NULL,NULL)`（18 B thunk）；返回 `>0` 字节 / **`0`=对端关闭（FIN）** / `-1`+errno（`11`=EAGAIN 暂无数据）；APP 以 `errno==11` 重试 **[核]** |
| `lwip_recvfrom` | `0x065FC6B4` | `int lwip_recvfrom(int s, void *mem, size_t len, int flags, struct sockaddr *from, socklen_t *fromlen)` | 同上；`from`/`fromlen` 可同时为 NULL（APP 的 recv 包装 `0x73953E8` 只传 3 参）；APP 调用点 `0x7364ECA`/`0x736538C`；TCP 的 `0`=FIN，UDP 的 `0` 是空包。TCP 由 APP `v22==0 → 置 EOF 标志` 确认 **[核]** |
| `lwip_read` / `lwip_write` | `0x065FCF58` / `0x065FDB7E` | `int lwip_read(int s, void *mem, size_t len)` / `int lwip_write(int s, const void *data, size_t size)` | APP 的 TCP 收发用到 `lwip_write`（`0x7364FB0` 等） |
| `lwip_close` | `0x065FBEEA` | `int lwip_close(int s)` | 成功 `0`（errno 清 0）；失败 `-1`+errno（无效 fd→`9` EBADF；`netconn_close` 失败→`err2errno` 映射）；fd 128..255（第二 socket 表）只清标志并返回 0 **[核]** |
| `lwip_shutdown` | `0x065FE622` | `int lwip_shutdown(int s, int how)` | **[核]** #239，`how=1` 只关写。0 成功，负值读 errno，非 TCP/未连接还可能直接返回 95/107，见 §4.5 |
| `lwip_getsockname` | `0x065FE984` | `int lwip_getsockname(int s, struct sockaddr *addr, u32 *len)` | **[核]** #242，取本地端点。IPv4 传容量 16，0 成功，负值读 errno。见 §4.5 |
| `lwip_select` | `0x065FDF5C` | `int lwip_select(int maxfdp1, fd_set *readset, fd_set *writeset, fd_set *exceptset, struct timeval *timeout)` | 返回就绪位数 / 0 超时 / -1 错误（errno 9）；`fd_set`=32 B 位图（**位下标=fd**）、`timeval`={u32 sec,u32 usec}；`maxfdp1`=循环上界（传 `fd+1`）；写就绪=`sendevent!=0`、读就绪=`lastdata!=0\|\|rcvevent>0`、异常=`errevent!=0`；详见 §3.5 **[核]** |
| `lwip_ioctl` | `0x065FF7E2` | `int lwip_ioctl(int s, u32 cmd, void *argp)` | `cmd==0x8004667E`（FIONBIO）：`*(int*)argp!=0`→置 `conn+50` bit1（非阻塞），否则清；返回 0。`cmd==0x4004667F`（**FIONREAD**）：输出使用清零的 u32，UDP 按首包总长解释，见第 4.3 节。返回 0。其它 cmd→`-1`+errno `38`；`argp==NULL` 或无效 fd→`-1`（22/9）**[核]** |
| `lwip_fcntl` | `0x06600892` | `int lwip_fcntl(int s, int cmd, int arg)` | `cmd=3`(F_GETFL) 返回 `(conn+50)>>1 & 1`（0/1）；`cmd=4`(F_SETFL) 仅接受 `arg∈{0,1}`：1=置非阻塞（`conn+50` 的 bit1=0x2）、0=清，返回 0；`arg>>1!=0`→-1；其它 cmd→-1；无效 fd→-1。**`O_NONBLOCK=1`**；fcntl 不写 errno（反汇编 `0x6600914..0x66009AC` **[核]**）；详见 §3.5 |
| `lwip_setsockopt` | `0x06600344` | `int lwip_setsockopt(int s, int level, int optname, const void *optval, socklen_t optlen)` | `level=0xFFF`(SOL_SOCKET)：`SO_REUSEADDR=4`(len 4)、`SO_KEEPALIVE=8`(len 4)、`SO_SNDTIMEO=0x1005`/`SO_RCVTIMEO=0x1006`(len 4 或 8，`timeval`)、`0x1007` 等；`level=6`(IPPROTO_TCP)：`TCP_KEEPIDLE/INTVL/CNT=3/4/5`(len 4)。APP 实测：`setsockopt(fd,0xFFF,4,&int,4)`、`(fd,0xFFF,8,&1,4)`、`(fd,0xFFF,0x1005/0x1006,&{0,100000},8)`、`(fd,6,3/4/5,&int,4)` **[核]** |
| `lwip_getsockopt` | `0x065FF2E6` | `int lwip_getsockopt(int s, int level, int optname, void *optval, socklen_t *optlen)` | `level=0xFFF` 接受 optname `2(SO_ACCEPTCONN),4,8,0x20,0x100,0x200,0x400,0x800,0x1000,0x1002,0x1007,0x1008,0x100E,0x2000`（均要求 `*optlen>=4`）、`0x80`（len≥8）、`0x1005/0x1006`（len 4 或 8）、`0x100A`（len≥4）；`level=6` 走 TCP 选项；`level=41` 走 IPv6。APP 只用 `(fd,0xFFF,2)`（SO_ACCEPTCONN）和 `(fd,6,11)` **[核]**。`SO_ERROR=0x1007` 取值和清除见 §4.2 **[核]** |
| `lwip_getaddrinfo` | `0x0664F900` | `int lwip_getaddrinfo(const char *node, const char *service, const struct addrinfo *hints, struct addrinfo **res)` | 16 B thunk：`sub_664F4A4(node, svc, hints, res, netif=0)`；0=成功，非 0=lwIP `EAI_*`；成功需 `lwip_freeaddrinfo` **[核]** |
| `lwip_getaddrinfo_with_pcid` | `0x0664F910` | `int lwip_getaddrinfo_with_pcid(const char *node, const char *service, const struct addrinfo *hints, struct addrinfo **res, u8 pcid)` | 第 5 参 `pcid` **1 基**：`netif = netif_find_by_pcid((u8)(pcid-1))`，`netif ? 0x683CA90(netif+0xBC) : 0` 作为第 5 参交给核心；APP 传 `1` **[核]** |
| `lwip_freeaddrinfo` | `0x0664EF2E` | `void lwip_freeaddrinfo(struct addrinfo *ai)` | 语义 `void`：沿 `*(ai+28)`（`ai_next`）逐节点 `memp_free(12, node)`；`NULL` 不处理；r0 残留最后一次 free 的返回值，调用方忽略 **[核]** |
| `lwip_getTcpState` | `0x06600978` | `int lwip_getTcpState(int s)` | `sock=get_socket(s)`；无效/`conn==NULL`/非 TCP（`conn->type>>4 != 1`）/无 pcb → `-1` 且 `errno=9`；否则返回 `*(u8*)(tcp_pcb+0x3D)`（lwIP `tcp_state`：0 CLOSED、1 LISTEN、2 SYN_SENT、3 SYN_RCVD、**4 ESTABLISHED**、5 FIN_WAIT_1、6 FIN_WAIT_2、7 CLOSE_WAIT、8 CLOSING、9 LAST_ACK、10 TIME_WAIT）。APP 以 `<=3` 视为未建立（`0x7364F1A`）**[核]**（5..10 的名称按 lwIP 标准，**[推]**） |
| `netif_find_by_pcid` | `0x06628200` | `struct netif *netif_find_by_pcid(int pcid)` | 0 基；返回 netif 或 NULL（`sub_6628200` → `sub_662816E(0, pcid)`）；APP 传 `(u8)(sim_map-1)` **[核]** |
| `netif_get_default_nw` | `0x06ACB0A6` | `struct netif *netif_get_default_nw(void)` | 读 `[0x6B51F50]`：非 0 且 `0x683CA90(netif+212)<<31`、`0x683CA90(netif+216)<<31` 均非 0（两个标志位都置位）才返回该 netif，否则 NULL；APP 用它决定 `lwip_getaddrinfo` vs `_with_pcid`（`0x736523C`/`0x7365BD2`）**[核]** |
| `inet_pton` / `inet_ntop` | `0x06649802` / `0x06649658` | `int inet_pton(int af, const char *src, void *dst)` / `const char *inet_ntop(int af, const void *src, char *dst, socklen_t size)` | 标准（APP `0x73654DC` 等） **[推]** |
| `ipaddr_addr` / `ipaddr_aton` / `ipaddr_ntoa` | `0x066485C0` / `0x066484AC` / `0x06648652` | lwIP `ip_addr_t` 版本（`u32 ipaddr_addr(const char*)` 等） | 仅登记，签名未核对 **[未]** |
| `lwip_gethostbyname` | `0x0664EF08` | **[未]** | 仅登记 |

**TLS 1.2 客户端**使用 OSLO 的 mbedTLS 导出。对象跨度、认证选项和回调签名见 [TLS ABI](tls_abi.md)。
HAL 通过自定义 BIO 复用已有的非阻塞 TCP 和 lwIP 锁。厂商 `mbedtls_net_*` 路径还会调用
`ql_get_data_call_info`（`0x6AD4972` 调用点），本封装不依赖该路径。

---

## 3. 结构体字节布局与常量

### 3.1 `sockaddr_in`（16 字节；BSD 风格带 `sin_len`）

由 APP 构造（`sub_7365464`，`0x736549E..0x73654B6`）与 lwIP 读取（`lwip_bind` 读 `[r5,#1]` 作 family，
`0x65FBC14`；`lwip_connect` 同样）核对：

| 偏移 | 大小 | 字段 | 值 / 字节序 |
|---|---|---|---|
| +0 | 1 | `sin_len` | APP 不设置（0/残留）；lwIP 不检查 |
| +1 | 1 | `sin_family` | `2`=AF_INET，`10`=AF_INET6（**注意在 +1，不在 +0**） |
| +2 | 2 | `sin_port` | **网络字节序**；APP 用 `rev16`（`__rev16`）→ 需 `htons`（ARMv7-R 可 `rev16`） |
| +4 | 4 | `sin_addr` | **网络字节序** u32（IPv4）；APP 取 `netif+16` 或 `inet_pton` 结果 |
| +8 | 8 | `sin_zero` | 0 |

* `sockaddr_in6`（AF_INET6=10）：APP 用 24 字节缓冲（`v21=10`、`v22=rev16(port)`、后 16 字节地址），
  本轮未细核 IPv6 布局；**建议只做 IPv4**（**[未]** IPv6 细节）。
* `addrlen`：`lwip_bind` 只接受 **16 或 24**（`0x65FBC8E..0x65FBC94`）；APP 的 `bind` 传 **24**、`sendto`
  传 **16**（`0x7365186` `mov.w r8,#16`）；`connect` 传 `addrinfo.ai_addrlen`。**建议统一传 16**（IPv4）。
* `sockaddr` 本身无独立用途；`getsockname/getpeername/accept` 输出同布局（16 字节）。

### 3.2 `ql_nw_get_reg_status` 输出（48 字节）与 `ql_sim_get_card_status` 状态码

**48 字节输出**（`ql_nw_get_reg_status(void *out48)`，`0x06AB1FAA`）：两块 24 字节，`out[0..23]`（块 1）+
`out[24..47]`（块 2）。两块各自**第一个字段**就是 3GPP 注册状态 `stat`，这是 OSLO 自己判定「已注册」用的字段：

| 偏移 | 大小 | 字段 | 值 / 判据 | 证据 |
|---|---|---|---|---|
| **+0** | u32（低字节） | **块 1 `stat`**（LTE/EPS 域，`+CEREG` 语义） | **`1`=本地注册、`5`=漫游注册**；`0` 未注册、`2` 搜索中、`3` 拒绝、`4` 未知 | `ql_nw_wait_register` 判 `v10[0]==1\|\|5`（domain 1/2）；`ql_nw_get_reg_status` 拷自 `0x6F110D0` **[核]**；「LTE/EPS」命名 **[推]** |
| +4 | u32 | 未定（位置/小区类） | — | **[未]** |
| +8 | u32 | 未定 | — | **[未]** |
| +12 | u8 | 未定（AcT 类） | — | **[未]** |
| +16 | u32 | 未定 | — | **[未]** |
| +20 | u32 | 未定（`stat==0` 时的回退值） | — | **[未]** |
| **+24** | u8 | **块 2 `stat`**（PS/分组域，`+CGREG` 语义） | **`1`=本地注册、`5`=漫游注册**（同上枚举） | `ql_nw_wait_register` 判 `v11==1\|\|5`（domain 0/2）；自动拨号 `datacall_connect_network_listen_task`（`0x6AB5402`）直接读 `out[24]` 判 `1/5` 后才启动 PDP；`ql_nw_get_reg_status` 拷自 `0x6F11100`/`0x6F11118` **[核]** |
| +28 | u32 | 未定 | — | **[未]** |
| +32 | u32 | 未定 | — | **[未]** |
| +36 | u8 | 未定 | — | **[未]** |
| +40 | u32 | 未定（`stat==0` 时的回退值） | — | **[未]** |
| +44 | u32 | 未定 | — | **[未]** |

**「已注册」判据（推荐，[核]）**：`(out[0] & 0xFF) == 1 || 5` **且** `out[24] == 1 || 5`（两域都注册）；
或直接调 OSLO 自己的等待函数 `ql_nw_wait_register(timeout_s, 2) == 0`。`ql_nw_wait_register` 的 `domain`：
`0` → 只看 `out[24]`（PS；OSLO 拨号任务用 `domain=0`），`1` → 只看 `out[0]`，`2` → 两者都要。
`timeout_s`：`0`=只查一次；`0xFFFF_FFFF`=一直等；其它值内部按 `min(剩余,20)` 秒分片，在 event flag
`[0x6BDF2A0]` 上睡眠（`ql_rtos` 事件等待）后重查；返回 `0`=已注册、`1`=超时。它是**任务上下文阻塞**调用。
> 说明：3GPP `stat` 只有 `1`/`5` 被 OSLO 视为成功；`0/2/3/4` 是标准 `+CEREG`/`+CGREG` 枚举（**[推]**，本镜像
> 只核到 `1/5` 与 `dialer_Check_NW` 的 `1/5` 判断；`0x6AB3536`/`0x6AB5402` 只比较 1 与 5）。
> 上电初期两域可能先为 0，随后变 1/5；`ql_nw_get_reg_status` 内部还有「新鲜/陈旧」两套状态块
> （`[0x6BDF2B8]` 等时间戳、`[0x6B378D5]` 选 0/1 套），对调用者透明，无需关心。

APP `net.getState`（`0x7363634`/`0x7363635`，`[核]` 反编译）把 48B 重排成两个 6 元组返回：
`tuple1 = (out[0], out[4], out[8], out[12], out[16], out[0]?out[0]:out[20])`、
`tuple2 = (out[24], out[28], out[32], out[36], out[24]?out[24]:out[40], out[44])`——即 **`tuple1[0]` 与
`tuple2[0]` 就是上述两个 `stat`**。其余字段（位置/小区/原因值等）静态未追到写入方，**[未]**，不要依赖。
`net.getState(simId)` 的 `simId` 只接受 `0..1`（`0`=默认；APP 校验失败报
`invalid value, simId should be in [0~1].`）；该值只用于校验，`ql_nw_get_reg_status` 本身没有 SIM 参数
（`sub_73909D8` 忽略它，只把 48B 缓冲传给 `ql_nw_get_reg_status`）。

**`ql_sim_get_card_status(int *status)`**（`0x06A56208`，`[核]` 反编译）：返回恒 `0`；`*status` 由 modem 的
两个内部量联合映射——`gSimStatus = [0x6B37148]`、SIM 状态机/`pin state = [0x6B3714A]`（`processDevStatusInd`
日志 `sim status %d, pin state %d`）：

* `pin state` → `*status`：`0 → (gSimStatus==0 ? 1 : 不写)`；`1,0x11 → 2`；`2 → 8`；`3,0x12 → 3`；`4 → 9`；
  `5 → 4`；`6 → 10`；`7 → 12`；`8 → 14`；`9 → 16`；`0xA → 5`；`0xB → 11`；`0xC → 13`；`0xD → 15`；
  `0xE → 17`；`0xF → 6`；`0x10 → 7`；`0x13..0x18 → 19`；`0x19 → (gSimStatus!=0 ? 20 : 1)`；`0x1A → 18`；
  `0x1C(28) → 0`；其它（含上电初值 `0x23`）→ `20`。
* `pin state==28` 且 `gSimStatus==1` 时 `processDevStatusInd` 打印 `sim removed` → **`status==0` = 未插卡/移除** **[核+推]**。
* **`status==1` 很可能 = 正常/就绪**（`gSimStatus==0` 且 `pin state` 为 `0` 或 `0x19`）**[推]**；
  其余码是 PIN/PUK/网络拒绝等细分状态（**具体含义 [未]**，本轮未追到 `pin state` 枚举定义）。
* 上电早期（`gSimStatus=1, pin=0x23`）读到 **20**（未知/未就绪）。
* APP `sim.getStatus`（`0x7390C94`）把 `ql_sim_get_card_status` 的 `0→0`、`1..19→同值`、`20→21` 透传，
  返回给 Python。**net_demo 建议**：打印 `status` 不作硬判据，等 `ql_nw_wait_register` 成功；若必须用，
  以 `status==1` 作「就绪」候选、`status==0` 作「无卡」，并在上机时核对（`status` 在 2..19 时可继续等，
  超时后报错）。

### 3.3 `ql_data_call_info_s`（84 字节，`ql_get_data_call_info` 填充）

`[核]` 反编译 `0x6AB587E` + helper 身份（`0x6A5F3D8`/`0x6A5F4DC`/`0x6A5F5DC`/`0x6A5E444` 的日志串）：

| 偏移 | 大小 | 字段 | 来源 / 证据 |
|---|---|---|---|
| +0 | 4 | `sim_id` | `*a3 = a1` |
| +4 | 4 | `state`（公共状态） | `*(u32*)(436*(sim-1)+0x6F11B78)` |
| +8 | 4 | **`v4.state`** | `sub_6A8B332(sim)`；`ql_start_data_call` 日志 `info.v4.state=%d`；**==1 表示已有激活的 PDP** |
| +12 | 4 | `v4.<reserved>` | `*(u32*)(436*(sim-1)+0x6F11B7C)`（语义 **[未]**） |
| +16 | 4 | **`v4.ip`** | `quec_soc_get_ipv4v6_local_addr`（`0x6A5F3D8`，日志 `local IPv4 addr`）；网络字节序 u32 |
| +20 | 4 | **`v4.dns1`** | `quec_soc_get_ipv4v6_pri_dns_addr`（`0x6A5F4DC`，`IPv4 pri dns addr`） |
| +24 | 4 | **`v4.dns2`** | `quec_soc_get_ipv4v6_sec_dns_addr`（`0x6A5F5DC`，`IPv4 sec dns addr`） |
| +28 | 4 | **`v6.state`** | `sub_6A8B332(sim)`；日志 `info.v6.state=%d` |
| +32 | 4 | `v6.<reserved>` | 同 +12 |
| +36 | 16 | `v6.ip`（全局 IPv6） | `quec_soc_get_ipv6_global_addr`（`0x6A5E444`） |
| +52 | 16 | `v6.dns1` | `sub_6A5F4DC(sim, 10, ...)` |
| +68 | 16 | `v6.dns2` | `sub_6A5F5DC(sim, 10, ...)` |
| 合计 | **84** | | `memset(a3,0,84)`（`0x6AB588E`） |

* `ip_version` 选择：`0`=只填 v4 段（+8..+24），`1`=只填 v6 段（+28..+80），`2`=都填（APP 用 2）。**[核]**
* 原 APP 的包装 `sub_73901DC`（`0x73901DC`）把 84 字节映射到自己的 84 字节结构：`out[0]=sim; out[1]=info[1];
  out[2]=info[2]; out[3]=0; out[4..6]=info[4..6]; out[7]=info[7]; out[8]=0; out[9..20]=info[9..20]`（即清掉
  `v4/v6` 的 reserved 字段）。**[核]**
* **v4 地址/DNS 字节序**：取自 lwIP netif 的 `u32`（`0x6A5F3D8` 里 `inet_ntop(2, v29, ...)`），即网络字节序；
  直接写入 `sockaddr_in.sin_addr` 即可（无需再 `htonl`）。**[推，基于 inet_ntop 调用]**

### 3.4 `addrinfo`（32 字节）与 `lwip_getaddrinfo`

**`addrinfo` 布局 [核]**（`addrinfo_填充函数 0x664EF84` 写节点 + APP `sub_736527C` 读 `res+20`/`res+16`）：

| 偏移 | 大小 | 字段 | 说明 |
|---|---|---|---|
| +0 | 4 | `ai_flags` | 结果恒 0（节点内存先 memset 0） |
| +4 | 4 | `ai_family` | 结果 = `2`（IPv4）或 `10`（IPv6） |
| +8 | 4 | `ai_socktype` | 结果 = `hints.ai_socktype`（`hints==NULL` 时 0） |
| +12 | 4 | `ai_protocol` | 结果 = `hints.ai_protocol`（`hints==NULL` 时 0） |
| +16 | 4 | `ai_addrlen` | 结果 = **16**（IPv4）或 24（IPv6） |
| +20 | 4 | `ai_addr` | **指向同一块分配内的 `sockaddr_in`：`ai_addr = node+32`**（**不是**独立 malloc；IPv4 16B / IPv6 24B）；`ai_addr[0]=sin_len=16`、`[1]=sin_family=2`、`[2..3]=sin_port`（网络序）、`[4..7]=sin_addr`（IPv4）；IPv6：`[0]=24`、`[1]=10`、`[2..3]=port`、`[8..23]=addr` |
| +24 | 4 | `ai_canonname` | 仅 `AI_CANONNAME` 时指向 `node+32+addrlen`，否则 0 |
| +28 | 4 | `ai_next` | 下一节点或 0；**`lwip_freeaddrinfo` 沿它释放** |

**`hints`（32 字节）[核]**：
* 必须先 **清零 32 B**（APP：`memset(hints,0,32)`）；核心只读 `+0/+4/+8/+12`，其余忽略。
* `+0 ai_flags`：`0x1`（`AI_PASSIVE`，`node==NULL` 时给通配地址）与 `0x4`（`AI_NUMERICHOST`，不做 DNS，
  直接解析数字地址）会被检查；APP 不设（=0）。
* `+4 ai_family`：**只接受 `0`（不限）/`2`（AF_INET）/`10`（AF_INET6）**，其它值直接失败（核心
  `sub_664F4A4` 开头校验）；APP 不设（=0）。
* `+8 ai_socktype`：**APP 恒填 `1`（SOCK_STREAM）**（`0x73651EC`：`zero 32B; hints[2]=1`）；UDP 填 `2` 或 0
  （核心只把它抄进结果，不做过滤）。
* `+12 ai_protocol`：APP 不设（=0）。

**用法与错误码 [核]**：
```c
u8 hints[32] = {0}; *(u32*)(hints + 8) = 1;      // ai_socktype=SOCK_STREAM；UDP 用 2
u8 *res = 0;
int eai = netif_get_default_nw() ? lwip_getaddrinfo(host, svc, hints, &res)
                                 : lwip_getaddrinfo_with_pcid(host, svc, hints, &res, 1);
if (eai != 0 || !res) return;                        // 失败时不解引用 res
// res 节点：ai_addr = *(u8**)(res+20)，ai_addrlen = *(u32*)(res+16)
lwip_freeaddrinfo(res);
```
* `node` 可为域名或数字串（`AI_NUMERICHOST` 时只解析数字）；`service` 为端口字符串（核心 `atoi` 风格，
  合法范围 1..65535，否则失败）。`res` 必须非 NULL；成功写 `*res`。
* 失败返回 lwIP `EAI_*` 非零码（不是 `-1`，也不设 `errno`）；`res` 置 NULL。
* `lwip_freeaddrinfo` 是 `void`（返回 r0 值无意义）；逐节点 `memp_free`，`NULL` 安全。
* **`pcid`**：`lwip_getaddrinfo_with_pcid` 的第 5 参 **1 基**：`netif_find_by_pcid((u8)(pcid-1))`；找到则
  把 `0x683CA90(netif+0xBC)` 作为第 5 参传给核心（临时指定网卡），找不到传 0（回退默认）。APP 传 `1`。
  `netif_find_by_pcid` 本身是 0 基。`lwip_getaddrinfo` 是 16 B thunk：`sub_664F4A4(node, svc, hints, res, 0)`。
* 默认网卡：`netif_get_default_nw()` 非 NULL（有已激活 PDP 的 netif）→ 普通 `lwip_getaddrinfo`；
  否则 APP 用 `_with_pcid(..., 1)`；APP 在 `netif_get_default_nw()==0` 时还会把新 socket `bind` 到
  `netif_find_by_pcid(pcid-1)` 的本地 IP（`netif+16`=IPv4、`netif+68`=IPv6 16B；`0x7365B38`）。

### 3.5 `fd_set` / `timeval` / `lwip_select` / `lwip_fcntl` / `lwip_ioctl`

**`fd_set` = 32 字节（256 位）**，位编号标准：`fd_set.bits[fd >> 3] |= 1 << (fd & 7)`（APP `sub_7364E24`：
`v24[32]` 清零、按 `fd>>3` 置位，并把 `fd+1` 作为 `maxfdp1`；`lwip_select` 内部拷贝 3 个 32 字节集合，
`0x65FDF5C` 反编译 `_BYTE v45[32] v46[32] v47[32]`）。**[核]**
> lwIP `fd_set` 定义通常是 `unsigned char fd_bits[(FD_SETSIZE+7)/8]`；本移植 32 字节 → `FD_SETSIZE=256`，
> 而 fd 实际范围由 lwIP 分配（通常 < 32）。**按 `fd>>3`/`fd&7` 操作即可**。

**`timeval` = 8 字节**：`struct timeval { u32 tv_sec; u32 tv_usec; }`（`lwip_select` 入口 `a4[0]=tv_sec,
a4[1]=tv_usec`，`0x65FDF5C` 反编译 `v8=a4[1]; v7=*a4`）。**[核]**

**`lwip_select` 行为**（`0x065FDF5C`，`[核]`）：
* 参数：`(maxfdp1, readset, writeset, exceptset, timeout)`；`timeout==NULL` → 永久阻塞；`timeout={0,0}` → 轮询。
* 返回：就绪 fd 总数（>0）；0=超时；-1=错误（`errno=9 EBADF`，`MEMORY[0x6B521F0]=9` + `0x675EDD0/0x675EF40`）。
* 原地修改 fd_set（只保留就绪位）；`timeout` 可能被回写剩余时间（lwIP 标准；APP 每次重新填 timeval）。
* APP 的典型用法：`tv={timeout_s,0}`，`lwip_select(fd+1, NULL/&rfds, &wfds, NULL, &tv)`；
  连接等待用 **wfds**，接收等待用 **rfds**；超时上限 APP 自己夹到 5 s（`sub_7364E24`：`min(timeout,5)`）。**[核]**

**`lwip_fcntl`（`0x06600892`，`[核]` 反汇编）**：
* `cmd==3`（`F_GETFL`）：返回 `(sock->flags[+50] >> 1) & 1`，即 **0/1**（不是完整 flags）。
* `cmd==4`（`F_SETFL`）：`arg` 必须为 0 或 1（`arg>>1 != 0` → -1）；`arg&1` → 置 `sock+50` 的 bit1（`0x2`），
  否则清 bit1；返回 0。
* 其它 cmd → -1；无效/未用 socket → -1（不设 errno？未见写 `0x6B521F0`，**[未]**）。
* **API 层 `O_NONBLOCK = 1`**（不是 0x2；0x2 是内部 flags 位）。APP `settimeout(0)` 调
  `lwip_fcntl(fd, 4, 1)`（`0x736597E`），非 0 超时调 `(fd, 4, 0)`。

**`lwip_ioctl`（`0x065FF7E2`，`[核]`）**：
* `cmd==0x8004667E`（**FIONBIO**）：`argp` 为 `int*`；`*argp != 0` → 置 `sock+50` bit1（非阻塞），否则清；
  返回 0。APP 连接前 `int one=1; lwip_ioctl(fd, 0x8004667E, &one)`，连接后 `int zero=0; ... &zero`。
* `FIONREAD=0x4004667F` 见第 4.3 节。其它 cmd → −1，errno 38。
* 与 `fcntl(F_SETFL,1)` 写同一内部位；两者等效。

**常量汇总**：

| 常量 | 值 | 来源/证据 |
|---|---|---|
| `AF_INET` / `AF_INET6` | `2` / `10` | APP usocket 模块常量表 + `lwip_bind` 比较 **[核]** |
| `SOCK_STREAM` / `SOCK_DGRAM` / `SOCK_RAW` | `1` / `2` / `3` | usocket 模块表；`lwip_socket` switch **[核]** |
| `IPPROTO_TCP` / `IPPROTO_UDP` | `6` / `17` | usocket 模块表 **[核]** |
| `SOL_SOCKET` | `0xFFF` (4095) | usocket 模块表 + APP `movw r1,#4095` + `lwip_getsockopt/setsockopt` 比较 **[核]** |
| `SO_ACCEPTCONN` / `SO_REUSEADDR` / `SO_KEEPALIVE` | `2` / `4` / `8` | APP：`getsockopt(fd,0xFFF,2)`、`setsockopt(fd,0xFFF,4,...)`、`setsockopt(fd,0xFFF,8,...)`；`getsockopt` 接受列表含 2/4/8 **[核]** |
| `SO_SNDTIMEO` / `SO_RCVTIMEO` | `0x1005` / `0x1006` | APP `settimeout`（`0x7365906`）`setsockopt(fd,0xFFF,0x1005/0x1006,&{0,100000},8)`；`getsockopt` 要求 len 4 或 8；`setsockopt` 分支 **[核]** |
| `SO_ERROR` | `0x1007` | **[核]** 传 4 B，取出待处理的 socket 错误并清零 socket 错误字段，详见 §4.2 |
| `TCP_KEEPIDLE` / `TCP_KEEPINTVL` / `TCP_KEEPCNT` | `3` / `4` / `5`（`level=6`） | APP keepalive 分支：`setsockopt(fd,6,3/4/5,&int,4)` **[核调用点]** |
| `TCP_KEEPALIVE` / `IP_ADD_MEMBERSHIP` | `2` / `1024` | usocket 模块表 **[核表]** |
| `FIONBIO` / `FIONREAD` | `0x8004667E` / `0x4004667F` | `lwip_ioctl` 两个分支 **[核]**；APP `FIONBIO` 调用点 `-2147195266` |
| `F_GETFL` / `F_SETFL` / `O_NONBLOCK`（fcntl 层） | `3` / `4` / `1` | `lwip_fcntl` 反汇编 + APP `settimeout`：`fcntl(fd,4, timeout==0)` **[核]** |
| 内部非阻塞位 | `conn+50` 的 bit1（`0x2`） | `lwip_ioctl`/`lwip_fcntl` **[核]** |
| `EINPROGRESS` | `115` | netconn 返回 `-5` → `err2errno(-5)=115`；APP connect 判据 `errno!=115` **[核]** |
| `EBADF` | `9` | `get_socket`/`lwip_select`/`lwip_getTcpState`/`lwip_ioctl` 错误路径写 `0x6B521F0=9` **[核]** |
| `EAGAIN`/`EWOULDBLOCK` | `11` | APP 读路径 `v19 != 11` 重试 + `err2errno(-7)=11`；`recv` 无数据时返回 11 **[核]** |
| `EINVAL` / `ENOMEM` / `ENOBUFS` / `EFAULT` / `ENOSYS` | `22` / `12` / `105` / `14` / `38` | `lwip_socket`(105/22)、`getsockopt`(14/22)、`ioctl` 未知 cmd(38)、`err2errno(-1)=12` **[核]** |
| `ENOTCONN` / `ECONNABORTED` / `ECONNRESET` / `EADDRINUSE` / `EALREADY` / `EISCONN` / `EHOSTUNREACH` | `107` / `103` / `104` / `98` / `114` / `106` / `113` | `err2errno` 表 `0x66F3400`：`-15/-13/-14/-8/-9/-10/-4` 映射 **[核]** |
| `EAFNOSUPPORT` | `97` | `setsockopt` 分支 `v8=97` **[核]** |
| `ETIMEDOUT` | `110` | APP 读重试耗尽 `errno=110`；**注意** `err2errno(-3)=11`（不是 110）**[核]** |
| 其它 errno（`ECONNREFUSED=111`、`ENETUNREACH=101`…） | 标准 lwIP/newlib 值 | 本镜像未在映射表/错误路径中见到 → **[推]** |

---

## 4. 最小 TCP / UDP 闭环示例序列（伪代码，签名同 §2）

### 4.1 拨号（APP 显式激活 PDP）

```c
// 0) 前提：OSLO 已启动并初始化 lwIP/网络任务；APP 不需要 lwip_init。
//    OSLO 导出表 475 项中与数据拨号相关的均在 p4；lwIP 在 p2；均按 oslo_addr|1 调用。

// 1) 等驻网（两域 stat 都到 1/5）。也可自己轮询 ql_nw_get_reg_status：
//    判据 = (out[0]&0xFF)∈{1,5} && out[24]∈{1,5}（见 §3.2）。
//    返回 0=已注册，1=超时；timeout_s=0 只查一次，0xFFFFFFFF=永久。
int wr = ql_nw_wait_register(60, 2);

// 可选：读 SIM 状态（0..20 复合码；0=未插卡/移除，1≈就绪[推]，20=未知/未就绪；枚举见 §3.2）
int sim_st;
ql_sim_get_card_status(&sim_st);              // 恒返回 0；看 sim_st

// 2) #201 不写 NUL，使用内部清零的 100 B 数组，读取失败直接退出
char apn[100] = {0};
if (ql_nw_get_apn(apn, 0) != 0) return ERROR;

// 3) 注册长期有效的观察者。只入队，离开临界区后唤醒消费者。
void wan_cb(unsigned cid, int status) {
    enqueue_pdp_and_wake(cid, status);
}
ql_wan_start(wan_cb);                          // 返回 0

// 4) 拨号：默认同步（0x6BDF38C=0）。若之前 dial 过，先 stop。
int r = ql_start_data_call(1, 0, apn, "", "", 0);
//    sim_id=1, ip_version=0(IPv4), auth_type=0(none, 0..3)
//    r==0 → PDP 已激活（内部已等驻网 + 连接完成）
//    r==-1 → 失败。net_demo 等待用户手动 DIAL。
//    异步模式：ql_set_data_call_asyn_mode(1, 0); 再 ql_start_data_call(...) 立即返回 0，
//              之后由 wan_cb(status==1) 或轮询 ql_get_data_call_info 判断完成。

// 5) 取 IP / DNS（可选，lwIP 已由 OSLO 配好 netif，通常不需要手动设）
ql_data_call_info_s info;                      // 84 字节，见 §3.3
if (ql_get_data_call_info(1, 2, &info) == 0 && info.v4_state == 1) {
    // info.v4_ip / v4_dns1 / v4_dns2 均网络字节序 u32
}
```

> 更贴近原 APP 的顺序（`dial.start` 的实现，**[核]**）：先 `ql_get_data_call_info(sim, 2, &info)` 查
> `v4.state/v6.state`；若已激活 → `ql_set_data_call_asyn_mode(0,0)`（临时同步）→ `ql_stop_data_call(sim, ip)`
> → 恢复 asyn 模式；然后注册 `ql_wan_start` 回调、`ql_start_data_call`。Rust APP 可直接按上面的简化版。
>
> 若走 OSLO 自动拨号：`ql_set_auto_connect(1, 1)` → 轮询 `ql_get_data_call_info(1, 2, &info)` 直到
> `info.v4.state == 1`（监听线程在驻网后自动 `start datacall!`）。**默认 auto-connect 值未知（§1.2）**。

### 4.2 TCP 客户端（非阻塞 connect + select + 收发）——推荐写法

以下为同步流程伪代码，`deadline_expired()` 表示调用方的总超时判断。HAL 始终保持非阻塞，所有 lwIP 调用和对应的 errno 读取均受全局锁保护。

```c
// 1) 解析地址：hints 必须 32B 全零，只设 ai_socktype(+8)
u8 hints[32] = {0};
*(u32 *)(hints + 8) = 1;                         // SOCK_STREAM；UDP 用 2（核心只抄进结果）
u8 *res = 0;
int eai;
if (netif_get_default_nw() != 0)
    eai = lwip_getaddrinfo("example.com", "80", hints, &res);
else
    eai = lwip_getaddrinfo_with_pcid("example.com", "80", hints, &res, 1); // pcid 1 基
if (eai != 0 || !res) return;                        // 失败时不解引用 res
// res 节点：ai_addr = *(u8**)(res+20)（= res+32 的内嵌 sockaddr_in），ai_addrlen = *(u32*)(res+16)（IPv4=16）
u8 *sa = *(u8 **)(res + 20);
u32 salen = *(u32 *)(res + 16);

// 2) 建 socket：返回 0..127（无 offset）；-1 时读 errno
int fd = lwip_socket(AF_INET /*2*/, SOCK_STREAM /*1*/, 0);
if (fd < 0) { int e = ql_get_soc_errno(); lwip_freeaddrinfo(res); return; }

// 3) 非阻塞 connect
//   fd 可等于 0，别用 0 当无效值；fd+1 作 maxfdp1
int one = 1;
if (lwip_ioctl(fd, 0x8004667E /*FIONBIO*/, &one) != 0) {
    int e = ql_get_soc_errno();
    lwip_freeaddrinfo(res);
    goto fail;
}
int r = lwip_connect(fd, sa, salen);
int e = ql_get_soc_errno();                          // 紧跟着读（全局 errno）
lwip_freeaddrinfo(res);                              // res 不再需要即可释放（ai_addr 在 res 块内）
if (r < 0 && e != 115 /*EINPROGRESS*/) goto fail;

// 4) EINPROGRESS 期间按 20 ms 分片，写就绪后检查 TCP 状态和 SO_ERROR
while (r < 0) {
    if (deadline_expired()) goto fail;               // 共用一个总截止时间
    u8 wfds[32] = {0};
    wfds[fd >> 3] = (u8)(1u << (fd & 7));            // 位下标 = fd
    u8 tv[8] = { 0, 0, 0, 0, 0, 0, 0, 0 };           // {tv_sec, tv_usec}；20 ms = {0, 20000}
    *(u32 *)tv = 0; *(u32 *)(tv + 4) = 20000;
    int n = lwip_select(fd + 1, 0, wfds, 0, tv);     // maxfdp1 = fd+1；tv 传 u8* 8B
    if (n < 0) goto fail;
    if (n == 0) continue;
    int st = lwip_getTcpState(fd);
    if (st == 2 || st == 3) continue;                 // SYN_SENT / SYN_RCVD
    int err = 0;
    u32 optlen = sizeof(err);
    if (lwip_getsockopt(fd, 0xFFF, 0x1007, &err, &optlen) != 0 || optlen != 4) goto fail;
    if (st == 4 && err == 115) continue;              // 同一总截止时间
    if (st == 4 && err == 0) break;
    goto fail;
}
// HAL 保留非阻塞模式。独立 C 程序如需恢复阻塞，可用 FIONBIO 传入指向整数 0 的指针。

// 5) 收发：非阻塞时 recv/send 可能返回 -1 + errno 11(EAGAIN)，需 select 重试；
//    阻塞时（或 SO_RCVTIMEO/SO_SNDTIMEO）会等待。recv 返回 0 = 对端关闭。
int nw = lwip_send(fd, buf, len, 0);                   // 或 lwip_write(fd, buf, len)
int nr = lwip_recv(fd, buf, sizeof(buf), 0);           // 或 lwip_recvfrom(...,0,0,0)
// nr>0 字节；nr==0 对端 FIN；nr<0 读 ql_get_soc_errno()（11=EAGAIN 暂无数据）

// 6) 关闭（失败分支也走清理，关闭前保存错误码）
fail:
lwip_close(fd);
```

* **[核] HAL 连接完成判据**：直接 connect 成功立即返回。异步 `EINPROGRESS` 后由 reactor 等待写或异常，同步路径等写。
  在 lwIP 锁内先取 TCP 状态。2/3 继续等，不提前消耗错误；其他状态取一次 `SO_ERROR`，4 且错误为 0 成功，4 且 115 仍按原截止时间重等。
  即使 PCB 已消失、状态返回 -1 也尝试取 socket 原因。无有效错误而状态不成立时 HAL 用 107 代替。
  **APP 实际**（`0x736527C`）：`connect` 返回 `-1 && errno!=115` 才算失败；之后只等
  `select(fd+1,&rfds,&wfds,0,&{T,0})`，`>0` 就认为连上（`==2` 时再做 0 字节 `recvfrom` 探测），
  **从不查 `getTcpState`/`SO_ERROR` 判连接**；`getTcpState` 只在读路径 `0x7364F1A` 用于 `<=3` 视为未建立。
* **[核] `SO_ERROR`**：`0x065FE988` 的 `SOL_SOCKET=0xFFF` 分支在 `0x065FEA64…7E` 对 `0x1007` 读取 `sock+0x10`。
  若为 0 或 115，`0x065FEABA…D0` 将 `netconn+0x0C` 的有符号字节经 `0x06698C24` 映到 errno。
  `0x065FEAD4…DA` 将结果写入调用者的 i32，随即清零 `sock+0x10`，并未同时清零 netconn 字段。
  `0x06697B9E` 的连接完成回调可在通知写就绪前清除非致命的 netconn 错误。不要把诊断查询放到 Drop 后或重复取值。
* 阻塞模式：`lwip_connect` 在阻塞 socket 上直接等待握手（`r==0` 成功）；默认 socket 是阻塞的，
  只有 `fcntl(F_SETFL,1)` / `ioctl(FIONBIO,&one)` / `SO_*TIMEO` 改变行为。APP 的 `settimeout(T)`：
  `T==0` → `fcntl(fd,4,1)` 非阻塞；`T>0` → `fcntl(fd,4,0)` 且 `SO_RCVTIMEO=SO_SNDTIMEO={0,100000}`
  （100 ms），再用自己的重试循环凑出总超时（`0x7365906`/`0x7364E24`）。**[核]**
* APP 的 `usocket` 实际用 `lwip_write`（TCP 发送）与 `lwip_recvfrom`（接收）、`lwip_sendto`（带对端地址）；
  socket 超时用 `SO_RCVTIMEO`/`SO_SNDTIMEO` + `fcntl`；`bind` 传 24（IPv4 的 16B `sockaddr_in` 也可，`lwip_bind`
  只查 16/24）。

### 4.3 UDP 收发

[核] `UdpSocket` 和 `AsyncUdpSocket` 共用[数据报实现](../../crates/ec200a-hal/src/net/datagram.rs)。`bind`、`connect`、`accept`、`getsockname`、`sendto`、`recvfrom` 的 IPv4 地址均用 `#[repr(C, align(4))]` 16 B 对象，端口和地址为网络序。接收校验返回长度、`sin_len=16`、`family=2` 及每次来源。发送前按 IPv4 无选项上限 65,507 B 拒绝超长包，成功必须整包发送，不重发短写余部。

1. [核] #248 `0x065FC7D0` 优先读 `sock+4` 缓存。`0x065FCE38…CE3C` 检查 flags bit0，`MSG_PEEK=1` 跳过偏移更新与释放。`0x065FCBBA` 累加实际复制数，`0x065FCF54` 返回该值。未见 `MSG_TRUNC` 返回原长的路径。UDP 在 `0x065FCBC2` 即结束本包，不拼下一包。常规短读在 `0x065FCE44…CE5E` 推进 `sock+8` 并保留余部，读尽才清理。
2. [核] 在同一把 lwIP 锁内先 PEEK 1 B，随后 #254 `FIONREAD` 读取清零的 u32。`0x065FF860…F8A2` 对已缓存 UDP 返回完整 pbuf 总长，未减偏移，未缓存路径可能只写低 16 位。仅在首读前查询。PEEK 的 errno 11 表示等待，返回 0 且原长 0 表示空包，仍以非零容量实际消费一次并返回 `Ok((0, peer))`。
3. [核] 缓冲足够就按精确长度读完。过小时不向用户复制，按已知总长用 128 B 暂存逐块耗尽该包，返回 `DatagramTooLarge(原长)`。每块独立持锁，最大 512 次，不在消费中 `await`。读长或来源异常、清理中途失败均报 `DatagramDesync` 并封锁后续接收，须丢弃 socket 再绑定。禁止混用裸 fd 读取。异步仅在消费前等待就绪，此时取消会撤销 waker。

[核] 2026-12-28，BETA0905 EVB 的 `accept-demo` 在同一同步 `UdpSocket::bind(0)` 上向 `223.5.5.5:53` 依次查询 `example.com` 的 A 记录。每轮发送后收取一次结果，未更换 socket。

| 发送 ID | 接收容量 | 结果 |
|---|---:|---|
| `ad01` | 1,200 B | 61 B，来源匹配，ID `ad01`，问题匹配，2 条回答 |
| `ad02` | 16 B | `DatagramTooLarge(61)`，已清理整包。错误只报告总长，未解析该响应的 ID 或答案 |
| `ad03` | 1,200 B | 紧接着收到完整 61 B，来源匹配，ID `ad03`，问题匹配，2 条回答 |

[核] 第三次接收直接得到下一笔查询的响应，未出现上一包尾部或错位。61 B 在 128 B 清理暂存内一次即可耗尽。[未] 超过 128 B 的多轮清理、异步实网取消与跨来源清理仍需独立验收。

[推] 初始载荷取 1,200 B，接收切片可由调用方长期持有。协议上限不保证网络可达。[未] 实网 MTU、分片重组、满载清理耗时和多来源空包链路需单独上板。主机模型覆盖连续两包、恰满、空包、超长、清理异常和异步取消恢复。

[推] 下面的示例在任务启动时已完成 `net::init()` 和绑定。缓冲由调用方提供。返回 `None` 只表示这一包已丢弃，空包仍返回 `Some`。其他错误交给上层按超时、失步等情况处理。

```rust
use core::net::SocketAddrV4;
use ec200a_hal::net::{Error, sync::UdpSocket};

fn receive<'a>(udp: &mut UdpSocket, buf: &'a mut [u8])
    -> Result<Option<(SocketAddrV4, &'a [u8])>, Error>
{
    match udp.recv_from(buf) {
        Ok((n, src)) => Ok(Some((src, &buf[..n]))),
        Err(Error::DatagramTooLarge(_)) => Ok(None),
        Err(e) => Err(e),
    }
}
```

### 4.4 DNS 与 netif

* 解析：`lwip_getaddrinfo` / `lwip_getaddrinfo_with_pcid`（§2.3/§3.4）。lwIP DNS 服务器来自 PDP 配置
  （`info.v4.dns1/2`）或 `ql_set_lwip_dns`；`ql_get_lwip_dns` 读 modem 的 `AT*NETDNS`（字符串）。
* APP 的 `dial.setDnsserver` → `ql_set_lwip_dns(sim, dns1, dns2)`（`0x73902F4`，要求 `a2==0`）；
  原 `net`/`usocket` 未直接调用 `ql_get_lwip_dns`（wrapper 存在但无调用点）**[核]**。
* `netif_find_by_pcid(pcid0)` 取指定 PDP 的 netif；`netif_get_default_nw()` 取默认网卡。
  APP 用 netif 取本地 IP 做 `bind`（`netif+16` 即 IPv4 地址，`sub_7365464` `0x73654AE`）以及决定
  `getaddrinfo` 变体（`0x73651EC`）。**若不做 `bind`/多 PDP，可只用 `lwip_getaddrinfo`**（默认网卡）。

### 4.5 IPv4 TCP 监听与接入

**[核]** BETA0905 p2 中，导出表第 246 项 `lwip_listen` 与第 237 项 `lwip_accept` 的 Thumb 入口分别为
`0x065FC4C7` 和 `0x065FB663`。在 `0x065FC564..0x065FC57C`，OSLO 把 R1 限到 0..255 再传入
`0x06693B64`。这只给出了 backlog 的参数宽度，实际可排队的连接数还受 OSLO 内存池与 fd 数量限制。

* **[核]** `lwip_fcntl(fd, 4, 1)` 在 `0x06600922..0x0660093C` 置 `netconn+0x32` 的 bit 1。
  `accept` 在 `0x065FB710..0x065FB728` 检查该位与 `sock+0x0A` 的有符号事件计数，非阻塞且计数 ≤ 0
  时置 errno=11 并返回 -1。有事件时才经 `0x065FB790` 调 `0x06693C2E` 取连接。
* **[核]** R0 是监听 fd，R1 指向可写的对端地址，R2 指向 32 位地址长度。`0x065FB8FA..0x065FB934` 构造
  BSD IPv4 地址并按传入长度截断复制。前两字节是 16 和 2，端口在 +2，IPv4 在 +4，均按网络字节序读取。
  `0x065FB93C` 调 `0x065FB17C` 分配新 fd。`0x065FB846` 只看到新 netconn 置 bit 3，HAL 对新 fd 再做
  一次 `F_SETFL`，不依赖非阻塞标志继承。地址长度、地址族或设置失败时关闭新 fd，保留监听 fd。
* **[核]** `net::sync::TcpListener::bind(local)` 绑定 `SocketAddrV4`，随后调用一次 `listen(backlog)`。
  `accept(&mut self)` 成功时返回 `(TcpStream<'_>, SocketAddrV4)`。在监听前调用或重复启动监听返回 `InvalidArg`。
  `set_accept_timeout(None)` 默认一直等，`Some(0)` 只尝试一次，队列空时返回 `WouldBlock`。
  正超时按同一截止时间分片等待读就绪。仅开放给 LAN 时应绑定本地 LAN 地址，`0.0.0.0` 会监听所有接口。
* **[核]** `net::async_io::AsyncTcpListener` 的 `bind` 和 `listen` 同步完成。`accept().await` 先试读队列，
  无连接时用原 `net_reactor` 等待读就绪。监听和每条 `AsyncTcpStream` 各占一个槽。8 槽用尽时，
  `accept` 关闭刚接收的连接并返回 `NoSlot`。取消该等待不关闭监听。
* **[核] 生命周期约束同样适用于同步 socket。** 接入的 fd 独立，但在 BETA0905 必须让父监听器活到子连接完成收发及关闭。
  `0x06640C1C` 的建连路径在 `0x06640E50…56` 将本地端口写入子 PCB `+0x40`，`0x06640E90` 在已加 `0x38` 的指针上加 `0xA8`，把监听 PCB 存入 `+0xE0`。
  `lwip_close → 0x066935C4 → 0x0669780C` 经 TCP/IP 任务处理关闭。`tcp_close_shutdown` 处理 LISTEN 时在 `0x0663AE66` 调 `0x0663AC10`。
  它用 `0x066EE6CC` 表的第 1…3 项遍历 bound、active、TIME_WAIT 链，`+0xE0` 匹配时，`0x0663AC54` 以 STRH 清零 `+0x40`，`0x0663AC58` 再清 `+0xE0`。
  `tcp_input` 从 `[0x06B5209C]` 查 active PCB，`0x0664178A…94` 要求 `+0x40` 等于入包目的端口。未匹配且来包非 RST 时可经 `0x06691F6C` 发复位。
  [`39547e5` 真机 TCP 头](net_firewall_abi.md#71-已完成的主机与链路实测)也观察到源端口 0。同步和异步 `accept(&mut self)` 返回的 `TcpStream<'_>` / `AsyncTcpStream<'_>` 通过 `PhantomData` 独占借用父监听器，不额外保存指针或分配内存。
  子流存活时不能释放父监听器或再次 `accept`。先结束收发、按需传播 FIN 并释放子流，再复用或释放监听器。出向 `connect` 不借用监听器。见 [HAL 迁移示例](../hal/hal_api.md) 和 [编译期反例](../../tools/tests/hal_contracts.rs)。
* **[核] 半关闭与地址**：`0x065FE724…34` 将 `how=1` 变成 `(conn,0,1)`，`0x06694BBE` 合成位 2 交给 `0x06693FEE`。
  `AsyncTcpStream::shutdown_write` 在锁内处理正错误码和 -1/errno，保留反向读。`0x065FE984` 置 R3=1 跳到 `0x065FE7AC`（getpeername 置 0）。
  `0x065FE826…46` 生成 16 B IPv4 地址，`0x065FE956…6A` 截断复制，长度 0 会当成完整长度。`local_addr` 提供非零容量，检查长度、首字节与 AF_INET，再解析网络序端口和 IPv4。
* **[核]** `net_demo` 输入无参数 `LISTEN` 时绑定 `127.0.0.1` 的 18101（同步）和 18102（异步）。
  同步路径设 1 s 接入超时。异步路径先对空队列等 100 ms，取消后重新发起本地连接和接入，整体等待预算 3 s。
  两条路径均检查对端回环地址，先关闭发起方，再释放已接入的连接和监听。启动时不开放服务。
  [核] 用户的 `b66f56f` 实机上两条回环路径均通过。[未] 短时间重复绑定是否受 TIME_WAIT 影响。
* **[核]** `LISTEN LAN [port]` 仅显式输入时创建一次性异步监听，缺省 `0.0.0.0:18101`，可选端口 1…65535。
  **所有可达 IPv4 接口都在监听范围内，可能包括 WAN。** 在受控环境中使用。仅 accept 一次，保留监听器至子连接收尾。
  最多读 768 B 或等 500 ms，兼容不发请求的 nc。HTTP/1.0 响应仅带对端 IPv4 与源端口，不反射请求内容。
  写完传播 FIN，未读到 EOF 时再等最多 750 ms、最多 8 次读。30 s 总预算覆盖接入与收发，超时丢弃 future，先清子连接再清监听。
  **[核]** `4721b65` 的 PC 端口 52161 收到 `18101` 发来的 118 B HTTP 响应（84 B 头、34 B 正文）和 FIN。
  双方确认 FIN，模组最后一个 ACK 仍来自 `18101`。同一测试在 `39547e5` 的响应和 FIN 源端口为 0。
* **[核]** [PROXY](net_firewall_abi.md#7-单次-tcp-转发实验) 由 REPL 显式指定一次 TCP 目的地，仅在本板 USB 地址监听。
  接入后保留未武装的监听槽，校验 PC 再连上游。两个流各占一个槽。一次只轮询各 fd 的一个读等待，
  转写前取消另一个读等待。任一端 EOF 都向另一端传播 SHUT_WR，反向仍可传送，双 EOF、错误或总超时收尾。
  **[核]** `4721b65` 最终一组 HTTP 及 3 次 HTTPS 的 `up_local` 均为 `NETSTAT` 的 WAN 地址 `198.51.100.14`，
  本地端口依次为 49460…49463。4 次均记录两个方向的 `PROXY FIN`，`PROXY END client_eof` 无错误。
  另一轮 `18104` 的 `client_eof` 先到，最终 `PROXY END up_eof`，也完整收到正文。两种半关闭顺序均有板上证据。
  见[真机抓包与异常样本](net_firewall_abi.md#72-新镜像验收)。`up_local=n/a` 时先看建连结果，不能据此推断出口。
* **[核]** [UsbNet](../../crates/ec200a-hal/src/net/usbnet.rs) 用 #119/#122 执行固定的 CRLF 命令，后台任务完成整个查询。
  `USBNET` 只读 `QCFG` 第 1 列和 `QNETDEVCTL` 第 3 列（零基）。`worktype=1` 为 ECM，3 为 RNDIS，
  其他数字仅显示。`status` 是 OSLO 的 CID/PDP 绑定判定，与 USB 枚举、DHCP 租约及本地 TCP 可达性分别验收。
  `MODE 1`、`MODE 3` 写持久配置，等待人工重启。
  `OPEN` / `CLOSE` 操作 CID 1 并可能清除旧自动拨号设置，失败或超时先查询，不自动重试。没有开机写入、切换或自动共享。
  切换前必须确认持久原值和独立恢复途径，详见 [USB 回退清单](../abi/qpy_onchip_abi.md#72-usb-防失联与回退清单)。
* **[推]** 优先沿用已枚举的网卡。先核对 AT 口、port3 的 `PING`、PC 网卡地址及网关，输入 `USBNET`。
  仅在确认模块的 USB 侧 IPv4 后输入 `LISTEN LAN`，看到监听提示再从 PC 执行
  `curl.exe --noproxy "*" --interface <PC的USB网卡IPv4> --max-time 5 http://<模块USB侧IPv4>:18101/`。
  目标不要填 `0.0.0.0` 或默认假设是 PDP 地址。核对 `EC200A peer=` 与串口记录。第二次请求需重新发命令。
  另测无客户端超时、超时后重新监听和非默认端口。入站成功只验证对本机服务的访问，4G 转发与过滤另验。
* **[核]** `1fbd56b` 在 RNDIS 下实测 `worktype=3 status=0`，同时 `LISTEN LAN` 接入 `peer=192.168.43.100:55572`。
  [第四列的判定条件](../abi/qpy_onchip_abi.md#2-usbnet端口与-pc-下游)不涉及本机监听。不要因读到 0 自动 OPEN。
* **[未]** 并发容量待验。建议用同网段主机核对对端 IP 和源端口，依次验证空队列、
  有限超时、取消后重等、满槽后释放一个连接再接入、fd 重用和双向收发，观察心跳与 reactor 计数。

### 4.6 蜂窝事件和后台命令

* [核] [Events](../../crates/ec200a-hal/src/net/events.rs) 在驻网前一次注册四个常驻槽。`ql_wan_start` 只注册 PDP 观察者，
  上电只发起一次 `ql_start_data_call`。失败后由用户手动 `DIAL` 停拨再激活，掉线事件不驱动重拨。
  `STATUS` 由 `net_bg` 查 SIM、注册和 `query_data_call(IP_VERSION_BOTH)`。IPv4 状态字为 1 才输出分配地址与 DNS，
  未激活时显示零地址。查询失败打印 `online=? pdp_err=`，不复用旧地址。心跳的 online 是最近成功采样、拨号结果或消费到的 CID 1 上下线通知，
  可能因事件延迟、丢弃或未知状态滞后，不代表公网可达。`EVENTS` 保留原始异步通知。接口与驱动流量另见 [网络统计与防火墙快照](net_firewall_abi.md)。
* [核] `net` 同步调用 `try_recv_event()`，加 `embassy` 后可以 `next_event().await`。应用只用一个消费任务，
  事件互斥区只拷贝一条记录和计数，Waker 的注册、替换、取消及唤醒遵循锁外调用约束。
  见 [回调所有权与数据布局](../abi/qpy_onchip_abi.md#44-三类回调的调度和所有权)。短信读发和 NV 命令由 `net_bg` 执行。

---

## 5. 注意事项 / 风险 / 未知

### 5.1 线程与锁

* lwIP 是 **raw API + socket 封装**；socket 层内部有 core lock（`lwip_select` 入口调
  `0x675ED70(112534012, 0)`，`lwip_*` 内部走 `0x675EDD0/0x675EF40` 保护 errno 等），但**不是可重入/线程安全
  的任意并发**。原 APP 在 `getaddrinfo`/`connect`/`setsockopt` 外围加了自己的互斥：
  `sub_73673C6(121548472)` … `sub_73673B8(121548472, 1)`（`0x7365196`/`0x73651AE`、`0x7365354` 等）**[核]**。
* **建议**：所有 `lwip_*` 调用放在**同一个任务**里（或自己加互斥）；不要在中断里调用；`ql_*` 网络 API 内部
  有 OSLO 自己的 mutex（`datacall_mutex`、`nw_mutex`），但**阻塞型 `ql_start_data_call` 可能阻塞数十秒**，
  不要放在高频/看门狗敏感路径；若需并发，用 `ql_rtos_task_create` 起独立线程（参考 `ec200a_hal::os`）。
* [核] `ql_wan_start(cb)` 的回调可能在外层 OSLO 互斥量仍被持有时同步执行。只能搬运定长事件并在临界区外唤醒。
  在消费者任务中处理后续业务，回调里禁止重入拨号、查询、AT 或日志路径。

### 5.2 `ql_*` 阻塞/返回语义

* `ql_start_data_call`：默认**同步**（`0x6BDF38C` 初值 0），阻塞到 `connect_task` 完成（内部先等驻网再连接）；
  0 成功 / -1 失败。异步模式 `ql_set_data_call_asyn_mode(1, 0)` 后立即返回 0，完成看 `ql_wan_start` 回调
  （`status==1`）或轮询 `ql_get_data_call_info`。**同步等待超时值未核对（[未]）**，APP 外层要加总超时。
* `ql_stop_data_call`：0/-1；`ql_get_data_call_info`：0/-1；`ql_nw_get_*`/`ql_nw_set_apn`：0 成功、1 失败；
  `ql_get_soc_errno`：无参，返回 lwIP errno。
* `lwip_*`：成功返回 ≥0（fd/字节数/select 计数），失败 **-1** 并设 errno；`lwip_getaddrinfo` 返回 0/非 0
  （`EAI_*`，不是 -1）。
* 原 APP 的 `dial.start` 在 `ql_start_data_call` 前后会临时切同步/恢复异步（`0x7390034..0x7390062`）——
  Rust APP 若只用同步模式，保持默认即可，不必调 `ql_set_data_call_asyn_mode`。

### 5.3 参数约定

* `sim_id`：**1 基 slot 索引（1..8）**，四个数据拨号 API（`ql_start_data_call`/`ql_stop_data_call`/
  `ql_get_data_call_info`/`ql_set_auto_connect`）与 `ql_get_lwip_dns` 用同一个值，索引同一张 8 槽 × 436 B 表
  `0x6F11B74`（每槽：`+0` auto-connect 字节、`+4/+8` 状态、`+0x1AC/+0x1B0` datacall event flag）。
  * `ql_start_data_call`：`(a1-1)<8` 硬校验；`ql_stop_data_call`：`(a1-1)<8`（无 255）；
  * `ql_get_data_call_info`：`(a1-1)<8 || a1==255`，但 **255 会按 `436*(255-1)` 越界**，`info[0]=a1` 回显；
  * `ql_set_auto_connect`：`(a1-1)<8 || a1==255`；255 = 8 个槽全写。
  数据槽与物理卡号分开处理。`ip_version` 选择协议族，`idx` 仅用于 APN 读写。
  默认 `sim_id=1`。`net.getState(simId)` 的 `simId` 是另一套（0..1，仅校验，见 §3.2）。
* `ip_version`：0=IPv4、1=IPv6、2=两者。默认 0。
* `auth_type`：0..3（0=none；1/2/3 为 PAP/CHAP/…，具体映射 **[未]**）。
* `pcid`：`lwip_getaddrinfo_with_pcid` 的 `pcid` 是 **1 基**；`netif_find_by_pcid` 是 **0 基**。
* `profile_idx`：`ql_start_data_call` **没有** profile_idx 参数（网上常见 QuecPython C 头里的
  `profile_idx` 是旧版/别的平台 API；本镜像以 `ip_version` 为第 2 参）。`dial` 的 `setPDPContext` 是另一个
  模块函数（`0x7360B9D`），本轮未展开。
* APN/user/pass：字符串最长 **128 字节**（`strncpy` 截断）；`apn` 以 `"ims"`/`"ims."` 开头会被
  `quec_check_datacall_param` 拒绝（`this apn[%d] is ims, please change apn!`）。**[核]**
* [核] `ql_wan_start(cb)` 观察 `cb(u32 cid,int status)`。#129 槽会优先于 #127，应用不启用该路径。

### 5.4 未决/风险

1. **auto-connect 默认值**（`0x6F11B74` 运行期初值）与 OSLO 启动时 `datacall_connect_deel_task` 是否自动创建
   → 上电后是否「不调 `ql_start_data_call` 也能上网」。**[未]**
2. `ql_nw_get_reg_status` 除 `out[0]`/`out[24]` 两个 `stat` 外的字段语义（位置/小区/AcT/回退值等）与写入方
   （`0x6F110D0`/`0x6F11100`/`0x6F11160`/`0x6F11190` 等在 OSLO BSS `0x6F1xxxxx`，不在 6 个分片内，静态不可读）。**[未]**
3. `ql_sim_get_card_status` 的「就绪」码：`status==1` 为强候选（[推]）、`status==0`=未插卡/移除；
   其余 2..19 的精确含义（PIN/PUK/拒绝…）未追到 `pin state` 枚举定义。**[未]**
4. `ql_start_data_call` 同步等待的超时与失败码（是否可能返回 0 但 `v4.state!=1`）。**[未]**
5. `ql_set_lwip_dns` 的 `dns1/dns2` 类型（u32 网络序 vs 字符串）与 `0x06602F1A` 的真实语义。**[未]**
6. `SO_ERROR` 静态取值见 §4.2。[未] 不同基站、断网或拒绝连接时返回的实际 errno 与事件时序。
7. 非阻塞 connect 失败时 netconn 层发的是哪个错误事件（`0x65FB53C` 的 6/7/8 之一？）以及连接开始时
   `sendevent` 由谁清零；事件回调对 6/7/8 的处理（`errevent=1`、`sock+16`=103/104/107）已核，触发路径未追。**[未]**
8. [未] 运营商名称字段的实际字符集，以及多来源事件通知的并发顺序。
9. `mbedtls_net_connect` 内部流程及其与默认网卡的关系。**[未]**
10. [未] #200 写请求的介质提交时刻及同值抑制，#123 改写 profile 的冷启动保持性。查询字段与写请求见第 1.3 节。
11. `lwip_getTcpState` 的 5..10 状态名按 lwIP 标准（`4`=ESTABLISHED、`2`=SYN_SENT、`0`=CLOSED 已核）。**[推]**

### 5.5 缓冲/所有权

* [核] `TcpStream` 实现 `embedded_io`，`AsyncTcpStream` 实现 `embedded_io_async` 的 `ErrorType`、`Read` 和 `Write`，共用 `net::Error`。空切片立即返回 `Ok(0)`。非空读返回实际字节数，`Ok(0)` 表示 EOF。异步 `EAGAIN` 按方向挂起，`EINTR` 重试。同步可设置单次尝试或超时。
* [核] TCP 允许短写。非空 `lwip_send` 返回 0 时上报 `Error::WriteZero`，对应 `embedded_io::ErrorKind::WriteZero`。`code()` 的 `-5` 是 HAL 本地诊断值，此路径不采样 errno。`flush` 表示 HAL 无待提交数据，不能保证对端收到。需要 FIN 时显式调用异步 `shutdown_write()`。

* `ql_start_data_call` 的 APN/user/pass 指针只在调用期使用（内部 `strncpy` 到自己的 436 字节控制块），
  **调用返回后 APP 可释放**；`ql_get_data_call_info` 输出在 APP 提供的 84 字节缓冲；`lwip_getaddrinfo` 的
  `res` 由 lwIP 分配，必须 `lwip_freeaddrinfo`；`lwip_recv*` 数据写入 APP 缓冲。
* `ql_wan_start` 的回调指针必须长期有效（OSLO 存全局 `0x6BDF390`），不要传栈上闭包/临时函数。
* `lwip_select` 会原地改写 fd_set；每次调用前重新填。

### 5.6 async reactor 锁纪律与 ASYNC 死锁修复

* 真机定性：4G 驻网/拨号、`DNS example.com`（645 ms）、`SYNC example.com`（1350 ms，HTTP/1.1 200 OK）
  已成功；旧版 `ASYNC` 后 `net alive` 停止、REPL 无响应，但 AT 口仍回复 OK，说明 ThreadX 未跑飞，
  是 `rust_main` 的 Embassy 主线程被 async 路径拖住。
* 根因：`net_reactor_entry` 快照把「只等写」的 fd 用偏移 `k=0` 放进 `fds[2*i]`（读槽位），而
  `select_fds` 只在 `fds[2*i+1]` 查写 fd，因此 write-only 的 connect/write 等待没有任何有效 fd。
  `select_fds` 返回 0，reactor 又立即重试且不让出 CPU，形成忙等/锁竞争，主线程无法完成 `poll()`。
  SYNC 不经过 reactor，所以不受影响。修复为读/写槽位固定使用 `2*i`/`2*i+1`，不再使用可变偏移。
* **[核]** 槽表锁只保护槽的状态、快照和等待者移交。读、写、接入操作都独占借用 socket，同一时刻每槽
  只注册一个等待者。遵循 `WakerSlot` 的约束，在加锁前 clone，锁内只移动，锁外 drop 或 wake。
  槽表锁与 lwIP 全局锁互不嵌套，均不跨 `.await`。全局锁只在单次 socket 调用或一个 20 ms `select`
  切片内持有，出错立即在锁内读 errno。`select_fds` 无有效 fd 时直接返回，不传 `maxfdp1==0` 给 OSLO。
  单次 DNS 和关闭 socket 仍可能等待 OSLO 内部处理，20 ms 只约束 `select` 的请求时长，详见 [TLS ABI](tls_abi.md)。
* **[核]** `0x065FDBDE` 清三个 32 B 输出集合，扫描 `0 <= fd < maxfdp1`。读就绪看 lastdata 或正 rcvevent，写和异常分别看 sendevent、errevent。
  `select_fds` 逐槽用原 fd 置位并按原 fd 回读，仅发布原方向。主机用槽 1、2 的 fd 9、23，读位分别为字节 1 的 0x02、字节 2 的 0x80，`maxfdp1=24`。
  覆盖仅一方就绪、仅异常集合就绪、`send/recv=-1, errno=11` 后重新武装，未发现第二槽位错或方向残留。
* **[核]** 取消 `ReadyFuture` 和释放槽都递增该槽的代数，reactor 发布结果前复核槽号、fd 和代数，丢弃
  取消或 fd 重用前取得的旧快照。已移到锁外的 waker 最多额外唤醒一次，后续操作仍会重查就绪状态。
  `AsyncTcpStream::connect` 在第一次挂起前就接管槽和 fd，取消建连也会依次释放槽、关闭 fd。
  应使用支持延迟唤醒的执行器（如 Embassy）。`os::block_on` 的栈上 waker 不能在返回后唤醒，
  不满足这种取消场景的生命周期要求。
* reactor 每轮（包括超时、空结果和错误）在释放 lwIP 锁后显式 `Task::sleep_ms(5)`，避免同优先级
  ThreadX 线程饿死 `rust_main`；当前优先级设为 **101**（低于 `rust_main` 的 100），进一步避免持续
  ready 时压低主执行器调度；`Waker::wake()` 在两把锁都释放后执行。
* `ASYNC` 域名解析仍通过 `net_bg` worker，`ASYNC <ip>` 直接跳过 DNS；命令增加 `[async] 1:parse` 至
  `[async] 8:done` 阶段日志，`net alive` 增加 `reactor=<u32>` 循环计数。`0a23218` 上已验证异步 HTTP
  与心跳共存。**[核]** `4721b65` 最终一组从本地监听到 `18105` 无人接入超时及恢复，`net alive` 连续 #1121…#1165，
  `reactor` 从 103078 增至 105170。超时后 `PING` 和 `NETSTAT` 均正常。该组覆盖双向转发和取消接入等待，未做长期压力测试。

---

## 6. 来源证据附录

| 事实 | 证据文件 / 地址 |
|---|---|
| 导出地址、Thumb 位、分类 | `docs/abi/oslo_exports.csv`（idx 106/123–133/148–161/237–274/339+）；`docs/abi/oslo_exports.md` |
| 懒绑定 wrapper 表（APP 侧） | `docs/abi/ql_symbols.csv`（`ql_start_data_call` idx 205 wrapper `0x07392BB8`；`ql_stop_data_call` 206；`ql_set_auto_connect` 171；`ql_set_data_call_asyn_mode` 172；`ql_set_lwip_dns` 174；`ql_wan_start` 231；`ql_get_data_call_info` 90；`ql_datacall_get_apn` 50；`ql_get_soc_errno` 等） |
| APP 模块表（`dial`/`net`/`usocket`/`sim`） | 归档 `modules_full.txt`（`dial` 表 `0x73D3EF4`、`net` 表 `0x73D4E34`、`usocket` 表 `0x73D5B7C`、`sim` 表 `0x73D5374`） |
| `dial.start` → `app_datacall_start` → `ql_start_data_call` 调用链、6 个实参 | 反汇编 `app.dec`：`0x736093C`（`dial.start`）、`0x7360A72`（BL 到 `0x738FF88`）、`0x738FF88..0x7390026`（`app_datacall_start`）、`0x739010A..0x739011A`（实参装载 + `blx`） |
| `ql_start_data_call` 参数校验/拷贝/同步-异步分支/返回 | `oslo_p4.bin` `0x06AB59A4..0x06AB5E5E`（objdump 全量：`tools/scratch/net_start_data_call.asm`；IDA 伪代码见 `net_p4_3`/`net_p4_4`） |
| `ql_stop_data_call` 参数（sim/ip_version） | `oslo_p4.bin` `0x06AB5E5E..0x06AB5FBC`（`net_p4_5.out.txt` 尾部 / objdump） |
| `ql_get_data_call_info` 84 字节布局 | `oslo_p4.bin` `0x06AB587E`（`net_p4_1.out.txt` L25–L75）；helper 名称：`0x6A5F3D8/4DC/5DC/5E444`（`net_p4_7.out.txt`） |
| `ql_set_auto_connect` / `ql_set_data_call_asyn_mode` / `ql_wan_start` | `oslo_p4.bin` `0x06AB5FBC` / `0x06AB6008` / `0x06AB5874`（`net_p4_3.out.txt`）；APP 回调 `0x738FF10`、`0x738FF58`（`net_app_2/4.out.txt`） |
| OSLO 自动拨号状态机（`quec_*`/`datacall_*`） | `oslo_p4.bin` `0x06AB420E`、`0x06AB496E`、`0x06AB4EF8`、`0x06AB54C0`、`0x06AB5402`（`net_p4_5.out.txt` + `net_p4_8.out.txt`，日志串 `quec_check_datacall_param`/`quec_start_data_call`/`datacall_connect_task`/`datacall_connect_deel_task`/`network_listen_task`）；`ql_start_data_call` 建线程：`0x6AB5A70..0x6AB5A86`（`net_start_data_call.asm`） |
| auto-connect 标志/异步全局初值 | `0x6F11B74` 字面量扫描（`net_oslo_scan.txt` 同法）；`oslo_p5.bin` `0x6BDF38C` 初值 `00 00 01 00...`（偏移 `0xDC434`） |
| `ql_nw_get_apn`/`ql_nw_set_apn`/`ql_datacall_get_apn`/`ql_get_lwip_dns`/`ql_set_lwip_dns`/`ql_get_soc_errno` | `oslo_p4.bin`：`0x06AB3960`/`0x06AB3898`/`0x06AB608C`/`0x06AB603C`/`0x06AB6012`/`0x06AD9C50`（`net_p4_1/4/6.out.txt`） |
| `ql_sim_get_card_status` 状态码映射 | `oslo_p4.bin` `0x06A56208`（`net_p4_6.out.txt`） |
| `ql_nw_get_reg_status` 48 字节拷贝 | `oslo_p4.bin` `0x06AB1FAA`（`net_p4_4.out.txt`） |
| lwIP 签名/行为 | `oslo_p2.bin`：`0x065FD884`(socket)、`0x065FBBBA`(bind，16/24 校验 `0x65FBC8E`)、`0x065FC0C2`(connect)、`0x065FDF5C`(select)、`0x06600892`(fcntl)、`0x065FF7E2`(ioctl)、`0x0664F900`/`0x0664F910`(getaddrinfo)、`0x0664EF2E`(freeaddrinfo)、`0x065FD358`(sendto)、`0x065FC6B4`(recvfrom)、`0x06600344`(setsockopt)、`0x06600978`(getTcpState)、`0x06628200`(netif_find_by_pcid)（`net_p2_1/2/3.out.txt` + objdump） |
| APP usocket 用法（fd_set 32B、FIONBIO、select 等待、sendto 16、netif 取 IP、getaddrinfo hints） | `app.dec`：`0x736527C`（connect/select）、`0x7364E24`（select 辅助）、`0x73651EC`（getaddrinfo）、`0x7365464`（bind/netif/sockaddr）、`0x7365180..0x73651A6`（sendto 16 字节 sockaddr）、`0x7365906..0x7365982`（setsockopt SO_*TIMEO + fcntl） |
| `ql_nw_get_reg_status` 输出在 APP 中的重排 | `app.dec` `0x7363635`（`net.getState`）、`0x73909D8`（wrapper 转换） |
| 全 OSLO 段 BL/字面量扫描（确认无内部调用 `ql_start_data_call` 等） | 方法：对 `oslo_p0..p5.bin` 逐 2 字节扫 Thumb BL（`0xF000/0xD000` 模板）与 32-bit 字面量；脚本思路见 `tools/scratch/net_oslo_scan.txt` 生成命令（本轮一次性命令，可复跑） |
| 第一轮 IDA 脚本/输出 | `tools/scratch/net_p4_{1..7}.py/.out.txt`、`net_p2_{1..3}.py/.out.txt`、`net_app_{1..7}.py/.out.txt`、`net_start_data_call.asm`、`net_oslo_scan.txt`、`net_exports.txt`、`net_lwip_exports.txt`、`net_ql271.txt` |
| 第二轮：`ql_nw_get_reg_status` 来源/新鲜度、`ql_nw_wait_register`、拨号监听判据 | `oslo_p4.bin` `0x06AB1FAA`（源块 `0x6F110D0/0x6F11160/0x6F11100/0x6F11118/0x6F11190/0x6F111A8`、时间戳 `0x6BDF2A8/2B0/2B8`）、`0x06AB3536`（判 `1/5`）、`0x06AB5402`（`datacall_connect_network_listen_task` 读 `out[24]`）、`0x06AB495A`（`wait_register(t,0)` 包装）；`oslo_p2.bin` `0x66695BC`（秒时钟）、`0x6601528`（`[0x6B378D5]==0` 选套）；`net_p4b/p4c/p4d/p4f.out.txt`、`net_p2a.out.txt`、`net_p2i.out.txt` |
| 第二轮：首参语义/范围（1..8、436 B 槽、255 越界） | `net_start_data_call.asm`（`subs r0,r7,#1; cmp r0,#8`；`109*(a1-1)`；`bl 0x6ab587e`）；`net_p4b.out.txt`（`ql_get_data_call_info`/`ql_stop_data_call`/`ql_set_auto_connect`）；`net_p4d.out.txt`（`0x6F11B74` 引用点）；`net_p4e/p4f.out.txt`（`wait_register` 调用方） |
| 第二轮：fd 分配 / `fd_set` / select 就绪 / 事件回调 / connect / close / recv | `oslo_p2.bin` `0x65FB17C`(alloc_socket：表 `0x6EEA4F8` 128×44B 从 0 起)、`0x65FB11E`(get_socket)、`0x65FDBDE`(selscan：`i>>3`/`1<<(i&7)`)、`0x65FB53C`(事件回调：`+10/+12/+14`)、`0x65FC0C2`(connect)、`0x65FBEEA`(close)、`0x65FCF66`(recv thunk)；`net_p2c/p2d/p2f.out.txt` |
| 第二轮：hints / `addrinfo` 布局 / `lwip_freeaddrinfo` / `_with_pcid` | `oslo_p2.bin` `0x664F4A4`(核心：`hints+4` family 校验、`a3[2]/a3[3]`、`*a3&4`/`*a3<<31`)、`0x664EF84`(填充：`+4/+8/+12/+16/+20/+24/+28`、`ai_addr=node+32`)、`0x664F900`/`0x664F910`(thunk)、`0x664EF2E`(free：沿 `+28`)、`0x6628200`(netif_find_by_pcid)；`net_p2e/p2f.out.txt` |
| 第二轮：sockopt / ioctl / fcntl / errno 表 / `getTcpState` | `oslo_p2.bin` `0x65FF2E6`(getsockopt 接受列表)、`0x6600344`(setsockopt)、`0x65FF7E2`(ioctl：FIONBIO+FIONREAD)、`0x6600892`(fcntl `0x6600914..`)、`0x6698C24` + 表 `0x66F3400`（`err2errno`）、`0x6600978`(getTcpState：`pcb+0x3D`)、`0x65FB53C`；`net_p2g.out.txt`、`net_p2d.out.txt`、`net_p2e.out.txt` |
| 第二轮：APP 判据（`sim.getStatus`/`net.getState`/connect/读重试/`settimeout`/`getsockopt`/socket 创建） | `app.dec`：`0x7363FA4`（`sim.getStatus` 表项，实际走 `0x7390C94`）、`0x7363634`（`net.getState`）、`0x736527C`（connect）、`0x7364E24`（读循环）、`0x7365906`（`settimeout`：`SO_*TIMEO={0,100000}` + `fcntl`）、`0x7365000`/`0x73656B8`（getsockopt：`(0xFFF,2)`、`(6,11)`）、`0x7365B38`（socket 创建/预 bind）、`0x73651EC`（hints）、`0x7365464`（bind）；`net_app2/app3/app4.out.txt`、`net_app_3/4/7.out.txt` |
| 第二轮脚本/输出 | `tools/scratch/net_ida_p2{a..k}.py`、`net_ida_p4{b..f}.py`、`net_ida_app{2,3,4}.py`、`net_findlit*.py`、`net_findmov.py`、`net_findat.py`、`net_scan_imm.py`、`net_dis_*.py`；输出 `net_p2{a,c..k}.out.txt`、`net_p4{b..f}.out.txt`、`net_app2/3/4.out.txt`；汇总 `tools/scratch/net_abi_findings2.md` |

> 归档只读约定：所有 IDA 数据库先复制到 `tools/scratch/net_ida/` 再打开（`app.dec.i64`、`oslo_p2.bin.i64`、
> `oslo_p4.bin.i64`），归档原文件未修改；`oslo_p4`/`oslo_p2` 副本上为反编译做了 `del_items/auto_make_code/add_func`
> （仅副本）。
