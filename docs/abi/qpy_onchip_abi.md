# EC200A BETA0905 片内能力与 QuecPython ABI

核对对象为 BETA0905 原厂 `app.dec`、同版 OSLO p0…p5 和 [Rust HAL](../../crates/ec200a-hal/src/lib.rs)。真机数据来自用户对 `1fbd56b` 与 `8b0c1b6` 的验收。第 3…5 批已接入事件、短信和 A/B 配置，以下分别标注静态证据、主机模拟与仍待真机核验的行为。

## 先看结论

| 立项问题 | 结论与边界 |
|---|---|
| PC 能否先代替 RMII 下游 | [核] RNDIS 下 PC 已接入 `LISTEN LAN` 并完成 4G 公网转发。RNDIS 0x43 与 ECM 0x45 的描述符都保留 AT 和 modem4 的端点。[未] 跨模式重枚举、规则覆盖和 RMII 数据面。 |
| 开关 USB 网卡是否无持久副作用 | [核] 改模式会写配置。普通 `open/close` 也经过自动网卡参数保存逻辑。已有自动拨号配置且无法还原时只查询。 |
| 短信能否独立做 | [核] 有 21 个相关导出、两类到达事件和单独的回调任务。HAL 已支持存储查询、索引事件、显式读发与单条删除。本板 ME 普通到达为零基。[未] VoLTE 索引与 IMS 承载。 |
| `net_demo` 会自动校时吗 | [核] OSLO 自己处理 NITZ，开关缺失时默认启用，存在写 RTC 路径。本板已观察到 UTC+8 与 RTC 对应。[未] 每次启动何时拿到有效时间。入网或 PDP 成功都不能充当已校时信号。 |
| 低成本系统能力 | [核] 电压、开关机原因、PowerKey 状态、CRC 文件和 RTOS 定时器均有落点。PowerKey 回调会改变长按的默认处理，软关机存在失联风险。 |

**证据约定**　[核] 表示镜像字节、IDA 交叉引用、当前仓库源码或明确标注的用户实测和主机模拟结果。官网信息只在明确标注“官网”时表示文档承诺。[推] 表示由调用点、字段用途或协议推导。[未] 表示静态证据不足。函数地址统一写偶数代码地址，导出编号对应 [oslo_exports.csv](oslo_exports.csv) 的零基序号，Thumb 函数指针需保留 bit 0。`0x073…` 为原厂 APP 证据，Rust APP 装载后不能跳入这些地址。C 原型表达 AAPCS 的参数槽，`u8/u16/u32/i32` 表示宽度，`char*` 默认指 NUL 结尾字节串。未观察到的限定符、枚举名、调用者未消费的返回寄存器不作为 SDK 头文件保证。

