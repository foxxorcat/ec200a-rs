# 4G 驻网 / PDP / lwIP 最小闭环 ABI 调研（BETA0002 / BETA0905）

> 范围：纯 Rust APP 替换 QuecPython APP 后，要打通「SIM → 驻网 → PDP 数据拨号 → lwIP TCP/UDP」所需的
> OSLO 导出函数、精确签名、结构体布局、常量与调用顺序。**只读调研，不含业务代码**。
>
> 底座：BETA0002（FBF `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin`）/ OSLO `FALCON_CP_MIFI_TX_lzma.bin`。
> 地址全部取自 [`docs/oslo_exports.csv`](oslo_exports.csv)（`oslo_addr` 为偶地址，运行期函数指针 = `oslo_addr | 1`，
> 即 CSV 的 `fn`）；OSLO 段基址：p2=`0x06570000`（lwIP）、p4=`0x069F0000`（`ql_*` 与数据拨号）、
> p5=`0x06B02F58`（数据/BSS），见 [`docs/memory_map.md`](memory_map.md) §3.1。
>
> 证据等级标注（全文统一）：
> * **[核]** 本轮由 IDA 反编译/反汇编或原始字节直接核对（给出地址）；
> * **[推]** 由 APP 调用点 / OSLO 调用链推断（给出调用点地址），签名或语义未逐条反汇编确认；
> * **[未]** 静态无法确认，或本轮未追到，下一轮需实测/补查。
>
> 本轮 IDA 工作副本（只读归档的拷贝，归档原 DB 未打开）：`tools/scratch/net_ida/{oslo_p2,oslo_p4,app}.dec*`；
> 脚本与输出：`tools/scratch/net_*.py` / `net_*.out.txt`（清单见 §6）。

---

## 0. 结论速查

1. **驻网（attach/register）是自动的**：OSLO 自己管 modem/RIL；原 APP 的 `net`/`sim` 模块只**查询**状态
   （`ql_nw_get_reg_status`、`ql_sim_get_card_status`），不存在「APP 调某函数去注册」的路径。**[核+推]**
2. **PDP 不是无条件自动激活的**：OSLO 有自动拨号监听线程（`datacall_connect_deel_task`，日志
   `listening network!` / `start datacall!` / `datacall reconnect!`），但它受**每 SIM 的 auto-connect 标志**
   `[0x6F11B74 + 436*(sim-1)]` 控制；该标志**只由 `ql_set_auto_connect(sim, enable)` 写**，
   镜像里没有静态初始化（位于 OSLO 运行期 RAM，未核对 BSS 清零/NV 加载）。原 APP 的 **C 启动代码从不调用
   `ql_start_data_call`/`ql_set_auto_connect`**；只有 Python 层 `dial.start(...)` / `dial.setAutoConnect(...)`
   才会调用。**[核]**
3. 因此纯 Rust APP **必须显式拨号**（推荐直接 `ql_start_data_call`，或先 `ql_set_auto_connect(sim,1)` 再轮询）。
   最稳的最小序列（默认同步模式，内部等驻网 + 激活 PDP 后返回）：

   ```text
   ql_start_data_call(sim_id=1, ip_version=0, apn, user, pass, auth_type)   // 0=成功，-1=失败（阻塞）
   ql_get_data_call_info(1, 2, &info84)                                     // info.v4.state==1 即已激活；取 IP/DNS
   lwip_socket / lwip_connect / lwip_send(to) / lwip_recv(from) / lwip_close
   ```

   详见 §1、§4。
4. 原 APP 的拨号实现链（可直接照抄调用顺序）：`dial` 模块表 `0x73D3EF4` → `dial.start` `0x736093C` →
   `app_datacall_start` `0x738FF88` → `ql_get_data_call_info`（查状态）→ `ql_set_data_call_asyn_mode` →
   `ql_stop_data_call` → `ql_wan_start(回调)` → `ql_start_data_call(6 参)`。**[核]**
5. lwIP 侧不需要 APP 做 `lwip_init`（OSLO 启动即初始化）；`lwip_*` 失败返回 `-1`，错误码用
   `ql_get_soc_errno()` 读（`0x06AD9C50`，无参，返回 `*(u16*)0x6B521F0`）。**[核]**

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
  再转给 `[0x746EDEC]`。→ **`ql_wan_start(cb)` 的 `cb(profile, status)`：`profile` 为 0 基 SIM 索引，
  `status==1` 表示 PDP 已连接**（`profile` 0 基由 `216*profile+0x746E725` 与 per-SIM 数组基址 `0x746E650`、
  步长 216、`+0xD5` 偏移推出；OSLO 侧调用点未逐条核对，**[推]**）。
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

### 1.3 APN 从哪来