官方对照采用移远 [USBNET](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/peripherals/misc/misc.USBNET.html)、[sms](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/iotlib/sms.html)、[net](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/iotlib/net.html)、[dataCall](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/iotlib/dataCall.html)、[sim](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/iotlib/sim.html)、[PowerKey](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/peripherals/misc/misc.PowerKey.html)、[Power](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/peripherals/misc/misc.Power.html)、[Timer](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/peripherals/machine/machine.Timer.html)、[wifiScan](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/gnsslib/wifiScan.html)、[voiceCall](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/iotlib/voiceCall.html)、[modem](https://docs.quectel.com/zh/QuecPython/QuecPython/api_reference/syslib/modem.html)、[USB 网卡指南](https://docs.quectel.com/zh/QuecPython/QuecPython/Application_guide/network-comm/nic/usbnet/index.html)、[语音短信 FAQ](https://docs.quectel.com/zh/QuecPython/QuecPython/FAQ/network/voicecall-and-sms.html)。官网跨机型，支持列表、Python 返回元组和 C 布局分别核对。关联资料见 [OSLO 能力](oslo_capabilities.md)、[网络 ABI](../net/net_abi.md)、[USB port3](usb_port3.md) 和 [TLS ABI](../net/tls_abi.md)。

## 1. 从实际注册表枚举

[核] `app.dec` 基址 `0x07330000`，764600 B，SHA-256 为 `0cc6aa48dfbb91f83d66f15df54f3ddfb4769901cc0eda47c23d79b19f795a87`。用 `tools/ida/ida_eval.py` 检查同版副本的伪码和调用点，对没有函数边界或寄存器推断冲突的位置回读原始 Thumb 指令、常量池及表项。按下列边界可重复盘点。

1. `0x073AEE0C` 的四字为 `0,0x197,0x32,0x073AEE1C`。只取 `[0x073AEE1C,0x073AEFAC)` 的 50 对键和对象。`sys/usys`、`time/utime`、`binascii/ubinascii` 各共享一个对象，共 47 个不同对象。`__main__` 是动态字典。`osTimer/fota/lwm2m/webserver` 直接注册类型。
2. QSTR 键低三位为 2，第一池按 `(key >> 3) - 2` 索引 1024 项。模块类型 `0x073AEFAC` 取对象 +4，类型对象 `0x073B04D8` 取 +0x38 的 locals 和 +0x0C 的构造槽。字典 `0x073ADA4C` 取 +8 的容量及 +12 的表指针，逐项判别对象，不能靠相邻字符串推算结尾。
3. 固定参数函数类型 `0x073AE630/66C/6A8/6E4` 取 +4，可变参数类型 `0x073AE720` 取 +8，`0x073B0424/0460` 再解包。沿模块和类型字典共 142 条对象路径、704 条函数或方法路径，去重后 572 个代码入口。常量、隐式运算符和 VM 槽不计入方法。下表另列局部字典未直接挂出的返回类型与冻结代码。

### 1.1 重点存在性与官网差异

| 名称 | 本版实际支持 |
|---|---|
| `USBNET`、`misc` | [核] `from misc import USBNET`，无同名顶层注册。`Power` 与 `USBNET` 是子模块，`PowerKey` 是类型。`misc.USB` 只管连接状态和回调。官网的 `getNat/setNat` 有机型限定，此版没有这两个方法。 |
| `sms`、`modem`、`sim`、`net` | [核] 全部原生注册。身份和信号基础查询已在 HAL，短信、运营商、小区、CFUN、热插拔及网络事件见后文。`modem` 另有 SN、型号、版本、产品 ID。 |
| `dataCall` | [核] 可见冻结 `dataCall.py` 和原生 `dial` 两层。`dial.useAttachApn` 的 `0x0736037C` 直接取 `NOT SUPPORT`。不要由冻结函数名字推断底层全部可用。 |
| `machine.Timer` | [核] 有 Timer0…3，ONE_SHOT=2、PERIODIC=1。`start 0x0735DB00 → 0x0735DA1C → 0x0738ECE0/ED3C`，`stop 0x0735DC18 → 0x0738ED94`。12 B 对象存 handle、cb、ctx。经 `0x07394B28/5C/A8/DC` 到 #82…85 `0x06A53EF0/3EF4/3F08/3F0C` 的 `ql_rtos_timer_create/start/stop/delete`。官网称硬件定时器，[未] 没有证据证明独占四个硬件通道或微秒定时。 |
| `voiceCall` | [核] 有呼叫和事件接口，#171…174、176…180 有相应导出。`setAutoRecord/startRecord/stopRecord/startRecordStream/readRecordStream` 在 `0x0736691C/6910/6904/6F44/68F8` 取 `0x073D3BA0` 的 `NOT SUPPORT`。[未] 具体 SKU、VoLTE 与音频硬件另验。 |
| `wifiScan` | [核] 两个 QSTR 池、原生表及冻结名均无此名，官网支持表也未列 EC200A。`network.ASR5803W` 与 #448 起的 `quec_wlan_*` 面向外接 WLAN，不能算片内扫网。 |

### 1.2 原生方法总表

整表为 [核] 注册名，归档列为对照 [HAL 源码](../../crates/ec200a-hal/src/lib.rs) 后的工程判断。**已** 表示 HAL 有相应能力，**片** 表示不加新外设即可研究或测试，含 VM 纯软件及需要 SIM、USB、网络服务的项目，**外** 表示完整功能验收要外设、接线或测量仪器。混合行在末列划界。登记不保证可用，标为桩的方法见上表。待封装、仅待验收和主动排除的能力见 [HAL 差距表](../hal/roadmap_and_gaps.md#qpy-gaps)。路径下的类型和子模块在父行列出，无显式方法的子类型不重复列行。构造列给出非空 make_new 代码地址。

| 归档 | 注册路径 | 对象地址 | 构造 | 显式函数、方法和子项 | 范围 |
|---|---|---|---|---|---|
| 片 | `__main__` | `0x073B4BA4` | — | — | 动态环境 |
| 片 | `builtins` | `0x073ABD88` | — | `__build_class__ __import__ __repl_print__ abs all any bin callable compile chr delattr dir divmod eval exec execfile getattr setattr globals hasattr hash help hex id input isinstance issubclass iter len locals max min next oct ord pow print repr round sorted sum open`<br>子项 `bool bytes bytearray complex dict enumerate filter float frozenset int list map memoryview object property range reversed set slice str super tuple type zip classmethod staticmethod BaseException ArithmeticError AssertionError AttributeError EOFError Exception GeneratorExit ImportError IndentationError IndexError KeyboardInterrupt SoftReset KeyError LookupError MemoryError NameError NotImplementedError OSError OverflowError RuntimeError StopAsyncIteration StopIteration SyntaxError SystemExit TypeError ValueError ViperTypeError ZeroDivisionError` | — |
| 片 | `builtins.bytes` | `0x073AFAB0` | `0x07344E7C` | `decode encode find rfind index rindex join split rsplit startswith endswith strip lstrip rstrip format replace count lower upper isspace isalpha isdigit isupper islower` | — |
| 片 | `builtins.bytearray` | `0x073AD4A0` | `0x0733FD98` | `append extend decode` | — |
| 片 | `builtins.dict` | `0x073ADA4C` | `0x07340E82` | `clear copy get items keys pop popitem setdefault update values __getitem__ __setitem__ __delitem__` | — |
| 片 | `builtins.frozenset` | `0x073AF35C` | `0x07343EA2` | `copy difference intersection isdisjoint issubset issuperset symmetric_difference union __contains__` | — |
| 片 | `builtins.int` | `0x073AEAA8` | `0x073422EC` | `from_bytes to_bytes` | — |
| 片 | `builtins.list` | `0x073AED54` | `0x073430C0` | `append clear copy count extend index insert pop remove reverse sort` | — |
| 片 | `builtins.object` | `0x073AF060` | `0x07343790` | `__init__ __new__` | — |
| 片 | `builtins.property` | `0x073AF184` | `0x07343800` | `getter setter deleter` | — |
| 片 | `builtins.set` | `0x073AF398` | `0x07343EA2` | `add clear copy discard difference difference_update intersection intersection_update isdisjoint issubset issuperset pop remove symmetric_difference symmetric_difference_update union update __contains__` | — |
| 片 | `builtins.str` | `0x073AFAEC` | `0x07344C5C` | `decode encode find rfind index rindex join split rsplit startswith endswith strip lstrip rstrip format replace count lower upper isspace isalpha isdigit isupper islower` | — |
| 片 | `builtins.tuple` | `0x073AFEE8` | `0x073465F8` | `count index` | — |
| 片 | `micropython` | `0x073AC5CC` | — | `const opt_level heap_lock heap_unlock kbd_intr schedule` | — |
| 已片 | `uio` | `0x073AC258` | — | `open`<br>子项 `IOBase FileIO TextIOWrapper StringIO BytesIO` | fs 已有文件子集，VM 流另计 |
| 片 | `uio.FileIO` | `0x073B9294` | `0x073538FC` | `read readinto readline readlines write flush close seek tell __del__ __enter__ __exit__` | — |
| 片 | `uio.TextIOWrapper` | `0x073B92D0` | `0x073538FC` | `read readinto readline readlines write flush close seek tell __del__ __enter__ __exit__` | — |
| 片 | `uio.StringIO` | `0x073AFD84` | `0x0734621C` | `read readinto readline write seek tell flush close getvalue __enter__ __exit__` | — |
| 片 | `uio.BytesIO` | `0x073AFD48` | `0x0734621C` | `read readinto readline write seek tell flush close getvalue __enter__ __exit__` | — |
| 片 | `ucollections` | `0x073AC180` | — | `namedtuple`<br>子项 `deque` | — |
| 片 | `ucollections.deque` | `0x073AD798` | `0x0734085C` | `append popleft` | — |
| 片 | `ustruct` | `0x073AC65C` | — | `calcsize pack pack_into unpack unpack_from` | — |
| 片 | `math` | `0x073AC42C` | — | `sqrt pow exp expm1 log log2 log10 cosh sinh tanh acosh asinh atanh cos sin tan acos asin atan atan2 ceil copysign fabs floor fmod frexp ldexp modf isfinite isinf isnan trunc radians degrees erf erfc gamma lgamma` | — |
| 片 | `cmath` | `0x073AC108` | — | `phase polar rect exp log log10 sqrt cos sin` | — |
| 片 | `usys` | `0x073AC6B0` | — | `exit print_exception` | — |
| 片 | `sys` | `0x073AC6B0` | — | `exit print_exception` | — |
| 片 | `gc` | `0x073AC1EC` | — | `collect disable enable isenabled mem_free mem_alloc threshold` | — |
| 已片 | `_thread` | `0x073AC9B4` | — | `get_ident stack_size start_new_thread exit allocate_lock allocate_semphore allocate_semaphore delete_lock delete_semphore delete_semaphore get_heap_size stop_thread threadIsRunning`<br>子项 `LockType` | 任务、锁、信号量已有 |
| 已片 | `_thread.LockType` | `0x073ACA4C` | — | `__del__ acquire release locked __enter__ __exit__` | 任务、锁、信号量已有 |
| 片 | `_uasyncio` | `0x073B7CF0` | — | —<br>子项 `TaskQueue Task` | — |
| 片 | `_uasyncio.TaskQueue` | `0x073B7D8C` | `0x0734EC4E` | `peek push_sorted push_head pop_head remove` | — |
| 片 | `uerrno` | `0x073ACC48` | — | — | — |
| 片 | `uctypes` | `0x073B822C` | — | `sizeof addressof bytes_at bytearray_at`<br>子项 `struct` | — |
| 片 | `uzlib` | `0x073B8E18` | — | `decompress`<br>子项 `DecompIO` | — |
| 片 | `uzlib.DecompIO` | `0x073B8D1C` | `0x073522F0` | `__del__ read readinto readline` | — |
| 片 | `ujson` | `0x073B85DC` | — | `dump dumps load loads` | — |
| 片 | `ure` | `0x073B87F0` | — | `compile match search` | — |
| 片 | `uhashlib` | `0x073B8410` | — | `hash_sha1 aes_ecb hash_base64`<br>子项 `sha256 sha1 md5` | — |
| 片 | `uhashlib.sha256` | `0x073B8560` | `0x073500E2` | `update digest` | — |
| 片 | `uhashlib.sha1` | `0x073B84F4` | `0x0735005E` | `update digest` | — |
| 片 | `uhashlib.md5` | `0x073B8488` | `0x0734FFD2` | `update digest` | — |
| 片 | `ucryptolib` | `0x073B8004` | — | —<br>子项 `aes` | — |
| 片 | `ucryptolib.aes` | `0x073B808C` | `0x0734F2D4` | `encrypt decrypt` | — |
| 片 | `binascii` | `0x073B7EB0` | — | `hexlify unhexlify a2b_base64 b2a_base64 lrc` | — |
| 片 | `ubinascii` | `0x073B7EB0` | — | `hexlify unhexlify a2b_base64 b2a_base64 lrc` | — |
| 片 | `urandom` | `0x073B8664` | — | `__init__ getrandbits seed randrange randint choice random uniform` | — |
| 片 | `uselect` | `0x073B8944` | — | `select poll` | — |
| 已片 | `ussl` | `0x073B8BA4` | — | `wrap_socket` | TLS 客户端已有，流接口另评 |
| 已片 | `uos` | `0x073D5F88` | — | `__init__ uname uname2 urandom sdkver ilistdir listdir mkdir rmdir chdir getcwd remove rename stat statvfs mount umount`<br>子项 `VfsLfs1 VfsEmmc VfsSd` | 文件读写、stat、改删名已有，挂载等另评 |
| 片 | `uos.VfsLfs1` | `0x073B9258` | `0x07353354` | `mkfs open ilistdir mkdir rmdir chdir getcwd remove rename stat statvfs mount umount` | — |
| 外 | `uos.VfsEmmc` | `0x073B953C` | `0x07353C60` | `mount umount open chdir getcwd ilistdir mkdir remove rename rmdir stat statvfs` | — |
| 外 | `uos.VfsSd` | `0x073B9578` | `0x07353BF4` | `mount umount open chdir getcwd ilistdir mkdir remove rename rmdir stat statvfs` | — |
| 片外 | `machine` | `0x073D4920` | — | `SoftReset`<br>子项 `Pin ExtInt UART SPI I2C Timer RTC WDT` | 复位和各类见分行 |
| 已外 | `machine.Pin` | `0x073D2630` | `0x0735D650` | `__del__ init value off on write read set_dir get_dir blink` | 数字输入输出已有 |
| 已外 | `machine.ExtInt` | `0x073D1C1C` | `0x0735CFA8` | `__del__ line enable disable read_count count_reset read_level` | 边沿等待、计数已有 |
| 已外 | `machine.UART` | `0x073D2E08` | `0x0735DF0C` | `__del__ init close any read set_callback readline readinto write writeOnce readOnce control_485 rx_auto_disable` | 收发已有，485 需收发器 |
| 已外 | `machine.SPI` | `0x073D1E0C` | `0x0735D0C0` | `read write write_read close` | 传输已有 |
| 已外 | `machine.I2C` | `0x073D1F20` | `0x0735D2A4` | `read write close` | 传输已有 |
| 片 | `machine.Timer` | `0x073D2A50` | `0x0735DB20` | `__del__ __init__ stop start` | — |
| 已片 | `machine.RTC` | `0x073D2734` | `0x0735D9C4` | `init __del__ datetime set_alarm enable_alarm register_callback` | 日历已封装。三个闹钟方法的[原厂后端](../hal/power_and_onchip_periph.md)均直接返回 0，未安装唤醒回调 |
| 已 | `machine.WDT` | `0x073D2E84` | `0x0735E090` | `feed stop` | 软件 WDT |
| 已片 | `usocket` | `0x073D5C24` | — | `__init__ getaddrinfo inet_pton inet_ntop`<br>子项 `socket` | IPv4、TCP 监听、UDP、DNS 已有，扩展选项另验 |
| 已片 | `usocket.socket` | `0x073D5DAC` | `0x07365B38` | `__del__ close bind listen accept connect send sendall sendto recv recvfrom setsockopt getsockopt settimeout setblocking makefile fileno getsocketsta getsendacksize read readinto readline write` | IPv4、TCP 监听、UDP 已有，扩展选项另验 |
| 片外 | `misc` | `0x073D4A78` | — | `replEnable replUpdatePassswd net_light antennaSecRXOffCtrl fast_extint`<br>子项 `Power ADC PowerKey PWM PWM_V2 USB USBNET` | 系统开关、灯及引脚功能 |
| 已片 | `misc.Power` | `0x073D2FEC` | — | `powerRestart powerDown powerOnReason powerDownReason getVbatt` | 读 VBAT 和原因码，整机复位和关机要求显式传入 `ShutdownReady::Drained` |
| 已外 | `misc.ADC` | `0x073D2F20` | `0x0735E0EC` | `open read close` | mV 已有，校准需已知输入 |
| 片 | `misc.PowerKey` | `0x073D3078` | `0x0735E20C` | `__del__ powerKeyEventRegister` | 需板载按键 |
| 已外 | `misc.PWM` | `0x073D335C` | `0x0735E4C0` | `__del__ open close` | HAL 的 `pwm` 仅开放 PWM0/1 |
| 已外 | `misc.PWM_V2` | `0x073D3398` | `0x0735E548` | `__del__ open close` | 同上，未承诺 Python 参数兼容 |
| 已片 | `misc.USB` | `0x073D3414` | `0x0735E6B8` | `__del__ getStatus setCallback` | pm 连接状态已有，事件待做 |
| 已 | `misc.USBNET` | `0x073D34E4` | — | `set_worktype get_worktype get_status open close` | [核] 五项已接入。查询用 `net`，三项控制需独立授权调用 |
| 片 | `osTimer` | `0x073D50A8` | `0x07363B3C` | `__del__ start stop delete_timer` | — |
| 片 | `example` | `0x073D412C` | — | `__init__ exec` | — |
| 已片 | `dial` | `0x073D3F84` | — | `__qpy_module_deinit__ setPDPContext getPDPContext start stop setAutoConnect getInfo setCallback setAsynMode getPdpRange getRange getApn setDnsserver useAttachApn getSpeed getAddressinfo getSiminfo` | PDP 启停、状态、自动连接已有，已接 #127 观察者 |
| 已片 | `modem` | `0x073D4044` | — | `getDevSN getDevImei getDevModel getDevFwVersion getDevProductId` | IMEI、SN、型号和版本已有，产品 ID 仅返回厂商名 |
| 已片 | `utime` | `0x073D61D0` | — | `localtime mktime localtime_ex mktime_ex time sleep sleep_ms sleep_us ticks_ms ticks_us ticks_cpu ticks_add ticks_diff setTimeZone getTimeZone nitzSwitch setTimeZoneEx getTimeZoneEx` | 延时与 NITZ 查询已有，未开放时区和 NITZ 开关写入 |
| 已片 | `time` | `0x073D61D0` | — | `localtime mktime localtime_ex mktime_ex time sleep sleep_ms sleep_us ticks_ms ticks_us ticks_cpu ticks_add ticks_diff setTimeZone getTimeZone nitzSwitch setTimeZoneEx getTimeZoneEx` | 同 utime |
| 片 | `utils` | `0x073D5F90` | — | —<br>子项 `crc32` | — |
| 片 | `utils.crc32` | `0x073D6AFC` | `0x073678DC` | `update` | — |
| 已片 | `sms` | `0x073D5648` | — | `__qpy_module_deinit__ decodePdu sendTextMsg sendPduMsg deleteMsg getCenterAddr setCenterAddr setSaveLoc getSaveLoc searchTextMsg searchPduMsg getPduLength getMsgNums setCallback getMsgStatus` | 就绪、SMSC、CPMS、索引通知、PDU 读解、文本发送与单条删除已有 |
| 片外 | `voiceCall` | `0x073D64F8` | — | `__qpy_module_deinit__ setAutoAnswer callStart callAnswer callEnd startDtmf setFw setCallback setAutoRecord startRecord stopRecord startRecordStream readRecordStream setWaittime setAutoCancel getAutoCancelStatus mute` | 信令可测，通话音频需硬件，五项桩 |
| 已片 | `sim` | `0x073D535C` | — | `getImsi getIccid verifyPin changePin unblockPin enablePin disablePin getStatus getPhonebookStatus readPhonebook writePhonebook setSimDet getSimDet setCallback __qpy_module_deinit__ getPhoneNumber` | IMSI、ICCID、卡状态与插拔事件已有 |
| 已片 | `pm` | `0x073D46F4` | — | `create_wakelock delete_wakelock wakelock_lock wakelock_unlock get_wakelock_num autosleep` | 睡眠锁和 autosleep 已有 |
| 已片 | `net` | `0x073D4E1C` | — | `__qpy_module_deinit__ csqQueryPoll getState getConfig setConfig nitzTime operatorName getNetMode getSignal getCellInfo getCellInfos getCi getLac getMnc getMcc setModemFun getModemFun setCallback setApn getApn getServingCi getServingLac getServingMnc getServingMcc` | 注册、CSQ、信号、读 APN、运营商、小区、NITZ、注册事件已有。CFUN 切换须显式调用 `set_cfun` |
| 片 | `cellLocator_qpy` | `0x073D35B0` | — | `encodeCellLocreq getCellLocreq` | — |
| 外 | `ethernet` | `0x073D40CC` | — | —<br>子项 `YT8512H` | YT8512H |
| 外 | `ethernet.YT8512H` | `0x073D6F58` | `0x07368620` | `__del__ set_addr set_dns set_up set_down dhcp ipconfig set_default_network_card set_default_NIC status speed node config` | YT8512H |
| 片 | `fota` | `0x073D4684` | `0x073613A8` | `__del__ write flush verify httpDownload ftpDownload` | 仅列能力，升级高风险 |
| 片 | `atcmd` | `0x073D350C` | — | `sendSync` | — |
| 片 | `csd` | `0x073D3B38` | — | `__qpy_module_deinit__ init modemConfig modemImsConfig isOk dialerConnect dialerReject dialerAnswer setRecvCallback sendData getDialerStatus getRingNumber` | 依赖承载与运营商 |
| 片 | `lwm2m` | `0x073D487C` | `0x0736165C` | `__del__ init deinit register unregister config update stat register_call` | — |
| 片 | `webserver` | `0x073D6E1C` | `0x07367D6C` | `__del__ send recv async_wait stop_session` | — |
| 外 | `network` | `0x073D6FFC` | — | —<br>子项 `ASR5803W` | ASR5803W |
| 外 | `network.ASR5803W` | `0x073D7290` | `0x07368D28` | `__del__ config active isconnected status set_default_NIC` | ASR5803W |
| 片 | `uarray` | `0x073ABB4C` | — | —<br>子项 `array` | — |
| 片 | `uarray.array` | `0x073AD464` | `0x0733FCD4` | `append extend decode` | — |

### 1.3 未直接挂在父字典里的类型

[核] 再扫描 APP 中所有类型指针和有效 locals 字典，找到以下 11 个独立对象。名称用 type +4 高半字 QSTR，保留原拼写。它们不额外增加导入名。

| 归档 | 类型 | 对象地址 | 局部字典键 |
|---|---|---|---|
| 已片 | `semphore` | `0x073ACA88` | `__del__ acquire release getCnt` |
| 片 | `bound_method` | `0x073AD5B4` | `get_info` |
| 片 | `generator` | `0x073AE8AC` | `close send throw pend_throw` |
| 片 | `iterator` | `0x073AF110` | `__del__` |
| 片 | `match` | `0x073B8778` | `group` |
| 片 | `ure` | `0x073B8844` | `match search split` |
| 片 | `poll` | `0x073B8960` | `register unregister modify poll ipoll` |
| 已片 | `ussl` | `0x073B8C24` | `read readinto readline write setblocking close getsocketsta __del__ getpeercert` |
| 已片 | `TextIOWrapper` | `0x073B977C` | `fileno read readinto readline readlines write seek tell flush close __enter__ __exit__` |
| 已片 | `FileIO` | `0x073BA118` | `buffer read readinto readline readlines write close __del__ __enter__ __exit__` |
| 已片 | `FileIO` | `0x073BA1D0` | `buffer read readinto readline readlines write close __del__ __enter__ __exit__` |

### 1.4 冻结库和字节码体

[核] 加载入口 `0x0733A700`，`0x073CF240` 的 26 个根指针与 `0x073CF2A8` 的 NUL 分隔文件名逐个匹配。`0x073CF3F0` 的扩展池从 QSTR 1026 起共 768 项。`[0x073D0000,0x073D1910)` 每项 16 B，第二字指向 bytecode。跳过两段变长 prelude，再读两个小端 u16 得到名称和源文件。共 401 个代码对象，扣除 26 个 `<module>` 后按来源列出 375 个体，含类、嵌套、私有、重复及推导式，不能视为全都可从模块顶层调用。全部不需新增板卡，`dataCall` 的 PDP 子集、`ql_fs` 的文件子集和 `queue` 的队列有 HAL 对应。冻结代码随原 APP 被替换。

| 归档 | 文件 | 根对象 | 非模块代码体，按地址排列 |
|---|---|---|---|
| 片 | `_boot.py` | `0x073D0000` | `_auto_activate_pdpcontext _check_data_call _repl_enable` |
| 片 | `system.py` | `0x073D1250` | `_update_jsonfile replChangPswd replSetEnable` |
| 片 | `checkNet.py` | `0x073D03E0` | `CheckNetwork __init__ check_datacall_status poweron_print_once wait_network_connected waitNetworkReady wait_network_connected` |
| 片 | `ntptime.py` | `0x073D0E70` | `sethost settime time` |
| 已片 | `dataCall.py` | `0x073D0510` | `activate deactivate getAddressinfo getApn getInfo getPDPContext getSiminfo getSpeed poweronAutoDatacall setApn setAsynMode setAutoActivate setAutoConnect setCallback setDNSServer setDnsserver setPDPContext start startByUserApns stop useAttachApn` |
| 片 | `log.py` | `0x073D0D50` | `LogRecord __getattr__ __init__ Logger __init__ _level_str critical debug error info isEnabledFor log setLevel warning basicConfig getLogger set_output` |
| 片 | `request.py` | `0x073D1020` | `Response __init__ close content json text delete get head parse_chunked_data patch post put request` |
| 片 | `umqtt.py` | `0x073D1290` | `BaseMqtt __init__ __subscribe _await_pid _recv_len _send_str _timeout check_msg close connect disconnect get_mqttsta ping publish publish_ack set_callback set_last_will subscribe wait_msg MQTTClient __init__ __loop_forever base_reconnect connect delay disconnect error_register_cb logTime publish sub_timer_task wait_msg MQTTException pid_gen` |
| 已片 | `ql_fs.py` | `0x073D0EB0` | `FileNotFoundError __init__ __str__ file_copy mkdirs path_dirname path_exists path_getsize read_json rmdirs touch write_json` |
| 片 | `app_fota_mount.py` | `0x073D01B0` | `AppFotaPkgMount __init__ __new__ can_mount fota_dir get_fota_file_name mount_disk mount_state umount_disk` |
| 片 | `app_fota_download.py` | `0x073D00C0` | `_fetch _get_download_stat _get_download_stat_by_file _update_download_stat bulk_download delete_update_file download download_forFCM362K get_download_stat get_download_stat_file get_update_flag_file get_updater_dir set_update_flag update_download_stat` |
| 片 | `checksum.py` | `0x073D0460` | `_checkError __init__ __str__ _flush_checksum bak_update bulk_update check retrieve update usr_update` |
| 片 | `file_crc32.py` | `0x073D08C0` | `_check calc` |
| 片 | `app_fota_updater.py` | `0x073D0250` | `_check_update_flag get_download_stat_file get_ext_config_file get_update_flag_file get_updater_dir update` |
| 片 | `app_fota.py` | `0x073D0040` | `new __init__ bulk_download download download_fw set_update_flag update` |
| 片 | `backup_restore.py` | `0x073D02C0` | `_check _checkError __init__ __str__ _get_backup_restore_flag bak_file bak_update main` |
| 已片 | `queue.py` | `0x073D0F80` | `Queue __init__ __pop __put clear empty get put size` |
| 片 | `sys_bus.py` | `0x073D1110` | `Lock __enter__ __exit__ __init__ acquire release TopicMap __init__ append delete fire_async fire_sync show publish publish_async publish_sync sub_table subscribe unsubscribe` |
| 片 | `event_message.py` | `0x073D0670` | `Event EventManager __init__ __process_event post_msg register_event remove_event run send start status stop wait EventMessageObject __init__ apply callback event event_name msg __call__ __init__ add_handler add_handler_via decorator clear fire name post remove_handler Queue __init__ dequeue empty enqueue size` |
| 片 | `bak_util.py` | `0x073D0350` | `SecureStorage add file read write` |
| 片 | `cellLocator.py` | `0x073D03B0` | `getLocation startLocation` |
| 片 | `ftplib.py` | `0x073D08F0` | `Error FTP __enter__ __exit__ __init__ _create_connection abort acct close connect cwd delete dir getline getmultiline getresp getwelcome login makepasv makeport mkd mlsd nlst ntransfercmd putcmd putline pwd quit rename retrbinary retrlines rmd sanitize sendcmd sendeprt sendport set_debuglevel set_pasv set_trust_pasv size storbinary storlines transfercmd voidcmd voidresp _find_parentheses _resolve_addr parse150 parse227 <genexpr> parse229 parse257 socket __enter__ __exit__ __getattr__ __init__ accept sendall` |
| 片 | `ftplibtls.py` | `0x073D0CB0` | `FTP_TLS __init__ _wrap_socket auth ccc login ntransfercmd prot_c prot_p` |
| 片 | `uwebsocket.py` | `0x073D1560` | `Client connect <genexpr> send_header ConnectionClosed NoDataException Websocket WebsocketClient __enter__ __exit__ __init__ _close close read_frame <genexpr> recv send settimeout write_frame <genexpr> urlparse` |
| 片 | `uping.py` | `0x073D14B0` | `Ping __enter__ __exit__ __init__ checksum close ping start Quel_ping ping` |
| 片 | `ymodem.py` | `0x073D16C0` | `Modem __init__ _calc_checksum _calc_crc _check_path _delete_failed_file _get_file_header _in_transfer_mode _make_file_body_info _make_file_header_info _make_send_checksum _make_send_header _send_end_packet _verify_complement _verify_recv_checksum _wait_c _wait_nak_ack abort <listcomp> recv send <listcomp> serial_trans Serial __init__ _timer_cb _uart_cb close read write _print check_file wrapper _wrapper enter_ymodem send_file` |

## 2. USBNET、端口与 PC 下游

### 2.1 五个方法的调用链

[核] [HAL 接口边界](../hal/hal_api.md#modem-services)将只读 `snapshot()` 与共享、持久模式修改分开。两次查询各自返回结果，不能据此认定采样期间没有发生切换。

[核] `misc.USBNET` 的字典只有 8 项，含 `__name__` 和两个整数常量。以下是原厂调用参数和跟踪入口，命令末尾均带 CR LF。

| 方法 | Python 偶入口 → APP 适配 | 内部命令 | 取值规则 |
|---|---|---|---|
| `set_worktype(t)` | `0x0735E774 → 0x0738F158` | `AT+QCFG="usbnet",%1d` | 只收 1 ECM、3 RNDIS，写命令成功 0，失败 −1 |
| `get_worktype()` | `0x0735E754 → 0x0738F1B4` | `AT+QCFG="usbnet"` | 第 0 行第 1 列，输出 u8，仅认 1/3 |
| `open()` | `0x0735E726 → 0x0738F264` | `AT+QNETDEVCTL=1,1,1` | 开启，绑定 CID 1，请求 URC |
| `close()` | `0x0735E718 → 0x0738F28C` | `AT+QNETDEVCTL=0,1,1` | 关闭，CID 仍是 1 |
| `get_status()` | `0x0735E734 → 0x0738F2D4` | `AT+QNETDEVCTL?` | 第 0 行第 3 列，CID/PDP 绑定判定，零基。第 0 列是 attr |

- [核] `0x073928B8 → #119 0x06AB14A6`，`int ql_atcmd_send_sync(const char *cmd, char *out, u32 cap, const char *prefix, u32 timeout)`。写入后四参为 `NULL,0,NULL,5`，查询为 `out,64,NULL,5`。内部通道 30，向 `gATMsgQ` 发送 12 B 的 channel、len、ptr。超时参数上限 600，乘 200 为等待预算。[推] 单位秒，不等于整个操作的绝对截止时间。0 成功，1 普通错误，2 CME，3 CMS，4 参数错误，5 等待超时，6 通道或响应异常。函数入口在空指针保护前即求长度。命令必需非空且有终止符。
- [核] `0x07392904 → #122 0x06AB1260`，`int ql_atcmd_get_para_value_str(char *src, int row, int col, char *dst, int cap)`。原 APP 取 30 B 字段再转整数。HAL 检查响应终止、字段返回长度及单个数字，拒绝截断和空字段。#119 用互斥量、消息队列、OSLO 堆约 2 KiB 响应暂存，内存不足可 ASSERT。无五个同名的独立 OSLO 导出。串行控制任务中执行，和短信、CFUN 等共用 AT 互斥策略，不能从回调、IRQ 或临界区进入。
- [核] `0x06B39AA0` 的 usbnet 分派关联 `0x06A27610`。读 `int 0x069F6C4E(u8 *out) → 0x067D4A10`，内部 0/1/2 分别映射 AT 值 3/2/1。写 `int 0x069F6C9C(int type)` 接受 1…3，经 `0x06A36E1E(3,buf,0xA8)` 读系统项，比较 +0x54，变化或读取失败才走 `0x06A3722E(3,buf,0xA8)`。此链写持久配置，未见当场重枚举。`0x06A35978` 有 `usb_net.bin`、MRD 和失败回退 1 的分支。[核] 官网要求重启生效。[未] 当前板出厂值，不能将兜底值当作每台板的原值。设置后立即读到的运行模式也不能替代冷启动复查。
- [核] `0x06B24F20 → 0x06A203D4 → int 0x06A5A6E0(const u8 *p)`，内部三字节顺序为 `attr,urc,cid`，范围 0…3、0…1、1…16。开有漫游检查，关会比对当前 CID。`0x06A59816(enable,cid)` 构造 8 B `[enable,cid-1,0,1,4,0,0,0]` 交给 `0x06A58FDE`，检查 PDP 与地址，在 `0x06A5931C/34` 分别调 `0x06589324(0/1)`，后续 `0x06A59728 → 0x06585504` 进入 lwIP 配置。查询走 `0x06A5ACA2 → 0x06602FDC/0x06A58934` 检查绑定与 PDP 标志，回复 `attr,cid,urc,status`。该状态不证明有 DHCP 租约或公网通路。
- [核] 查询分支 `0x06A20612` 调 `0x06A5ACA2`，`0x06A20624 / 0x06A20654` 分别格式化 `+QNETDEVCTL: %d,%d,%d,1` 或末列 0。返回 1 要求 `0x06A59E70()` 给出非零绑定 CID、`0x06602FDC(cid-1) != 0`、`0x06A58934(cid-1, local20) == 0` 且 `(local20[0] & 1) == 0`。末项见 `0x06A5AD0E` 左移 31 位后到 `0x06A5AD26` 的成功分支。任一项不满足，末列即为 0。原厂 `0x0738F2D4` 和 [UsbNet::get_status](../../crates/ec200a-hal/src/net/usbnet.rs) 均按 `(0,3)` 取值，保留原解析。
- [核] `1fbd56b` 实测 `USBNET worktype=3 status=0` 时，PC 通过 RNDIS 访问本机 `LISTEN LAN` 成功，来源 `192.168.43.100:55572`。本地 TCP、网卡枚举、共享绑定和公网转发要分别记录。[未] 本次具体哪项条件未满足。仅凭 0 不应触发 OPEN、改 NV 或重拨。
- [核] `8b0c1b6` 上 `192.168.43.100` 已经由 RNDIS 和 EC200A 访问 4G 公网。该次未报告同步的第四列值，不能将两轮结果拼成同一时刻的状态。
- **[核] 普通开关也可能改 NV。** `0x06A5A7C4/0x06A5A810` 都将 R0…R2 清零调 `0x06A59FBC(0,0,0)`。它将 `(attr << 8) | (cid << 1) | urc` 与 `0x06B546D2` 比较，不同则经 `0x06A59F4C` 更新并调用 `0x06A6228E("auto_activity_cid_urc",…,2)`。开成功后另更新运行值。属性 3 另走自动拨号。仅执行反向 `close` 无法保证恢复原有自动配置。

### 2.2 复合描述符与串口可用条件

[核] 启动入口 `0x067CFA46 → 0x069F6838` 从系统项 3 的 +0x54 取值。`0x069F6856…6876` 将 AT 配置 1/3/2 分别转成 `u8[0x06B21044]` 的 0x12/0x10/0x41。`0x067CFA84…0x067CFB1C` 再选 0x45/0x43/0x38。正常分支经 `0x067CFB44` 把默认选择复制到当前选择，`0x067CFB92` 更新描述符。其他启动条件可以改写当前选择。静态初值 0x12 仅是读取配置前的值。

[核] 另有主机识别路径。启动 `0x067CFA5E → 0x069F6DE6` 读 `usb_auto.type` 到 `0x06B21047`。`AT+QCFG="usbauto"` 在 `0x06A28266` 处理，查询分支 `0x06A282DC`。该字节为 1 时，`0x067D1BFC` 依据主机描述符请求序列，可能在 `0x067D1D70/1EB6` 改选 RNDIS/ECM。**因此运行模式和持久配置可能不同**，不能仅凭插线后的 `get_worktype` 推知原 NV。

[核] `0x067D52F4 mvUsbNetSwitchTo` 把内部类型 0 映到配置选择值 0x43，2 在 `u8[0x06B27A38]==0` 时选 0x45，非零时选 0x28，1 另选 0x39。`0x06764ED0` 比较后可经 `0x06764BB8` 重新枚举。按 `0x06763386 USB2MgrUpdateDescriptor` 向 `0x079AA710` 的写入顺序还原配置，再按 bLength 切分。0x43/0x45 是选择值。两分支的 VID/PID 都取 `0x06B21548/50/58/60` 四字节，镜像初值对应 `2C7C:6005`，实际值以主机为准。

| 字段或接口 | RNDIS 0x43 | ECM 0x45 |
|---|---|---|
| wTotalLength / bNumInterfaces | 245 B / 6 | 258 B / 6 |
| IF0 控制，class/subclass/protocol | E0/01/03，IN 87 | 02/06/00，IN 87 |
| IF1 数据 | IN 83，OUT 0C | alt 0 无端点，alt 1 为 IN 83，OUT 0C |
| IF2 厂商接口 | IN 82，OUT 0B | 同左 |
| IF3 厂商接口 | 通知 89，IN 86，OUT 0F | 同左 |
| IF4 厂商接口，ATP[0] | 通知 88，IN 81，OUT 0A | 同左 |
| IF 0x20 厂商接口，ATP[4] | 通知 8E，IN 84，OUT 0D | 同左 |

[核] RNDIS 偏移 75、ECM 偏移 88 开始的 170 B 完全相同。`0x067D5724…578E` 从 `0x06B32F4B` 分别减 5、10、15 取通知、TX、RX 表，初值分别为 `08 09 07 09 0E`、`01 02 03 06 04`、`0A 0B 0C 0F 0D`。ATP[0] 是 AT，ATP[4] 承载 UART port3。`0x067D5AD2/5B0A` 装 ATP[4] TX/RX，RX 到 `0x067D55D2`。因此两套主配置在描述符层**都完整保留 AT 和 port3 对应接口**。接口号 0x20、ATP 下标 4、UART 号 3 和 Windows COM 号是四种编号。

[核] 本轮 Windows 真机枚举 `2C7C:6005`，MI_00 是 RNDIS，MI_02 为 DIAG，MI_03 标为 Quectel USB AT Port 并能应答 AT 查询，MI_04 标为 Modem，MI_20 为 REPL 且实测有心跳与 PONG。端点对应关系和 Windows 驱动命名分列记录，不能按 ATP 下标直接选主机 AT 口。

[核] `0x067D5AA0` 另查 `0x06A2307A`，当 `u32[0x06B399C8] != 0` 就跳过 ATP[4] 初始化。`0x067CFA52 → 0x06A230B4` 从 `pax_sulog_flag` 读 4 B 到此处。`0x067CFB78` 还会在该值为 1 时调用其他初始化并改写描述符选择。不要改此系统项。`mvUsbATPOpen` 的 `0x06B32F50/54` 又分别控制 AT 和 REPL，门控关闭可导致写入返回成功但主机收不到。[未] 实机启动条件、驱动匹配和实际 COM 枚举仍须现场核对。即便 AT 能用也应独立验证 port3 收发。

**[核] 不要直接调用内部重枚举函数。** `0x0676344E…346A` 和 `0x067638CE` 处理 0x3A、0x1E、0x37、0x38、0x43、0x45。若 0x28 进入该分派且未在入口因相同配置提前返回，默认分支 `0x06763564 → 0x067639D0 → 0x067641D0 → 0x0676475C` 会调用 `0x0680958C`，对应 `usb_descriptor.c:8497`。后段字符串描述符曾比较 0x28，不能视为完整配置受支持。[未] 当前板是否可能选中这一分支。

[核] `misc.USB` 与 `USBNET` 分离。#308 `0x06ADA970 → 0x069F5A0E int ql_usb_get_connect_state(void)` 取锁读状态。#309 `0x06ADA974 → 0x069F5A42 int ql_usbdect_register_cb(void (*cb)(int state))` 仅接收非空且未占用的单槽，成功 0，失败 −1。#310 `0x06ADA978 → 0x069F5A56 int ql_usbdect_unregister_cb(void)` 清槽返回 0。`0x067CEDDA` 登记 `UsbCConn`，`0x067CF6B8` 处理接入和拔出，在 `0x067CF72A/0x067CF778 → 0x069F64D0` 更新状态，解锁后直接调用 `cb(1/0)`。未见另起用户线程。仅记录连接变化，不能用作网卡在线、AT 或 port3 可用的判断。

### 2.3 原生转发、NAT 与规则边界

| 证据 | 对验收的含义 |
|---|---|
| [核] `0x0658F36C` 的 usbpath，`0x0658932E` 读、`0x06589324` 写 `0x06B34498` 的低位值。镜像初值 1。`0x066029F0` 配置 netif，`0x06629996` 检查 USB 相关 netif +0xD4 标志 | 开关路径直接操作 usbpath。初值不等于转发已成功。 |
| [核] `AT+QCFG="nat"` 经 `0x06A2B5B2` 分派。查询 `0x069F5516(u8 *out)` 对 `0x06B52068` 的 0/1 返回字段 1/0。写 `0x069F58FE(u8 value)` 比较另一处 `0x06B37E68`，变化时保存 `dongle_mifi.type`。启动 `0x06760624 → 0x069F619C` 读取，值 1 分支记录 dongle mode。`0x066283E4/0x066268F0` 置清 netif +0xD4 的 0x4000。DHCP 服务入口 `0x06635CEE` | [未] 无依据照搬其他机型的 `setNat`、指定固定 NAT 值或假定某个 LAN 网段。先看 PC 租约、路由、DNS 与实际源地址。不要重复创建服务。 |
| [核] `0x0658E2E0 → 0x066444B0` 设置模式，`0x0664447A` 把 32 B 链节点转换成 16×28 B 表。普通 USB IPv4 输入在 p5 源 `0x06B0C4D4` 调 `0x066443FE`，IP 层在 `0x06B0EBB8` 条件调用 `0x06644314` | 无可靠的 gate 控制与完整恢复序列，不采用原生透明过滤。详见 [防火墙规则、NAT 和统计](../net/net_firewall_abi.md)。仅开放 `FW DUMP` 和 `NETSTAT`。 |

[推] 使用现有 PC 和自有测试服务，限制流量到 USB 网卡，排除 Wi-Fi、代理及其他默认路由。分别记录 DHCP、网关、DNS、TCP/UDP 新连接、模组两侧计数和服务端观测。现有共享链路保持原状。PC 侧过滤不能算 OSLO 命中，USB 通过也不能证明 RMII 的 DMA、固定租约或过滤路径。

## 3. SMS

### 3.1 导出 ABI 全表

[核] 以下 21 项按导出顺序排列。无特别说明时返回 `int`，0 成功、1 失败。`char *` 输出均由调用者准备，**没有容量参数的接口不能直接接任意长度的 Rust slice**。原型中 `Store`、`Decoded`、`Text` 和 `SmsCb` 为本节局部记号。错误码、字段含义在能观察到的分支内成立。

| # | 偶地址 | C 调用形式 | 实现要点 |
|---|---|---|---|
| 215 | `0x06AB7AE8` | `int ql_set_sms_msg_mode(u32 mode)` | CMGF，0 PDU、1 文本 |
| 216 | `0x06AB7BB2` | `int ql_set_sms_code_mode(const char *cs)` | CSCS，`%s` 直接拼接，64 B 命令缓冲 |
| 217 | `0x06AB7C8C` | `int ql_sms_send_text_msg(const char *number,const char *body,const char *cs)` | CMGF=1，查/切 CSCS，UCS2 路径设置 CSMP 的 DCS=8，转换正文，CMGS 交 `0x06AB1990`，超时参数 5。局部栈 0x638 B，另有保存寄存器及下层栈 |
| 218 | `0x06AB82C2` | `int ql_sms_send_pdu_msg(const char *number,const char *body,u32 encoding)` | 0 GSM、1 UCS2。内部编码分段，读取 SMSC，构造 CMGS，逐段发送，超时参数 60。正文需非空 |
| 219 | `0x06AB86AA` | `int ql_sms_delete_msg(int index)` | `CMGD=index`，原值传入 |
| 220 | `0x06AB8214` | `int ql_get_sms_center_address(char *out)` | CSCA? 字段 0，内部字段缓冲 256 B，清 `strlen+2`，缺前导 + 时补齐。外层建议至少 258 B 并预清 |
| 221 | `0x06AB8750` | `int ql_set_sms_center_address(const char *addr)` | 读 CSCS，可能切为 GSM 后发 CSCA。存在提前返回，不能依赖恢复原字符集 |
| 222 | `0x06AB88B8` | `int ql_set_sms_save_location(const char *rd,const char *wr,const char *rx)` | CPMS 三个带引号的存储名，分别用于读删、写发、接收 |
| 223 | `0x06AB8E02` | `int ql_set_sms_recive_dealmode(u32 mode)` | 导出拼写如此，仅一个 CNMI 参数，0…3 |
| 224 | `0x06AB8F0E` | `int ql_search_sms_text_message(int index,Text *out)` | #225 → #230，拷两个串和 body_len。未见先按 #225 的返回值退出 |
| 225 | `0x06AB8E5C` | `int ql_search_sms_pdu_message(int index,char *out)` | 先 CMGF=0，再 CMGR，512 B 响应取 (1,0)，按 strlen 复制。建议至少 513 B，预清并复核长度 |
| 226 | `0x06AB99EE` | `int ql_sms_add_event_handler(SmsCb cb,void *ctx)` | 写单槽并返回 0，详见下表 |
| 227 | `0x06AB8F8E` | `int ql_get_sms_index(u32 unused,u32 *out)` | R0 未用，R1 必需。CPMS? 第 7 列转数值，即第三组已用数，不能用作最新索引 |
| 228 | `0x06AB901A` | `int ql_sms_send_pdu(const char *pdu)` | 对同一指针取 strlen 作 CMGS 参数和数据长度，再调 `0x06AB1990`。未扣 SMSC、未除二，标准十六进制 TPDU 长度语义 [未]，先不开放 |
| 229 | `0x06AB8870` | `int ql_set_sms_center_address_ex(const char *suffix,const char *prefix)` | `AT+CSCA=%s%s` 依次使用 R1、R0。实参语义仅证明拼接顺序 |
| 230 | `0x06AB6AE8` | `int ql_pdu_decode(Decoded *out,const char *hex,u32 n)` | 调用方 R2 放 strlen，入口清 0x164 B。0 成功，见 −1 和子解码返回值。未见以 n 作全程边界保护 |
| 231 | `0x06AB86F0` | `int ql_sms_delete_msg_ex(int index,u32 flag)` | CMGD 两参，OSLO 收 0…4，Python 只放行 0、4。4 是批量删除，不作普通 API |
| 232 | `0x06AB7B32` | `int ql_get_sms_msg_mode(u32 *out)` | CMGF? 单个 32 位结果 |
| 233 | `0x06AB7C04` | `int ql_get_sms_code_mode(char *out)` | CSCS? 32 B 临时串，拷 strlen，外层至少 33 B 并预清 |
| 234 | `0x06AB8906` | `int ql_get_sms_save_location_and_nums(Store *rd,Store *wr,Store *rx)` | CPMS? 一次填 3 个独立对象。只认 ME 和 SM，解析可能中途失败 |
| 235 | `0x06AB9082` | `int ql_sms_get_msg_status(void)` | 读 `u8[0x06B34AFB]`，0/2/3 原值返回，其余返回 1。0 对应 SMS 初始化就绪。其余细分 [未]，不表示投递结果 |

### 3.2 发送路径、布局与读删边界

- [核] `sms.sendTextMsg 0x07364BC8 → 0x07391164` 和 `sendPduMsg 0x07364AAC → 0x07391180 → 0x07391164` 最终都经 `0x07394FD0` 调 **#218**。适配层 12 B 临时对象在 +0 放 u8 编码、+4 和 +8 放号码与正文指针。R0…R2 重排为号码、正文、编码，Python 的 SIM 参数未下传。#217 第三参是字符串，#218 是整数，#228 只取一个指针，三者不能混用。
- [核] 原 APP 校验号码 1…20 B，正文非空，GSM ≤960 B、UCS2 ≤420 B，与官网 EC200A 限制一致。#218 的 GSM 检查用 strlen，UCS2 调 `0x06AB9E42` 按多字节前缀计数。保留 APP 较严的字节上限，限制号码为数字和可选的首个 +，拒绝嵌入 NUL 与命令分隔符。`0x06AB79D0` 做编码，`0x06AB81D6` 计算分段的 PDU 长度，`0x06AB8470` 发送，后续释放内部对象。`0x06AB8684` 有切回 CMGF=1 的分支并会覆盖返回寄存器，不能把 0 当作每段送达回执。原固件有正文/PDU 日志，应只用测试数据。
- [核] `Store` 每个 12 B，对齐 4。+0 u8 存储号 1=ME、3=SM，+1…3 留空，+4 u32 已用数、+8 u32 容量。`0x06AB8978` 比对 `ME`，`0x06AB8990` 比对 `SM`，第 0/3/6 列分别决定三组存储。官网要求三项保持一致。`sms.getMsgNums → 0x073913C8` 给 #227 传 0 和输出地址。若短信有空洞，数量不能用于枚举有效索引。
- [核] `Decoded` 为 356 B，对齐 4。+0x00 号码区 32 B，+0x20 正文区至 +0x137 共 280 B，+0x138 时间串区 32 B，格式 `20YY-MM-DD hh:mm:ss`，+0x158 u32 正文长度，+0x15C…15F 未定，+0x160 u8 为 `(DCS >> 2) & 3`，0 为 7 bit，1 为 8 bit 分支，2 为 UCS2 转换，余下保留。8 bit 分支按剩余字符串长度拷贝，不保证等价于原始二进制。`0x073910B8` 用 0x164 B 临时对象再向上复制前 0x15C B 有效字段。不能用 Python 层的 348 B 代替底层对象。
- [核] `Text` 可见写入范围至少 0x140 B，+0 和 +0x20 是内嵌字符串，+0x13C 为 u32 长度。区间按访问恢复，不能推断所有长度均经过检查。`sms.searchTextMsg → 0x073912A0` 实际用 #225 再 #230，APP 另用 +0x20 指针、+0x24 长度承接，和 #224 的内嵌数组布局不兼容。`sms.searchPduMsg → 0x0739132C` 也先调 #225。`getPduLength → 0x0739138C` 是 APP 辅助计算。
- [核] [net::sms](../../crates/ec200a-hal/src/net/sms.rs) 通过 #225 读当前 CPMS 的指定索引，可能置已读。以预清的 513 B 缓冲接收，严格解析偶数位十六进制。[有界 Rust 解码](../../crates/ec200a-hal/src/net/sms/pdu.rs) 支持 SMS-DELIVER、SMS-SUBMIT、GSM-7 默认和扩展表、UCS2 大端及 UDH 填充位。逐段显示，未重组长短信。无法解码的 DCS、二进制、国家语言表或异常 TPDU 回显原始 PDU。`SMS READ <index> PDU` 可强制看原始内容。未调用 #224 或 #230。
- [核] `SMS SEND <number> <text>` 只发单段。号码至多 20 B，允许首位 +，其余仅数字。可打印 ASCII 除反引号外走 #218 编码 0，GSM-7 扩展字符按两单位计，最多 160 单位。其余 BMP 文本走编码 1，UTF-8 输入最多 70 字符，不允许控制字符、非 BMP 或空正文。发送前通过 #232 取 CMGF，原为 1 时先用 #215 切 0，避免 #218 的内部恢复分支掩盖发送错误。读、发结束后原为 1 时均尝试恢复，失败也不重发。查询和读发复用与 USBNET 相同的 AT 事务门，未切换 CPMS 或修改 IMS。`submitted` 仅表示提交返回成功。

### 3.3 回调与 LTE-only

[核] `SmsCb` 按 `void (*)(u32 event,const void *payload,u32 len,void *ctx)` 调用。#226 将 cb、ctx 写入 `0x06BDF3F8/0x06BDF3F4`。`0x06AB9328` 建 20 B 信封，依次为 task、event、payload、len、ctx 五个 32 位槽。`0x06AB96EE → 0x06A8574A` 创建 `sms_cb_task`，栈 0x1000、优先级 90。`0x06AB90A2` 的 `0x06AB930E BLX` 在任务内调用，返回后立即释放载荷、信封并自删。回调只借用数据，没有同步注销或排空保证。

| 事件，十六进制 | [核] 载荷 | 消费约束 |
|---|---|---|
| `0x1003` | 4 B，+0 u8 type、+1 u8 storage、+2 u16 index。`0x06AB9528` 把原索引减 1。APP 映射 1 ME、2 MT、3 SM | 事件保存原值和存储，读删时拒绝 0xFFFF。MT 不能直接作为 #234 已支持的存储 |
| `0x1005` | VoLTE 索引通知，6 B，+0 存储字符串区 4 B，+4 u16 index。`0x06AB93BA` 只取两字符转数值，未见减 1 | 保留事件来源，实测 0/1 起点及三位索引。禁止一律再减 1 |
| `0x1001 / 0x1004` | 普通和 VoLTE 消息数据，len 取 strlen | 按长度有界拷贝，不当作固定索引结构 |
| `0x1002` | 43 B，首两字节原样，+2 u8 长度，+3 为 40 B 区域 | 前两字节语义 [未]，校验长度 ≤40 |
| `0x1006` | 分流到 `0x06BDF3FC` 另一槽 | 不按上述短信回调解释 |

[核] `8b0c1b6` 真机 `SMS` 就绪，`CPMS ME 5/180`。`SMS WATCH` 实时收到两条 `0x00001003 type=0 storage=1`，原始索引为 5、6。GSM-7 与中文 UCS2 各提交成功，期间心跳连续，尚无收件端送达回执。

[核] 用户真机复测按通知中的原始索引读取，`SMS READ 5` 解码得到 `hello world`，`SMS READ 6` 解码得到 `你好`。结合 `0x06AB9528` 已执行的减一，本板普通 ME 通知按零基保留，读取时直接使用该索引。[未] `0x1005`、SM 或存在空洞的存储仍需分别核验。

[核] 官网旧回调示例中的十进制 4097/4099/4100/4101 对应上面的 0x1001/1003/1004/1005，新接口的 `(simId,index,storage)` 是二次封装。`sms.setCallback 0x0736451C → 0x0739113C` 安装 `0x07391000`，只转 0x1003、0x1005，`0x07364D80` 投递 Python 事件 13，适配时索引缩成 u8。读、删的 `0x073912A0/132C/1188/11A0` 直接传索引。Rust 保留 u16，先按事件存储匹配 #234，读回号码、时间与自发测试标识后才允许单条删。不能用回调里的一项数值自动删除。

[核] `sms.getMsgStatus 0x073644EC → 0x073913E8` 把 #235 的零值转为 Python 1，非零转为 0。`0x06A148DE` 在状态字节为零时给 `+QINISTAT` 置位 0x02，`0x06A15A28` 同条件进入 `SMS DONE` 分支。可作本地初始化检查，不能作为运营商送达证明。

[核] `AT+QCFG="ims"` 的分派项 `0x06B39BC8 → 0x06A2D40A` 存在。查询分支 `0x06A2D484` 在内部通道 29 先查 `CIREG?`，再查 `*IMSRCFG=switch`。`0x06A429A0` 用 `0x06CE5B4C` 的配置字节作第一返回项，只有收到含 `on` 的响应时才采用 `0x06CE5B45` 缓存的 CIREG 判定值作为第二项，否则第二项为 0。写分支 `0x06A2D4FC…D53E` 的 0/1 均请求 on，2 请求 off，不能按布尔值猜。#204 `0x06ABA73C ql_csd_modem_ims_config` 另检查 CSD 状态，不能把它当短信初始化的前置调用。

[核] 镜像确有 VoLTE 到达分支。官网语音短信 FAQ 对国内 LTE-only CAT1 的说明是移动、联通卡通常无需另开 VoLTE，电信卡需要开通，物联网卡取决于供应商。[未] 本机 IMS 默认配置、网络是否走 IMS 或其他承载。未发现上述高层发送路径先强制打开 IMS 的证据。先观察注册和只收，再用已开通业务的测试卡做双向收发，不能从存在回调推断默认可用，也不应自动改 IMS 设置。

## 4. 蜂窝查询、校时与事件

### 4.1 运营商和基站

[核] 下表两个查询原型均为 1 个调用者提供的输出指针，0 成功、1 失败。`0x06601528` 在 `u8[0x06B378D5]` 为零时返回 1，两处查询再取反，实际选择值 s 为该字节非零时 1、否则 0。原 APP 上层的 SIM 参数不能直接加到下列 C 原型中。

| 导出与入口 | 输出与触发条件 |
|---|---|
| #184 `0x06AB1F40 int ql_nw_get_operator_name(Operator *out)` | `0x06F112C0 + 74*s`，四段全空时失败。74 B 内 +0 长名 char[33]、+33 短名 char[33]、+66 MCC char[4]、+70 MNC char[4]。`net.operatorName 0x07363718` 先经 `0x073909D8` 查数据注册状态为 1 或 5，再经 `0x0739095C` 复制，`0x073637B0…37FA` 按官网顺序组元组。按各字段长度截取，保留前导零和未解码字节 |
| #189 `0x06AB217E int ql_nw_get_cell_info(Cells *out)` | 输出 1024 B，4 字节对齐。先清输出、`0x06F11374` 双份 2048 B 缓存和 `0x06BDF27C` 完成标志，发 `AT+QCELL?`，超时参数 10。`0x06AB22C4` 最多十次等待，每次传 200 给 `0x06838FF4`，就绪后再等一次，拷 `0x06F11374 + 1024*s`。全局标志及缓存共享，同一时刻只允许一个查询 |

[核] #184 读取的是缓存。`0x06AB2352` 创建的 `get_operator_name_task` 在 `0x06AB22FC` 依次请求 COPS 长名、短名、数字格式以及 QNWINFO。注册成功后短时间仍可能为空，建议由任务延时重查。

**[核] Cells 的物理布局**　写端 `0x06AB2FCA…34A0`，读端 `0x07390640…07AE`。下表均用相对 Cells 起点的十六进制偏移。每段头两个 u32 是存在标志和数量，每段刚好容纳 10 条。接收时检查数量 0…10 再遍历。APP 另做每段最多 7 条的 752 B 视图，不能拿它给 #189 写入。

| 网络 | 标志 / 数量 / 首条 | 步长 | 单条内原始顺序，偏移从 0 开始 |
|---|---|---|---|
| GSM | `000 / 004 / 008` | 0x20 | +00 flag、+04 cid、+08 mcc、+0C mnc、+10 lac、+14 arfcn、+18 bsic 低字节、+1C rssi |
| UMTS | `148 / 14C / 150` | 0x24 | +00 flag、+04 cid、+08 licd、+0C mcc、+10 mnc、+14 lac、+18 uarfcn、+1C psc、+20 rssi |
| LTE | `2B8 / 2BC / 2C0` | 0x20 | +00 flag、+04 ECI、+08 mcc、+0C mnc、+10 TAC、+14 PCI、+18 EARFCN、+1C 强度 i32 |

- [核] 字段按 32 位槽读取，物理量名称结合官网元组、寄存器重排及 `getCi/getLac/getMcc/getMnc` 的访问恢复。GSM/UMTS 字段是兼容布局，[未] 本机可用制式不能据此扩展。`0x06AB31D0…325E` 写 LTE 服务小区，`0x06AB3268…33DA` 写邻区。服务项 flag 为 0，按 flag 找服务项，不以第一项或非零 CID 代替。官网定义 1 邻区、2 同频、3 异频。ECI 低 28 位有效时按 `ECI >> 8` 和 `ECI & 255` 展示基站号与小区号，PCI 单列。
- [核] `getCellInfo 0x07362FA0` 经 `0x07390738` 将原始 8 字重排成 9 字，在 `0x07363104…3168` 输出 `flag,cid,mcc,mnc,pci,tac,earfcn,rssi,rsrq`。强度写入有 `raw - 140`。`0x07390796…07A8` 按 `trunc((strength + 140) / 2) - 40` 生成最后一项。**这一列是派生值**，不能据此声称测到了 RSRQ。官网也注明 EC200A 对应位无独立意义，rssi 位可由 RSRP 代替。实际信号仍用 [已有信号查询](../net/cellular_abi.md)。
- [核] `getCellInfos 0x073631A8` 另经格式化和解析转换 MCC/MNC。官网 EC200A 示例中整数 1120 显示为 `0x460`，运营商号为 460。保留原始值，结合 #184 的字符串核对进制和前导零。`#192/#193 0x06AB3712/3716` 直接返回 0，不能用作查询替代。

### 4.2 NITZ 到 RTC

**[核] 原厂 APP 替换后，OSLO 中仍存在独立自动校时链。** 当前 `examples/net_demo` 没有显式调用 NITZ 开关或以网络时间写 RTC。是否校准取决于下发事件、保存的开关、有效字段和 OSLO 配置。下图中“同步”和“缓存”是两条可分别成立的结果。

[核] `1fbd56b` 真机的 `NITZ` 样本为 UTC 10:34:34、时区 +8，RTC 为 18:35:44。折算后两读数差 70 秒，网络缓存和 RTC 采样不保证同时，不能据此认定 RTC 漂移。同期 `CELL` 报 CHINA MOBILE LTE，EARFCN 40936、strength −112，`PWR` 报 VBAT 3862 mV、power_on 2。

```text
OSLO 0x06596302   event 0x33
  └─ 0x06596306   QPY_NITZ_SET，#444 查看，#445 读 1 B，缺失或读失败取 1
      ├─ 非零 0x065963A0 → 0x065958BA processNitzInfoInd
      │    ├─ 0x06595CB0 → 0x065D0538 → NITZ_TIME / totalSecond
      │    ├─ ctzu_mode 为 "1" 或 "3" 时另调 0x065D072C(0)
      │    └─ 0x06595D12 → 0x065D06C4 → 0x06AB67DC saveLocalTimeToRtc
      │                                      → 0x06AB673E → 0x065D0A70
      ├─ 零   0x065963A6   Skip NITZ sync
      └─ 两支 0x065963B2 → 0x06AB23C4(handle,params,7) → 缓存，条件满足时通知事件 8
```

- [核] `0x06595A36` 在月或日为零、时区指示为 −1 时提前返回。`0x065D0538` 还检查日期、时分秒范围。`0x06595CCA` 在取不到 `ctzu_mode` 字符串时返回。`0x06595CFA` 后的 RTC 调用在字符串比较分支汇合处，不能把 1/3 误当成所有 RTC 写入的唯一条件。`utime.nitzSwitch 0x073660F0` 的设置、读取辅助分别为 `0x0738EC60/ECB0`。开关有持久性，不在启动时强制重置。
- [核] `net.nitzTime 0x07363820` 对应 #183 `0x06AB1F06 int ql_nw_get_nitz_time_info(Nitz *out)`。清 40 B，发送 `AT*CTZR?`，参数 5，成功复制 `0x06F11298`，失败返回 1。`0x06AB2AC4…0x06AB2B4C` 写入 +0 char[32]，格式 `YY/MM/DD hh:mm:ss zone dst`，+32 为 32 位时间值，+36 写 0，+37…39 留作保留。官网第三项是闰秒，0 表示不可用。时区四分之一小时数先除四向零截断，负值分支再取反。不能靠此字符串恢复负时区、半小时时区或完整 UTC 语义。
- [推] 上电采一次 RTC、NITZ、开关和单调 tick，注册后及收到事件 8 时复采，离线后再读一次 RTC。对照 PC 的 UTC、当地时区及经过秒数，记录跳变、陈旧和无下发三种结果。校时成功的判据是有效日期且绝对时间误差落在验收窗口内。仅有 #183 返回 0、回调到达或网络连通都不够。TLS 证书有效期检查前要单独验证可信时间。[未] 当前板 NV 原值、其他时区行为和掉电保持情况。

### 4.3 CFUN、SIM 检测和注册接口

| # / 偶地址 | C 调用形式 | [核] 行为和边界 |
|---|---|---|
| 141 `0x06AC9F80` | `int ql_dev_get_modem_fun(u32 *out)` | `AT+CFUN?`，返回 12 B 缓冲，取冒号后整数，0 成功、1 失败 |
| 143 `0x06AC9FE0` | `int ql_dev_set_modem_fun(u32 fun,u32 rst)` | `AT+CFUN=%d,%d`，超时参数 120，0/1。`net.setModemFun 0x07362BD0 → 0x0738F584`，rst 缺省 0，非零归一为 1。官网 0 最小功能并断 SIM 电，1 全功能，4 关射频保留 SIM。试飞行模式只用 rst=0 并预备本地定时恢复 |
| 159 `0x06A56100` | `int ql_sim_set_simdet(u32 enable,u32 present_level)` | 两参各 0/1，发 `AT+QSIMDET=%d,%d`，返回 0/1。官网 EC200A 部分型号立即生效并掉电保存。先确认板上检测脚和在位极性 |
| 160 `0x06A56150` | `int ql_sim_get_simdet(u32 *enable,u32 *present_level)` | `AT+QSIMDET?`，响应 20 B，`0x06A561C0/61F0` 分别写整字，两处均必须可写。失败可能只写第一项 |
| 161 `0x06A56BB8` | `int ql_sim_add_event_handler(void (*cb)(u32 flag,void *ctx),void *ctx)` | 写 `0x06B3C664/660`，返回 0。这一层无 SIM 编号参数 |
| 190 `0x06AB352C` | `int ql_nw_add_event_handler(void (*cb)(u32 event,const void *data,u32 len,void *ctx),void *ctx)` | 写 `0x06BDF280/288`，返回 0。另一个带第 5 参数的回调槽不属于本导出 |
| 127 `0x06AB5874` | `int ql_wan_start(void (*cb)(u32 cid,int status))` | 只写 `0x06BDF390`，返回 0。没有 ctx，也不在此处拨号 |
| 129 `0x06AB6008` | `int ql_set_data_call_asyn_mode(u32 mode,void (*cb)(u32 cid,int status))` | R0 低字节存 `0x06BDF38C`，R1 存 `0x06BDF394`，返回 0。它同时改变同步等待行为，不能为了订阅事件而随意切换 |

### 4.4 三类回调的调度和所有权

**SIM 插拔**　[核] `0x06769552`、`0x06A155EA/561A` 是 `0x06A56C00` 的调用点。状态 1 插入、2 移除，构造 12 B `[task,flag,ctx]`。`0x06A56CA8` 建名为 `usr_sms_task` 的任务，实际是 SIM 路径，栈 0x800、优先级 90。`0x06A56B96` 在 `0x06A56BA6` 调 `cb(flag,ctx)` 后释放信封并自删。回调不代表卡已经 READY。仅在卡座确有 DET、热插拔电气条件合适时验收，否则只读 #160。

[核] 本轮在原有固件上重插卡后，`AT+QSIMDET?` 和 `AT+QSIMSTAT?` 都返回 `0,0`，检测未启用。`AT+CPIN?` 多次返回 `+CME ERROR: 10`，模块报告未检测到卡。四类回调仍注册，SIM 事件计数 0，出现 CID 1 下线通知。仅注册无法打开检测。详见 [RNDIS 现场](../net/net_firewall_abi.md#6-当前-rndis-实机验收单)。[核] 用户确认 `45d26b9` 冷启动后 SIM 恢复在线。[未] 板上 DET 是否接出和卡座接触情况。

**网络注册**　[核] `0x06AB23C4` 更新缓存并在 `0x06AB3502` 释放其互斥量，`0x06AB350C` 起建 `usr_cb_task`，栈仅 0x400、优先级 90。24 B 信封 +0 task、+4 event、+8 data、+12 len、+16 ctx，+20 u8 SIM 字段只由另一回调槽作为第 5 参使用。`0x06AB239A/239C` 取四参并调用 #190 的 cb，`0x06AB23AC` 起释放 data 和信封。缓存比较、来源和分支会抑制重复通知。

| 对外事件 | 长度与字段 |
|---|---|
| 1 语音注册 / 2 数据注册 | [核] 24 B，`0x06AB29AC` 和 `0x06AB25CE/2826`。+0 u8 state、+4 u32 LAC、+8 u32 CID、+12 u8 RAT，+16、+20 为 32 位槽。[推] 对应拒绝原因、PSC，部分路径不填。不要直接套用 48 B 的 #185 合并查询对象 |
| 4 信号变化 | [核] `0x06AB2D6C`，36 B，对应已有信号布局 |
| 8 NITZ 变化 | [核] `0x06AB2B7A`，40 B，同 #183。与内部事件号 7 区分 |

[核] `net.setCallback 0x07362ABC → 0x0739059C` 注册 `0x07390520`，仅处理事件 2，并比较 state 去重。Python 层看到的是筛选后的数据注册变化，PDP 已掉线时注册可能保持不变。

**PDP 掉线**　[核] `dial.setCallback 0x07360544 → 0x0738FF58 → 0x07392CB4` 将 `0x0738FF10` 安装到 #127，接收 profile、status，再改排成 `profile,0,status` 给 APP。原生 `0x06AB3C30` 按 `(cid-1)*0x1B4` 查状态，释放 `0x06BDF398` 互斥量，满足条件先放行同步等待者，`0x06AB3C7E/3C8C` 优先选 #129 的非空槽，再选 #127，尾调用 `cb(cid,status)`。典型 1 上线、0 离线或失败。`0x06AB41BA` 直传查询结果，保留未知值，需要权威状态时由普通任务另查 #126。#123、#124 的 CID 校验为 1…8。

- [核] `0x06AB5A10…5A24` 首次初始化经 `0x06A601EC` 注册事件 2 的 `ql_pdp_act_cb 0x06AB3DEC` 和事件 3 的 `ql_datacall_cb 0x06AB40E8`。`psInd 0x06617AEA`、`urcActInd 0x065C33E4` 及 `quec_pdp_deactive_proc 0x06A8A3B6/3BE` 等经 `0x06A602E2` 同步分发。分发前 `0x06A601B0` 取 `0x06B54724` 的互斥量，`0x06ABAF8C → 0x06ABAFB4 BLX` 逐个回调，返回才 `0x06A601BC` 解锁。**进入用户回调时可能仍持有外层事件锁**。
- [核] `datacall_connect_task 0x06AB4EF8` 还会经 `0x06AB524E → 0x06AB496E` 在 `0x06AB4EAE/4ED2` 通知成功或失败，另有 `0x06AB5288` 失败路径。`datacall_disconnect_task 0x06AB53EE → 0x06AB52C4 → 0x06AB5384` 发离线通知，此时 +0x1AC 的每 CID 锁尚可能持有。没有统一的 APP 回调线程。[未] 所有 PS 来源的实时任务 ID、优先级和并发顺序。
- [核] [net::events](../../crates/ec200a-hal/src/net/events.rs) 的 `Events::register()` 每次启动只允许一个所有者。在首次驻网前挂 #127、#190、#161、#226，不接管 #129。四个 C 回调只校验事件与长度，向静态 32 槽 FIFO 复制定长值并计数，退出临界区后调用 `WakerSlot::wake()`。普通任务走 `try_recv_event()`，启用 embassy 后可 `next_event().await`。先检查，注册 Waker 后再查，完成或取消均清槽。OSLO 指针不会存到队列，溢出丢最旧项并累计 `dropped`。
- [核] `EVENTS` 显示注册成功数、各自返回码、四类计数和最近 12 条记录，最新在前。NW 仅记录 1、2 的 state、LAC、CID、RAT，未读取未定字段。`SMS WATCH` 启用实时通知，`SMS WATCH OFF` 停止打印，均不切换 OSLO 回调。普通事件保存 type、storage 与原 u16，VoLTE 保存完整 4 B 存储名和原 u16，事件号原样输出。包括 `0xFFFF` 在内的异常索引只记录，读删接口拒绝 `0xFFFF`。收件任务不读、不发、不删。
- [核] `8b0c1b6` 真机四类注册 `rc=0,0,0,0 dropped=0`，收到 `PDP cid=1 status=1`、LTE `rat=7` 注册和 §3.3 的两条普通短信事件。[未] SIM 回调注册成功暂不能证明插拔通知。

### 4.5 modem 查询与产品 ID

[核] 以下四个接口都是 `int fn(char *out,u32 cap)`。原 APP 通过 `0x0738F500/514/53C/550` 调用，上层均先清 64 B。拷贝长度不含末尾 NUL，调用者应预清并为终止符留空间。官网列出的 `getDevMAC` 不在本机的方法表。

| Python 方法 | 导出 | 具体行为 |
|---|---|---|
| `getDevSN` | #137 `0x06AC9F34 ql_dev_get_sn` | 32 B 临时区交 `0x069FFDB4`。读失败或容量不大于串长返回 1，成功 0。日志脱敏 |
| `getDevModel` | #136 `0x06AC9F0C ql_dev_get_model` | `EC200A`，容量不大于串长返回 1 |
| `getDevFwVersion` | #135 `0x06AC9EEA ql_dev_get_firmware_version` | `0x06B39A00` 为 `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905`，容量不足返回 1，可作为实机版本核对 |
| `getDevProductId` | #142 `0x06AC9FC0 ql_dev_get_product_id` | 复制 `Quectel`，最多 cap 字节，即使截断也返回 0。不能据此辨别 SKU |

## 5. Power、PowerKey 与内部定时器

### 5.1 电源状态和动作

| Python → APP 辅助 | OSLO ABI | [核] 实现 |
|---|---|---|
| `powerOnReason 0x0735E148 → 0x0738E818` | #93 `0x06AB64EC int ql_get_powerup_reason(void)` | 读 `0x06B215C8…CB` 四个状态字节，按优先级归一成 0…6 |
| `powerDownReason 0x0735E13A → 0x0738E820` | #94 `0x06AB655E int ql_get_powerdown_reason(void)` | 读 `0x06B215C9/CA`，返回 0…6 |
| `getVbatt 0x0735E12C → 0x0738E828` | #95 `0x06AB659C u32 ql_get_battery_vol(void)` | `0x0683EDB0(0x68)` 采样，取 `((raw * 6450) >> 12) & 0xFFFF`，单位 mV，R0 零扩展。比较 3700 后两支算术等价，不能当作最低电压钳位或电量百分比 |
| `powerDown 0x0735E158 → 0x0738E808` | #91 `0x06AB6450 void ql_power_down(u32 mode)` | 先通知事件 14。0 直达 `0x0683FE14`，非零时有条件先做 CFUN0，再 `0x06A8644E(1)`，末尾转同一关机入口。APP 只收 0/1，缺省 1 |
| `powerRestart 0x0735E17C → 0x0738E7F8` | #92 `0x06AB64A2 void ql_power_reset(void)` | 通知事件 15，有条件做 CFUN0，经 `0x06666580`、`0x06A8644E(1)` 到 `0x0683FD6A`。虽然 Python 包装层可解析 mode，OSLO 入口没有消费入参，现有 sys 声明也无参 |

[核] 以下按代码检查顺序列出判因，A、B、C、D 依次为 `0x06B215C8…CB`，bit 从 0 开始。含义按官网 Power 表对照。[未] 同时出现多个供电事件时的实际物理原因不能从归一值唯一反推。

| 查询 | 命中顺序与返回码 |
|---|---|
| 开机 | A.bit1 优先，通常 1 PWRKEY，仅 B=C=0 且 D.bit7 时为 2 RESET。否则 A.bit6 通常 6 VBUS，仅 B=4、C=0 且 A.bit5 时为 2。再检查 A.bit5 且 C=0、B 为 0 或 4 时为 2。剩余按 A.bit3 → 3 VBAT、bit4 → 4 RTC、bit5 → 5 WDT/异常、其余 0 未知。官网的 7/8/9 在此函数中没有返回分支 |
| 上次关机 | B.bit2 且 C=0 → 1 正常。其后依次 B.bit0 → 4 过温、bit1 → 3 欠压、bit4 → 5 WDT、bit6 → 2 过压、bit7 → 6 VRTC 低，其余 0 未知 |

[推] 关机和复位按不保证返回处理。先停止新事务、保存完成标志、等待文件关闭和串口发送，再在普通任务执行。软关机不能依赖关机后的软件定时器唤醒。无人值守、没有物理重新上电办法的板只测试原因和 VBAT。

### 5.2 PowerKey 的参数和执行环境

| # / 地址 | 原型 | 证据 |
|---|---|---|
| 98 `0x06AB623E` | `u32 ql_get_pwrkey_status(void)` | [核] 尾跳 `0x067E1840`，零扩展读取 `u8[0x06B33FA8]`，1 按下、0 松开 |
| 99 `0x06AB6230` | `void ql_pwrkey_register_irq(void (*cb)(void))` | [核] 只存回调地址到 `0x06BDF3A8`，无 ctx、无成功码。返回的 R0 仍可能是函数指针 |
| 100 `0x06AB6236` | `void ql_pwrkey_unregister_irq(void)` | [核] 清同一个全局槽，未等待已进入的处理返回 |

[核] `misc.PowerKey.powerKeyEventRegister 0x0735E1A0 → 0x0738E834` 安装 `0x0738E7DC`。该适配器**自己调用 #98** 再把状态传给上层。底层 `0x067E1AA8/1AF4/1B1A` 是 `BLX R0`，未传 Python 式 status。`0x0676AC94 CHGPMICHISRTask` 等待 OS 事件，识别 `PWKEY_INT`，`0x0676ACEC → 0x067E1A54 PwrKeyEventCallback` 在同一 PMIC 处理任务直接执行。不是单独给 APP 创建的线程，按高优先级回调限制工作量。[未] 各硬件版本是否还有其他触发源。

[核] 按下先置 1，并把 `0x0683C6F4(0)` 记入 `0x06B33FAC`。松开时比较无符号差值，**大于 84 tick** 才进入长按分支，短按和长按均先置 0 再通知。#24 `0x06A53F14 ql_rtos_get_systicks` 正是同一入口和参数。按 [HAL 的 5 ms 系统节拍](../../crates/ec200a-hal/src/os/mod.rs)，最小命中差值为 85 tick，名义 425 ms，边沿采样和任务延迟会影响实测。[核] 无回调时长按走 `0x069F7D32` 的 `NORMAL POWER DOWN`，注册后改为回调。官网可选 `pwk_mode` 限其他平台，本版未见长短阈值或模式配置参数。不要把官网的 500 ms 示例套到此版。需要业务阈值时记录两次状态及 tick，在消费任务判定。按键释放后再撤销订阅，避免跨一次按压改变默认动作。

[核] [Pm::power_key_pressed](../../crates/ec200a-hal/src/pm.rs) 只调用 #98，要求电源管理令牌。先核对入口、读取函数、地址字面量和 resolver，异常返回 `SnapshotError::Unsupported`。返回 true 表示最近一次处理事件为按下，false 表示松开或尚未报告按下。轮询可能漏掉短按，不改变默认长按关机动作。详见[指令和接入范围](oslo_inventory.md)。

### 5.3 machine.Timer 和 osTimer

[核] `osTimer.start 0x07363AA4 → 0x07391B5C` 同样调 `0x07394B5C`。`machine.Timer` 在 `0x0735DAAC` 将 mode==1 转为循环，#83 在 `0x06A53EF4` 保留第五参并把非零重复标志归一，再进 `0x06A8711C`。调用形状为 `int ql_rtos_timer_start(handle,u32 ms,u32 repeat,cb,void *arg)`，小于 5 被拒，其他值按无符号整数除 5，循环时重载同一 tick 数。创建、停止、删除转到 `0x06A86FCC/0x06A871EE/0x06A87356`。[未] 具体回调运行线程与 stop/delete 对已到期回调的排空保证。优先比较已有 Embassy 延时与原生定时器抖动，不能把这个 API 用作微秒硬件采样时钟。

## 6. 带 CRC 的 NV 文件

[核] [导出表](oslo_exports.csv) 中 `quectel_nv_fat_*` 只有下列四个文件级入口。它们接受完整文件名，路径要有 NUL 结尾，文件描述符和暂存内存均由 OSLO 管理。没有向 APP 转移堆指针。

| # / 偶地址 | C 原型 | 返回与限制 |
|---|---|---|
| 444 `0x06A62078` | `int quectel_nv_fat_file_is_exist(const char *path)` | `0x0680AC8C(path,0)==0` 时返回 1，否则 0。不能把 0 解读成一定不存在 |
| 445 `0x06A622E2` | `int quectel_nv_fat_read_file(const char *path,void *out,u32 capacity)` | 0 成功，2 打开失败，4 短读，6 内存分配失败，7 长度标记错，8 CRC 错。复制 `min(capacity,stored_len)`，不返回实际长度，截断也可能成功 |
| 446 `0x06A6208A` | `int quectel_nv_fat_write_file(const char *path,const void *src,u32 len)` | 0 成功或判同跳过，2 打开失败，3 短写，6 分配失败。要求有效路径、指针、非零且可控的小长度 |
| 447 `0x06A628CE` | `int quectel_nv_fat_delete_file(const char *path)` | 空指针返回 1。非空调用 `0x0680A962` 后无条件返回 0，必须另查存在性并复读验证 |

**[核] 文件头 16 B，小端四个 u32**

| 偏移 | 实际写入内容 | 读侧 |
|---|---|---|
| +0 | 1 | 未见用此值验证业务版本 |
| +4 | 常态 0，`u8[0x06B54999]==1` 时为 0xAA 并清该标志 | 特殊标志用途 [未]，不能挪作 APP 标记 |
| +8 | `0x0666A44C(0,body,len)` 的 CRC32 | `0x06A626D4` 按保存的完整长度检查正文 |
| +12 | `0x55000000` 与 len 按位或 | 高字节必须 0x55，低 24 位取长度 |
| +16 | 正文 | 不补终止符，余下输出空间不保证改写 |

[核] #445 的反编译可能显示第四参数。`0x06A622E2` 将 R0…R3 一起压栈，实际只将 R0/R1/R2 保存在 R6/R9/R7。`0x06A6235A` 将刚读到的 16 B 覆盖这四个栈槽，+12 是**文件头第四字**。先 rb 读头，检查标志，再按 `16+stored_len` 分配并重新打开读全文件，`0x06A626E2…2702` 通过 CRC 才拷贝。调用方即使只读 1 B 也不能用 capacity 限制内部堆分配。#446 先以 ab 打开，尝试读 `16+len` 并比较正文，相同可跳过，否则 wb 覆盖。判同条件没有替代读侧的头和 CRC 校验。没有证据证明断电原子性。

[核] 未导出的 `0x06A6228E quectel_nv_fat_write` 另有 1…4096 B 检查，经 `0x06A621EC/0x06A6223E` 分别构造 `quec_f_p_r_` 和 `backup_quec_f_p_r_` 前缀再写 #446。该双写逻辑和 4 KiB 检查不属于直接导出的 #446。`QPY_NITZ_SET` 直接走文件接口，`auto_activity_cid_urc` 等则走另一层，禁止以相似名字自行改它们。

[核] [fs::nv](../../crates/ec200a-hal/src/fs/nv.rs) 通过 `p.fs` 的独占借用串行访问。键限 1…16 个 ASCII 小写字母、数字和下划线。仅构造 `rust_<key>_a` 与 `rust_<key>_b`，不能传路径、扩展名或系统 `.nvm`。APP 正文固定 152 B，小端布局如下。

| 偏移 | 内容 |
|---|---|
| 0…3 | `RAB1` 魔数 |
| 4…7 | u16 版本 1、u16 有效长度 0…128 |
| 8…15 | 从 1 起递增的 u64 序号，溢出拒写 |
| 16…143 | 配置内容，余下填零 |
| 144…147 | 对前 144 B 的 CRC-32/ISO-HDLC |
| 148…151 | `DONE` 固定尾标 |

[核] 每次 `load` 和 `save` 都重新检查两槽。#445 用 153 B 缓冲分别预填 0 和 0xFF，要求两次返回的前 152 B 完全一致且额外一字节各自不变，拒绝截断和超长。选有效序号最大者，同序不同值拒绝。任一有效时可只读回退。写只覆盖非活动槽，#446 后完整读回并逐字节比对。#445 返回 2 且 #444 返回 0 才按缺失处理，其余未知 I/O 失败阻止写入。#447 仅用于显式清理损坏的非活动备份，删除后复查。演示应用不链接删除入口。

[核] `NV` 在 `rust_ab_test_a/b` 写两个测试值，每次写后回读，复核序号、槽切换和最新记录。`NV READ` 只读并打印槽、序号、CRC 和测试值标识。上电无自动 NV 操作。`8b0c1b6` 真机 `A→B slot=B seq=2 crc32=0x818AE393`，写后回读一致。主机模拟覆盖单字节破坏、所有非空短长度、超长、写后判同、写中断、内存不足与序号耗尽。[未] 真机跨重启选槽、底层两个文件同时损坏、两种探测均失败时的缺失判定及物理掉电保证。该方案保证单个槽损坏时可以使用另一有效槽，无法替代文件系统级掉电验证。

## 7. 真机验证与分批封装排期

### 7.1 统一执行约束

- [推] 遵守 [AGENTS.md](../../AGENTS.md) 的零 alloc 和 IRQ1 约束。固定容量输入、输出与事件槽，未知枚举值保留原始值，跨任务指针只使用稳定存储，绝不借用可取消 Future 的栈。`critical_section::with` 内只搬动短小纯内存状态，退出后再通知消费者。禁止在临界区内调 AT、文件、PDP、互斥量、信号量等待、阻塞输出和唤醒。回调任务的存在不能免除 `utilities.c:2167` 风险。
- [核] `IRQ1` 覆盖 NV FAT 调用。`N14` 核对四个回调的注册目标、入队和 Waker 路径，`N15` 限制读发短信、写 NV 与停拨的调用者，并检查演示镜像无删除入口。[未] 并发回调时序、SIM DET 电气条件、VoLTE 到达与 NV 跨重启行为。以下计划保留尚未验证的项目。

### 7.2 USB 防失联与回退清单

1. **先备份可读状态。** 在原 PC、原线缆下保存设备实例、VID/PID、每个 IF 与端点、驱动及 COM 映射。分别验证 AT 口响应和 port3 心跳、`PING` 往返。记录 `AT+QCFG="usbnet"`、`AT+QCFG="usbauto"`、`AT+QNETDEVCTL?`、`AT+QCFG="nat"`、PDP、自动拨号与主机路由。原始响应离线保留并脱敏。运行态、自动拨号持久值和 USB 模式持久值分别确认。若 usbauto 已启用且原保存模式不明，或读到 Python 不接受的 2，跳过切换。
2. **现模式优先。** 若已有可用网卡，直接取租约和测通，不调用 open。确需开关时，先确认 CID 1 可用、没有其他拨号所有者、自动拨号原值可恢复。普通开关也可能清除旧自动配置，无法备份恢复就只查询。Windows 优先利用现有 RNDIS 驱动，Linux 可优先利用已有 ECM，先解决主机绑定问题。保留 PC 原默认路由，不让测试链路接管远程管理。
3. **切模式前先试恢复通路。** 必须有实测可用、独立于该 USB 复合设备的控制路径，例如板上已引出的独立 AT UART，或已演练的本地启动回退程序。后者应先持久记录原值和待确认标记，冷启后普通任务计时，只有 AT 与 port3 双向验收成功并显式确认才取消回退。超时则仅恢复一次原配置、复核后清标记并重启，失败进入静默安全状态，限制重试以免循环复位。启动程序也覆盖不了 APP 运行前的故障，若没有可用的独立救援办法，不做跨模式试验。**同一 USB 上的 AT 口不算独立救援。**
4. **单变量试验。** 只在确知原值为 1 或 3 时，通过已验证的控制面写 `AT+QCFG="usbnet",<目标值>`，等待成功后受控重启。不要并改 usbauto、NAT、自动拨号、sulog、USB 使能、REPL 开关或防火墙。按 IF 与端点重新找 COM，不能按旧端口号判失联。核对网卡、AT、port3 三者，再跑第 2 节的 PC 测试。
5. **恢复原状。** 如本轮才开网卡，先核对当前 CID，再用配对关闭操作。若原模式改变，走可用的 AT 或备援通道写 `AT+QCFG="usbnet",<原值>` 并受控重启。只还原本轮确实改过的自动拨号、PDP 和主机路由，复核原模式、租约状态、两个串口及冷启动。出厂值不明时没有已证实的通用“恢复默认”命令。不要删系统 NV、写私有 RAM 或假设重刷 APP 会清 NV。失去 port3 后依赖它的 `BOOT` 指令也不可用。

### 7.3 建议排期

| 批次与交付 | 真机方法和通过条件 | 风险、停止条件与回退 |
|---|---|---|
| 0 只读基线 | 对照 #135 版本、端口与设备树。留存原应用心跳和黑匣子基线。查 USB 模式、自动识别、网卡、NAT 和 SIM DET | 低。任何查询超时就记录原始返回，停止重试，不自动写配置 |
| 1 片内查询与时间 | 上电、注册、PDP 建立后三次对比运营商、Cells、NITZ、RTC、VBAT 和原因码。检查服务 ECI、PCI、TAC 和时间偏差。定时器做单次、重复、停止后的计数 | 低至中。QCELL 串行，测栈水位。无网络时间时报告未校时。定时器保留静态上下文，停止后防迟到事件 |
| 2 USB 下游基线，优先现模式 | 按 7.2 检查后，用 PC 单独验证地址、DNS 与自有服务端 TCP/UDP 往返，两个串口在传输期间和恢复后持续可用 | 中，涉及自动参数时高。当前接口已通则不动开关。只撤销本轮建立的会话，恢复主机路由和原拨号状态 |
| 3 短信查询和事件 | ME 就绪、0x1003 通知和按原索引解码已通过。用 `SMS WATCH` 另测 0x1005，核对存储、索引、号码和时间。普通卡与 IMS 卡分开记录 | 中。读可能置已读。卡无短信服务、索引不一致或出现溢出则停止，保留原短信并恢复原模式 |
| 4 网络和 SIM 事件 | 注册、PDP 和 LTE 通知已通过，在受控空闲 PDP 上主动停拨再恢复，区分仍注册和已离线。具备可靠 DET 的卡座再做插拔 | 中至高。回调不重入，不能抢 #129。先恢复原 PDP、自动连接，再核对业务。没有检测线不写 QSIMDET |
| 5 配置存储 | 双写和当次校验已通过。重启后 `NV READ` 核对序号和 CRC。另测限长读取、CRC 失败、单槽损坏、重启选新。只在独立测试环境做受控掉电 | 中。保留上个有效槽和只读默认配置。仅清理本次测试文件并复查，不触碰系统键 |
| 6 短信发送和单条清理 | GSM-7 和 UCS2 提交已通过。核对实际收件，再测 SM/ME 分组与接收分段。按内容和索引双重确认后只删测试短信 | 中至高。超时按结果未知处理，禁止自动重发、批量删除及修改 SMSC。恢复 CPMS、CMGF、CSCS。已发或已删操作不可撤回 |
| 7 PowerKey、飞行模式、软关机分开测 | 先读键状态，再以短按、超过阈值的按压比对 tick 与回调。CFUN 只在本地恢复定时器已就绪时切 4 再回原值。最后单独测关机并物理上电查原因 | 高。松键后撤销回调，复核默认行为。切 CFUN 前关闭业务，恢复后重查注册和拨号。没有物理上电条件只读 |
| 8 跨模式和原生规则，各自独立 | 完成 7.2 的备援演练再切 RNDIS/ECM，冷启复测。原生规则只读快照配合双端流量对照。需要可逆策略时先在显式 L4 代理做允许、拒绝和撤销 | 高。缺原值或独立恢复途径不切模式，缺整表读回/写回途径不改规则。回退后复核两个串口、PDP 和原有流量。RMII 验收留待硬件就绪 |