| 途径 | 函数 | 行为（[核]） |
|---|---|---|
| modem 默认 APN（`AT*CGDFLT`） | `ql_nw_get_apn(buf, idx<2)` `0x06AB3960` | 发 `AT*CGDFLT?`，取字段 1 拷入 `buf`；0=成功，1=失败 |
| 写回 modem 默认 APN | `ql_nw_set_apn(apn, idx<2)` `0x06AB3898` | 读 `AT*CGDFLT?` 各字段，把字段 1 换成 `apn`，再 `AT*CGDFLT=1,...` 写回；0=成功，1=失败（`idx` 只做 `<2` 校验，具体含义 **[未]**） |
| PDP 上下文 APN（`AT+CGDCONT?`） | `ql_datacall_get_apn(src, idx, out, sim_id)` `0x06AB608C` | `src==2`：读 `AT+CGDCONT?` 第 2 字段到 `out`；`src==3`：从缓存（`436*(sim-1)+0x6F11D0C` 标志）拷 APN；0=成功，-1=失败；`idx` 必须 0/1 |
| 调用方直接给 | `ql_start_data_call(..., apn, user, pass, auth)` | APN/user/pass 各最多 128 字节（`strncpy` 到 436 字节控制块：`+16`/`+145`/`+274`，auth 在 `+404`） |

原 APP 的 `net.getApn`/`dial.getApn` 走 `ql_nw_get_apn`（wrapper `0x07394310`，调用点 `0x7390BC0`）；
`ql_datacall_get_apn` 的 wrapper `0x07392D62` 在 APP 中**无调用者**（只有常量池/名字引用）→ 该 API 在本
APP 中未使用。**建议**：APN 由 APP 配置/用户提供；未配置时先用 `ql_nw_get_apn(buf, 0)` 读 modem 默认值，
再传给 `ql_start_data_call`。`ql_datacall_get_apn(2, 0, buf, 0)` 也可作为读取 `AT+CGDCONT?` 的备用。**[推]**

---

## 2. 最小函数清单（地址 + 精确签名 + 返回/阻塞语义）

> 约定：地址为 BETA0905 导出表 `oslo_addr`（偶）；调用时用 `oslo_addr | 1`（Thumb）。
> 签名中 `u8/u32` 为寄存器宽度；AAPCS：r0..r3 + 栈。凡标 **[推]** 的签名由 APP 调用点/参数校验反推，
> 未做完整反编译确认。

### 2.1 SIM / 驻网 / 网络状态（p4）

| 函数 | oslo_addr | 签名 | 返回 | 证据 |
|---|---|---|---|---|
| `ql_sim_get_card_status` | `0x06A56208` | `int ql_sim_get_card_status(int *status)` | 0=成功；`*status` 为 0..20 的状态码（modem 状态→码表见 §3.2） | 反编译 `0x6A56208`；APP 调用 `0x7390CA0` 传 1 个指针 **[核]**；返回码 0=成功由 APP `!=0 → -1` 推 **[推]** |
| `ql_nw_get_reg_status` | `0x06AB1FAA` | `int ql_nw_get_reg_status(void *out48)` | 0=成功；1=参数 NULL；填 48 字节（两块 24 字节） | 反编译 `0x6AB1FAA`：`if (a1==0) return 1;` 拷 24+24 字节 **[核]**；字段语义 **[未]** |
| `ql_nw_get_apn` | `0x06AB3960` | `int ql_nw_get_apn(char *buf, u32 idx)` | 0=成功，1=失败（`idx>=2` 或 AT 失败） | 反编译 `0x6AB3960` **[核]** |
| `ql_nw_set_apn` | `0x06AB3898` | `int ql_nw_set_apn(const char *apn, u32 idx)` | 0=成功，1=失败 | 反编译 `0x6AB3898` **[核]** |
| `ql_nw_get_signal_strength` | `0x06AB2150` | **[未]**（APP 调用点 `0x7390900`） | — | 仅登记 |
| `ql_nw_get_csq` | `0x06AB1E36` | **[未]** | — | 仅登记 |
| `ql_nw_get_operator_name` | `0x06AB1F40` | **[未]** | — | 仅登记 |
| `ql_nw_get_config` / `ql_nw_set_config` | `0x06AB1DC0` / `0x06AB1EC6` | **[未]** | — | 仅登记 |
| `ql_nw_add_event_handler` | `0x06AB352C` | **[未]**（APP 调用点 `0x7390608`） | — | 仅登记（注册网络事件回调，内部会调 `ql_nw_get_reg_status`） |
| `ql_sim_get_imsi` / `ql_sim_get_iccid` | `0x06A562C6` / `0x06A56312` | **[未]** | — | 仅登记（内部会检查 `ql_sim_get_card_status`） |

> 注：`ql_nw_get_reg_status` 的 48 字节输出：前 24 字节来自 OSLO 网络状态表（`0x6F110D0/0x6F110E8` 一组，
> 另一组 `0x6F11118/0x6F11130`，按 `v7=(nw_state==0)` 选择），后 24 字节来自第二块（`0x6F11070/0x6F11160` 等）；
> 原 APP `net.getState` 把 12 个 `u32` 重排成 2 个 6 元组返回，见 §3.2。**哪个字段是「已注册/已附着」本轮未确认**。

### 2.2 数据拨号 / PDP / APN（p4）

| 函数 | oslo_addr | 签名 | 返回 / 阻塞 | 证据 |
|---|---|---|---|---|
| **`ql_start_data_call`** | `0x06AB59A4` | `int ql_start_data_call(u8 sim_id, u8 ip_version, const char *apn, const char *username, const char *password, u8 auth_type)` | **0=成功，-1=失败**；默认**同步阻塞**（等 `connect_task` 结果）；`ql_set_data_call_asyn_mode(1,0)` 后立即返回 | 反汇编 `0x6AB59A4..0x6AB5E5E`：`r7=sim`(1..8)、`r6=ip_version`(0/1/2)、`r2=apn`→`+16`、`r3=user`→`+145`、`[sp+0xA0]=pass`→`+274`、`[sp+0xA4]=auth`(<4)→`+404`；APP 调用点 `0x739010A..0x739011A` 完全一致 **[核]** |
| **`ql_stop_data_call`** | `0x06AB5E5E` | `int ql_stop_data_call(u8 sim_id, u8 ip_version)` | 0=成功，-1=失败 | 反汇编 `0x6AB5E5E`：`sl=sim`(1..8)、`r6=ip_version`(0..2)；APP 调用点 `0x7390050` 传 `(sim, state+4)` **[核]** |
| **`ql_get_data_call_info`** | `0x06AB587E` | `int ql_get_data_call_info(u8 sim_id, u8 ip_version, void *info84)` | 0=成功，-1=失败（`sim` 非 1..8/255、`ip_version>2`、`info==NULL`）；`memset(info,0,84)` 后填 §3.3 | 反编译 `0x6AB587E` **[核]**；APP 调用 `0x7390134`→`0x738FFA0`（`sim, 2, &info`） |
| `ql_set_auto_connect` | `0x06AB5FBC` | `int ql_set_auto_connect(u8 sim_id, u8 enable)` | 0=成功，-1=失败；`sim_id` 1..8 或 `0xFF`（全部） | 反编译 + 反汇编 `0x6AB5FBC`：写 `0x6F11B74+436*(sim-1)` **[核]** |
| `ql_set_data_call_asyn_mode` | `0x06AB6008` | `int ql_set_data_call_asyn_mode(u8 mode, u32 arg)` | 0（恒成功）；`mode=1` 异步、`0` 同步；`arg` 存 `0x6BDF394`（APP 恒传 0，语义 **[未]**） | 反汇编 `0x6AB6008`：`[0x6BDF38C]=mode; [0x6BDF394]=arg; return 0` **[核]** |
| `ql_wan_start` | `0x06AB5874` | `int ql_wan_start(void (*cb)(int profile, int status))` | 0；`cb(profile_0based, status)`，`status==1`=已连接；存 `0x6BDF390` | 反汇编 10 字节 + APP 回调 `sub_738FF10` `0x738FF10` **[核]**（profile 0 基为 **[推]**） |
| `ql_datacall_get_apn` | `0x06AB608C` | `int ql_datacall_get_apn(int src, u32 idx, char *out, int sim_id)` | 0/-1；`src` 2=`AT+CGDCONT?` 读，3=缓存；`idx<2` | 反编译 `0x6AB608C`（varargs 是 `push {r0-r3}` 造成的伪影） **[核]** |
| `ql_get_lwip_dns` | `0x06AB603C` | `int ql_get_lwip_dns(u32 sim_id, char *out64)` | 0/-1；`AT*NETDNS=%d` 应答拷入 `out`（字符串） | 反编译 `0x6AB603C` **[核]** |
| `ql_set_lwip_dns` | `0x06AB6012` | `int ql_set_lwip_dns(u8 sim_id, u32 dns1, u32 dns2)` **[推]** | 0/-1；先调 `0x06602F1A(sim-1, dns1, dns2)`，再 `sub_6A89BA2(sim, dns1, dns2)` | 反编译 `0x6AB6012`：`if (MEMORY[0x6602F1A]((u8)(a1-1), a2, a3)) return -1; sub_6A89BA2(a1,a2,a3); return 0;`；APP 包装 `0x73902F4` 要求 `a2==0` 后传 `(sim, dns1, dns2)` **[推]** |
| `ql_get_netif_data_speed` | `0x06AB613C` | `int ql_get_netif_data_speed(u32 *tx, u32 *rx)` **[推]** | 读 `0x6585BEC`/`0x6585BB0` 写入两指针 | 反编译 20 字节 **[推]** |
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
| `lwip_socket` | `0x065FD884` | `int lwip_socket(int domain, int type, int protocol)` | 返回 fd≥0 或 -1；`type` 1=STREAM、2=DGRAM（反编译 switch） **[核]** |
| `lwip_bind` | `0x065FBBBA` | `int lwip_bind(int s, const struct sockaddr *name, socklen_t namelen)` | `namelen` 必须 16 或 24；family 必须 2/10（`0x65FBC8E`/`0x65FBC92`） **[核]** |
| `lwip_connect` | `0x065FC0C2` | `int lwip_connect(int s, const struct sockaddr *name, socklen_t namelen)` | 非阻塞时返回 -1 且 errno=115（EINPROGRESS）；APP 判据 `v9==-1 && errno!=115`（`0x7365390` 区域） **[核]** |
| `lwip_listen` | `0x065FC4C6` | `int lwip_listen(int s, int backlog)` | 标准 |
| `lwip_accept` | `0x065FB662` | `int lwip_accept(int s, struct sockaddr *addr, socklen_t *addrlen)` | 标准 |
| `lwip_send` | `0x065FD6AE` | `int lwip_send(int s, const void *data, size_t size, int flags)` | 标准 |
| `lwip_sendto` | `0x065FD358` | `int lwip_sendto(int s, const void *data, size_t size, int flags, const struct sockaddr *to, socklen_t tolen)` | APP 调用点 `0x73651A6`：`(fd, data, len, 0, &sa, 16)`；`tolen` 用 16 **[核]** |
| `lwip_recv` | `0x065FCF66` | `int lwip_recv(int s, void *mem, size_t len, int flags)` | 标准 |
| `lwip_recvfrom` | `0x065FC6B4` | `int lwip_recvfrom(int s, void *mem, size_t len, int flags, struct sockaddr *from, socklen_t *fromlen)` | APP 调用点 `0x7364ECA`/`0x736538C` |
| `lwip_read` / `lwip_write` | `0x065FCF58` / `0x065FDB7E` | `int lwip_read(int s, void *mem, size_t len)` / `int lwip_write(int s, const void *data, size_t size)` | APP 的 TCP 收发用到 `lwip_write`（`0x7364FB0` 等） |
| `lwip_close` | `0x065FBEEA` | `int lwip_close(int s)` | 返回 0/-1 |
| `lwip_shutdown` | `0x065FE622` | `int lwip_shutdown(int s, int how)` | 标准 |
| `lwip_select` | `0x065FDF5C` | `int lwip_select(int maxfdp1, fd_set *readset, fd_set *writeset, fd_set *exceptset, struct timeval *timeout)` | 返回就绪 fd 数 / 0 超时 / -1 错误（errno 9）；`fd_set`=32 B、`timeval`={u32 sec,u32 usec}；详见 §3.4 **[核]** |
| `lwip_ioctl` | `0x065FF7E2` | `int lwip_ioctl(int s, long cmd, void *argp)` | 仅见 `cmd==0x8004667E`（FIONBIO）：`argp` 指向 int，非 0→置 socket 非阻塞（flags+50 的 bit1=0x2）；返回 0/-1 **[核]**；其它 cmd（FIONREAD 等）未核对 **[未]** |
| `lwip_fcntl` | `0x06600892` | `int lwip_fcntl(int s, int cmd, int arg)` | `cmd=3`(F_GETFL) 返回 0/1；`cmd=4`(F_SETFL) 只接受 `arg∈{0,1}`，1=置非阻塞（同上 bit1）、0=清；其它 cmd→-1；无效 fd→-1。**fcntl 层 `O_NONBLOCK=1`**；详见 §3.5 **[核]** |
| `lwip_setsockopt` | `0x06600344` | `int lwip_setsockopt(int s, int level, int optname, const void *optval, socklen_t optlen)` | APP 用 `SOL_SOCKET(0xFFF)` + `0x1005`/`0x1006`（SO_SNDTIMEO/SO_RCVTIMEO，optlen=8，`timeval`）；另有 `SO_REUSEADDR=4` 等（usocket 常量） **[核部分]** |
| `lwip_getsockopt` | `0x065FF2E6` | `int lwip_getsockopt(int s, int level, int optname, void *optval, socklen_t *optlen)` | 标准；APP 调用点 `0x7365028`/`0x73656E6`（`SO_ERROR` 等） **[推]** |
| `lwip_getaddrinfo` | `0x0664F900` | `int lwip_getaddrinfo(const char *node, const char *service, const struct addrinfo *hints, struct addrinfo **res)` | 0=成功，非 0=lwIP `EAI_*`；成功需 `lwip_freeaddrinfo` **[核]** |
| `lwip_getaddrinfo_with_pcid` | `0x0664F910` | `int lwip_getaddrinfo_with_pcid(const char *node, const char *service, const struct addrinfo *hints, struct addrinfo **res, u8 pcid)` | 第 5 参 **1 基**（内部 `netif_find_by_pcid(pcid-1)`）；APP 传 1 **[核]** |
| `lwip_freeaddrinfo` | `0x0664EF2E` | `void lwip_freeaddrinfo(struct addrinfo *ai)` | APP 调用点 `0x736533C` 等 |
| `lwip_getTcpState` | `0x06600978` | `int lwip_getTcpState(int s)` | 返回 TCP 状态字节（lwIP `tcp_state`：0 CLOSED…4 ESTABLISHED…10 TIME_WAIT）或 -1（errno 9）；APP 以 `<=3` 视为未建立（`0x7364F1E`） **[核]** |
| `netif_find_by_pcid` | `0x06628200` | `struct netif *netif_find_by_pcid(int pcid)` | 0 基；返回 netif 或 NULL（`sub_6628200` → `sub_662816E(0, pcid)`）；APP 传 `(u8)(sim_map-1)` **[核]** |
| `netif_get_default_nw` | `0x06ACB0A6` | `struct netif *netif_get_default_nw(void)` | 返回默认网卡或 NULL；APP 用它决定 `lwip_getaddrinfo` vs `_with_pcid`（`0x736523C` 区域） **[核]** |
| `inet_pton` / `inet_ntop` | `0x06649802` / `0x06649658` | `int inet_pton(int af, const char *src, void *dst)` / `const char *inet_ntop(int af, const void *src, char *dst, socklen_t size)` | 标准（APP `0x73654DC` 等） **[推]** |
| `ipaddr_addr` / `ipaddr_aton` / `ipaddr_ntoa` | `0x066485C0` / `0x066484AC` / `0x06648652` | lwIP `ip_addr_t` 版本（`u32 ipaddr_addr(const char*)` 等） | 仅登记，签名未核对 **[未]** |
| `lwip_gethostbyname` | `0x0664EF08` | **[未]** | 仅登记 |

**TLS（可选，不展开）**：导出表已确认存在 mbedTLS 入口（`mbedtls_ssl_init/config_init/ssl_setup/ssl_handshake/
ssl_read/ssl_write/ssl_free`、`mbedtls_net_init/connect/free`、`mbedtls_ctr_drbg_*`、`mbedtls_entropy_*`、
`mbedtls_x509_crt_*`、`mbedtls_pk_*` 等，`oslo_exports.csv` idx 339+，`category=network`）；本轮未核对签名，
下一轮若做 TLS 再单独调研。注意 `mbedtls_net_*` 内部会调 `ql_get_data_call_info`（`0x6AD4972` 调用点）。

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

**48 字节输出**（`ql_nw_get_reg_status(void *out48)`，`[核]` 偏移来自反编译与 APP 映射）：

| 偏移 | 大小 | 含义 |
|---|---|---|
| +0..+23 | 24 | 块 A（当前状态块；`net.getState` 返回的第 1 个 6 元组） |
| +24..+47 | 24 | 块 B（第 2 个 6 元组） |

APP `net.getState`（`0x7363635`）的返回顺序（`[核]` 反编译）：
`((A[0],A[2],A[3],A[1],A[5],A[4]), (B[0],B[2],B[3],B[1],B[5],B[4]))`，其中 `A[i]=out[4*i]`、`B[i]=out[24+4*i]`。
**每个 int 的语义（注册状态/漫游/LAC/CI/…）本轮未确认 → [未]**；不要拿某个固定下标当「已注册」判据，
建议直接用 `ql_start_data_call` 的同步返回值判定拨号成功。

**`ql_sim_get_card_status(int *status)`**（`[核]` 反编译 `0x6A56208`）：按 modem 内部 SIM 状态（`[0x6B3714A]`）
映射为 `*status`：`1→2, 2→8, 3→3, 4→9, 5→4, 6→10, 7→12, 8→14, 9→16, 0xA→5, 0xB→11, 0xC→13, 0xD→15, 0xE→17,
0xF→6, 0x10→7, 0x13..0x18→19, 0x19→(20 或 1), 0x1A→18, 0x1C→0, 其它→20`；另有 `state==0` 且 `[0x6B37148]==0`
→ `1`。**「就绪」对应哪个码本轮未确认（[未]）**；APP 的 `sim.getStatus` 基本原样返回该码。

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

布局由 APP 对 `res` 的访问核对（`sub_736527C`：`*(u32*)(res+20)` 作 `ai_addr`、`*(u32*)(res+16)` 作
`ai_addrlen` 传给 `lwip_connect`）——与 lwIP 标准布局一致：

| 偏移 | 大小 | 字段 | 说明 |
|---|---|---|---|
| +0 | 4 | `ai_flags` | hints 里 0（APP 不设） |
| +4 | 4 | `ai_family` | hints 里 0（AF_UNSPEC，APP 不设）；结果里为 2（IPv4） |
| +8 | 4 | `ai_socktype` | hints 里 `1`=SOCK_STREAM（APP `0x73651F0` 区域 `v15=1`）；UDP 用 `2` |
| +12 | 4 | `ai_protocol` | hints 里 0 |
| +16 | 4 | `ai_addrlen` | 结果：IPv4 为 16（与 `lwip_bind` 接受 16 一致） **[推]** |
| +20 | 4 | `ai_addr` | 指向 `sockaddr_in`（+1 为 family、+2 端口） |
| +24 | 4 | `ai_canonname` | 可为 NULL |
| +28 | 4 | `ai_next` | 链表 |

* 用法：`memset(&hints,0,32); hints.ai_socktype = 1;`（或 2）；`r = lwip_getaddrinfo(host, port_str, &hints, &res)`；
  `r!=0` 失败；成功后用 `res->ai_addr`/`res->ai_addrlen`，结束 `lwip_freeaddrinfo(res)`。**[核 hints 构造 + 推结果]**
* APP 的选择逻辑（`0x73651EC`）：`netif_get_default_nw()!=0` → `lwip_getaddrinfo(host, svc, hints, res)`；
  否则 `lwip_getaddrinfo_with_pcid(host, svc, hints, res, 1)`。`pcid` 为 1 基。**[核]**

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
* 其它 cmd → -1（`FIONREAD=0x4004667F` 等未在反编译中出现，**[未]**）。
* 与 `fcntl(F_SETFL,1)` 写同一内部位；两者等效。

**常量汇总**：

| 常量 | 值 | 来源/证据 |
|---|---|---|
| `AF_INET` / `AF_INET6` | `2` / `10` | APP usocket 模块常量表 + `lwip_bind` 比较 **[核]** |
| `SOCK_STREAM` / `SOCK_DGRAM` | `1` / `2` | usocket 模块表；`lwip_socket` switch **[核]** |
| `IPPROTO_TCP` / `IPPROTO_UDP` | `6` / `17` | usocket 模块表 **[核]** |
| `SOL_SOCKET` | `0xFFF` (4095) | usocket 模块表 + APP `movw r1,#4095` **[核]** |
| `SO_REUSEADDR` / `SO_ACCEPTCONN` / `TCP_KEEPALIVE` / `IP_ADD_MEMBERSHIP` | `4` / `2` / `2` / `1024` | usocket 模块表（标准 lwIP 值） **[核表]** |
| `SO_SNDTIMEO` / `SO_RCVTIMEO` | `0x1005` / `0x1006` | APP `lwip_setsockopt` 调用点 `0x7365944`/`0x736595C`（optlen=8, timeval） **[核调用点；编号语义按 lwIP 标准]** |
| `FIONBIO` | `0x8004667E` | APP 调用点 `-2147195266` + `lwip_ioctl` 比较 **[核]** |
| `F_GETFL` / `F_SETFL` / `O_NONBLOCK`（fcntl 层） | `3` / `4` / `1` | `lwip_fcntl` 反汇编 + APP `0x7365972/0x736597A` **[核]** |
| 内部非阻塞位 | `sock+50` 的 bit1（`0x2`） | `lwip_ioctl`/`lwip_fcntl` **[核]** |
| `EINPROGRESS` | `115` | APP connect 判据 `v10 != 115` + `ql_get_soc_errno()` **[核]** |
| `EBADF` | `9` | `lwip_select`/`lwip_getTcpState` 错误路径写 `0x6B521F0=9` **[核]** |
| 其它 errno（`EAGAIN/EWOULDBLOCK=11`、`EINVAL=22`、`ENOMEM=12`、`ECONNREFUSED=111`、`ETIMEDOUT=110`、`ENOTCONN=107`、`EISCONN=106`、`EADDRINUSE=98`、`ENETUNREACH=101`、`EHOSTUNREACH=113`、`EALREADY=114`…） | 标准 lwIP `errno.h`/newlib 值 | **仅 115、9 在本镜像核对；其余为 lwIP 标准值，未逐一验证 → [推]** |

---

## 4. 最小 TCP / UDP 闭环示例序列（伪代码，签名同 §2）

### 4.1 拨号（APP 显式激活 PDP）

```c
// 0) 前提：OSLO 已启动并初始化 lwIP/网络任务；APP 不需要 lwip_init。
//    OSLO 导出表 475 项中与数据拨号相关的均在 p4；lwIP 在 p2；均按 oslo_addr|1 调用。

// 1) 选 SIM（1 基）：0=sim1。可先读 SIM 状态（可选，枚举含义未核对）。
int sim_st;
ql_sim_get_card_status(&sim_st);              // 0=成功；sim_st 0..20

// 2) APN：优先用配置值；未配置则读 modem 默认 APN（AT*CGDFLT）
char apn[128] = {0};
if (apn[0] == 0) {
    if (ql_nw_get_apn(apn, 0) != 0) {          // 0=成功，1=失败
        ql_datacall_get_apn(2, 0, apn, 0);     // 备用：AT+CGDCONT? 第 2 字段；0/-1
    }
}

// 3) （可选）注册 PDP 状态回调；同步模式可不注册；异步模式必须注册
void wan_cb(int profile0, int status) {        // profile0: 0 基 SIM 索引；status==1 → 已连接
    if (status == 1) pdp_up = true;
}
ql_wan_start(wan_cb);                          // 返回 0

// 4) 拨号：默认同步（0x6BDF38C=0）。若之前 dial 过，先 stop。
int r = ql_start_data_call(1, 0, apn, "", "", 0);
//    sim_id=1, ip_version=0(IPv4), auth_type=0(none, 0..3)
//    r==0 → PDP 已激活（内部已等驻网 + 连接完成）
//    r==-1 → 失败（已有激活 PDP 时先 ql_stop_data_call(1, 0) 再重试）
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

### 4.2 TCP 客户端（非阻塞 connect + select + 收发）

```c
// 1) 解析地址（或直接用 inet_pton 得到 IPv4）
struct addrinfo hints = {0};
hints.ai_socktype = 1;                         // SOCK_STREAM；UDP 用 2
struct addrinfo *res = 0;
int eai;
if (netif_get_default_nw() != 0)
    eai = lwip_getaddrinfo("example.com", "80", &hints, &res);
else
    eai = lwip_getaddrinfo_with_pcid("example.com", "80", &hints, &res, 1); // pcid 1 基
// eai==0 成功；res->ai_addr(+20)/ai_addrlen(+16) 可直接用于 connect；结束 lwip_freeaddrinfo(res)

// 2) 建 socket
int fd = lwip_socket(AF_INET /*2*/, SOCK_STREAM /*1*/, 0);
if (fd < 0) { err = ql_get_soc_errno(); }

// 3) 非阻塞 connect
int one = 1;
lwip_ioctl(fd, 0x8004667E /*FIONBIO*/, &one);          // 或 lwip_fcntl(fd, 4, 1)
int r = lwip_connect(fd, (struct sockaddr *)res->ai_addr, res->ai_addrlen);
if (r < 0 && ql_get_soc_errno() != 115 /*EINPROGRESS*/) { /* 失败 */ }
lwip_freeaddrinfo(res);

// 4) 等连接完成：select 写集合（APP 同款）
fd_set wfds; memset(&wfds, 0, 32);
wfds.bits[fd >> 3] |= (u8)(1u << (fd & 7));
struct timeval tv = { 5, 0 };                          // 5 s
int n = lwip_select(fd + 1, 0, &wfds, 0, &tv);
// n>0：可写（已连上或出错）；n==0：超时；n<0：错误
if (n > 0) {
    // 确认：lwip_getTcpState(fd)==4(ESTABLISHED)；或 getsockopt(SO_ERROR=0x1007) 取错误码
    if (lwip_getTcpState(fd) != 4) { /* 连接失败，查 ql_get_soc_errno()/SO_ERROR */ }
}
int zero = 0;
lwip_ioctl(fd, 0x8004667E, &zero);                     // 恢复阻塞（可选）

// 5) 收发（阻塞模式，或配合 select 读集合 + SO_RCVTIMEO）
int nw = lwip_send(fd, buf, len, 0);                   // 或 lwip_write(fd, buf, len)
int nr = lwip_recv(fd, buf, sizeof(buf), 0);           // 或 lwip_recvfrom(...,0,0,0)
// 超时/错误：nr<0 → ql_get_soc_errno()（EAGAIN/EWOULDBLOCK=11 表示暂无数据，需 select/重试）

// 6) 关闭
lwip_close(fd);
```

* APP 的 `usocket` 实际用 `lwip_write`（TCP 发送）与 `lwip_recvfrom`（接收）、`lwip_sendto`（带对端地址的发送）；
  连接等待用 `lwip_select` + `lwip_getTcpState`；socket 超时用 `SO_RCVTIMEO`/`SO_SNDTIMEO` + `fcntl`。
* 若只做阻塞短连接：`lwip_connect` 在阻塞 socket 上直接阻塞到完成（默认 socket 为阻塞；只有
  `fcntl`/`ioctl(FIONBIO)` 或 `SO_*TIMEO` 改变行为）。

### 4.3 UDP 收发

```c
int fd = lwip_socket(AF_INET, SOCK_DGRAM /*2*/, 0);

// 绑定本地端口（可选）
struct sockaddr_in sa = {0};
sa.sin_family = 2;                 // 注意 +1
sa.sin_port   = htons(5683);       // 网络字节序
sa.sin_addr   = 0;                 // INADDR_ANY
lwip_bind(fd, (struct sockaddr *)&sa, 16);        // 16 或 24 均可（lwip_bind 只收 16/24）

// 发送到对端（APP 同款：to 传 16）
struct sockaddr_in peer = {0};
peer.sin_family = 2; peer.sin_port = htons(5683);
inet_pton(AF_INET, "192.0.2.10", &peer.sin_addr);
int n = lwip_sendto(fd, buf, len, 0, (struct sockaddr *)&peer, 16);
// 或先 connect 后 lwip_send(fd, buf, len, 0)

// 接收（阻塞；或用 select 读集合 + SO_RCVTIMEO）
struct sockaddr_in from; socklen_t fromlen = sizeof(from);
int nr = lwip_recvfrom(fd, buf, sizeof(buf), 0, (struct sockaddr *)&from, &fromlen);
// 不关心来源时 from/fromlen 可传 NULL
lwip_close(fd);
```

### 4.4 DNS 与 netif

* 解析：`lwip_getaddrinfo` / `lwip_getaddrinfo_with_pcid`（§2.3/§3.4）。lwIP DNS 服务器来自 PDP 配置
  （`info.v4.dns1/2`）或 `ql_set_lwip_dns`；`ql_get_lwip_dns` 读 modem 的 `AT*NETDNS`（字符串）。
* APP 的 `dial.setDnsserver` → `ql_set_lwip_dns(sim, dns1, dns2)`（`0x73902F4`，要求 `a2==0`）；
  原 `net`/`usocket` 未直接调用 `ql_get_lwip_dns`（wrapper 存在但无调用点）**[核]**。
* `netif_find_by_pcid(pcid0)` 取指定 PDP 的 netif；`netif_get_default_nw()` 取默认网卡。
  APP 用 netif 取本地 IP 做 `bind`（`netif+16` 即 IPv4 地址，`sub_7365464` `0x73654AE`）以及决定
  `getaddrinfo` 变体（`0x73651EC`）。**若不做 `bind`/多 PDP，可只用 `lwip_getaddrinfo`**（默认网卡）。

---

## 5. 注意事项 / 风险 / 未知

### 5.1 线程与锁

* lwIP 是 **raw API + socket 封装**；socket 层内部有 core lock（`lwip_select` 入口调
  `0x675ED70(112534012, 0)`，`lwip_*` 内部走 `0x675EDD0/0x675EF40` 保护 errno 等），但**不是可重入/线程安全
  的任意并发**。原 APP 在 `getaddrinfo`/`connect`/`setsockopt` 外围加了自己的互斥：
  `sub_73673C6(121548472)` … `sub_73673B8(121548472, 1)`（`0x7365196`/`0x73651AE`、`0x7365354` 等）**[核]**。
* **建议**：所有 `lwip_*` 调用放在**同一个任务**里（或自己加互斥）；不要在中断里调用；`ql_*` 网络 API 内部
  有 OSLO 自己的 mutex（`datacall_mutex`、`nw_mutex`），但**阻塞型 `ql_start_data_call` 可能阻塞数十秒**，
  不要放在高频/看门狗敏感路径；若需并发，用 `ql_rtos_task_create` 起独立线程（参考 `ec200a-os`）。
* 回调 `ql_wan_start(cb)` 在 OSLO 线程上下文执行；APP 回调里只做置标志/发信号量（原 APP 存 `[0x746EDEC]`
  再转发给上层，不做重活）**[核]**。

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

* `sim_id`：**1 基**（1..8）；`0xFF` 在 `ql_set_auto_connect`/`ql_get_data_call_info` 中表示「全部/通配」
  （`ql_get_data_call_info` 对 `255` 会按 `436*(254)` 索引，**不要传 255**）。默认 `sim_id=1`。
* `ip_version`：0=IPv4、1=IPv6、2=两者；**不是 profile/cid**。默认 0。
* `auth_type`：0..3（0=none；1/2/3 为 PAP/CHAP/…，具体映射 **[未]**）。
* `pcid`：`lwip_getaddrinfo_with_pcid` 的 `pcid` 是 **1 基**；`netif_find_by_pcid` 是 **0 基**。
* `profile_idx`：`ql_start_data_call` **没有** profile_idx 参数（网上常见 QuecPython C 头里的
  `profile_idx` 是旧版/别的平台 API；本镜像以 `ip_version` 为第 2 参）。`dial` 的 `setPDPContext` 是另一个
  模块函数（`0x7360B9D`），本轮未展开。
* APN/user/pass：字符串最长 **128 字节**（`strncpy` 截断）；`apn` 以 `"ims"`/`"ims."` 开头会被
  `quec_check_datacall_param` 拒绝（`this apn[%d] is ims, please change apn!`）。**[核]**
* 回调 `ql_wan_start(cb)`：`cb(int profile, int status)`；`profile` 0 基；`status==1`=已连接。**[推]**

### 5.4 未决/风险（下一轮优先验证）

1. **auto-connect 默认值**（`0x6F11B74` 运行期初值）与 OSLO 启动时 `datacall_connect_deel_task` 是否自动创建
   → 上电后是否「不调 `ql_start_data_call` 也能上网」。**[未]**
2. `ql_nw_get_reg_status` 48 字节各字段语义（哪个是 reg state / 是否已注册）；本轮只知道两块 24 字节与 APP
   重排顺序。**[未]**
3. `ql_sim_get_card_status` 哪个状态码表示「SIM 就绪」。**[未]**
4. `ql_start_data_call` 同步等待的超时与失败码（是否可能返回 0 但 `v4.state!=1`）。**[未]**
5. `ql_set_lwip_dns` 的 `dns1/dns2` 类型（u32 网络序 vs 字符串）与 `0x06602F1A` 的真实语义。**[未]**
6. `lwip_connect` 对 `namelen` 的校验（是否像 `lwip_bind` 一样接受 16/24）；`getaddrinfo` 的 `ai_addrlen` 实测值。**[未]**
7. `lwip_getsockopt` 支持选项（`SO_ERROR=0x1007`、`SO_TYPE`…）、`lwip_ioctl` 是否支持 `FIONREAD`。**[未]**
8. `lwip_getTcpState` 状态值：本镜像按 lwIP 标准 `tcp_state`（APP 以 `<=3` 为未建立、`==4` 为 ESTABLISHED）；
   未逐值核对。**[推]**
9. `ql_nw_get_signal_strength`/`ql_nw_get_csq`/`ql_nw_get_operator_name`/`ql_nw_add_event_handler` 的签名与结构体。**[未]**
10. TLS/mbedTLS 入口签名与 `mbedtls_net_connect` 内部流程。**[未]**
11. `ql_nw_set_apn` 的 `idx` 含义（0/1 选哪个 APN 槽）与 `AT*CGDFLT` 写回的副作用。**[未]**

### 5.5 缓冲/所有权

* `ql_start_data_call` 的 APN/user/pass 指针只在调用期使用（内部 `strncpy` 到自己的 436 字节控制块），
  **调用返回后 APP 可释放**；`ql_get_data_call_info` 输出在 APP 提供的 84 字节缓冲；`lwip_getaddrinfo` 的
  `res` 由 lwIP 分配，必须 `lwip_freeaddrinfo`；`lwip_recv*` 数据写入 APP 缓冲。
* `ql_wan_start` 的回调指针必须长期有效（OSLO 存全局 `0x6BDF390`），不要传栈上闭包/临时函数。
* `lwip_select` 会原地改写 fd_set；每次调用前重新填。

---

## 6. 来源证据附录

| 事实 | 证据文件 / 地址 |
|---|---|
| 导出地址、Thumb 位、分类 | `docs/oslo_exports.csv`（idx 106/123–133/148–161/237–274/339+）；`docs/oslo_exports.md` |
| 懒绑定 wrapper 表（APP 侧） | `docs/ql_symbols.csv`（`ql_start_data_call` idx 205 wrapper `0x07392BB8`；`ql_stop_data_call` 206；`ql_set_auto_connect` 171；`ql_set_data_call_asyn_mode` 172；`ql_set_lwip_dns` 174；`ql_wan_start` 231；`ql_get_data_call_info` 90；`ql_datacall_get_apn` 50；`ql_get_soc_errno` 等） |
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
| 本轮 IDA 脚本/输出 | `tools/scratch/net_p4_{1..7}.py/.out.txt`、`net_p2_{1..3}.py/.out.txt`、`net_app_{1..7}.py/.out.txt`、`net_start_data_call.asm`、`net_oslo_scan.txt`、`net_exports.txt`、`net_lwip_exports.txt`、`net_ql271.txt` |

> 归档只读约定：所有 IDA 数据库先复制到 `tools/scratch/net_ida/` 再打开（`app.dec.i64`、`oslo_p2.bin.i64`、
> `oslo_p4.bin.i64`），归档原文件未修改；`oslo_p4`/`oslo_p2` 副本上为反编译做了 `del_items/auto_make_code/add_func`
> （仅副本）。
