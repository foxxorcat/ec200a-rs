# OSLO TLS 1.2 客户端 ABI（BETA0002 / BETA0905）

[核] 指本版原始指令、交叉引用和导出表能直接确认。[推] 为 Rust 的封装决策。[未] 需要实机或厂商进一步验证。地址为 p4 偶入口，名称和 Thumb 指针逐一对应 [oslo_exports.csv](oslo_exports.csv)。使用 [ida_eval.py](../tools/ida/ida_eval.py) 查询 p4 数据库副本的函数、调用和反编译，结合 [export_oslo_exports.py](../tools/ida/export_oslo_exports.py) 的表项与原始字节复核。IDA 将多个尾跳清零的函数识别成 noreturn，需同时看跳板参数和调用者。以下仅适用于该固件。

## 1. 外层对象的实际跨度

[核] 厂商上下文中同一基址的相邻偏移由 `0x06AB0322/034C/0356/0574` 给出，分别交给各自的 init。配置、熵源、DRBG、首个证书依次为 `+0x780/+0x838/+0xAB0/+0xBF0`。SSL 独立分配。下表区间为左闭右开，访问范围包括初始化、最大已见字段和释放时的清零，不包含指针所指的独立分配。

| 类型 | [核] 构造和消费者证据 | [核] 访问末端与清理 | [推] 8 B 对齐槽，含余量 |
|---|---|---|---:|
| `mbedtls_ssl_context` | `0x06AB0A34..38` 申请 0x110 B，`0x06AB0A5E → 0x06A79B66` 清 0x110 B | `0x06A797FE` 取 12，`0x06A79874..7A` 拷到 `+0x100`，即 `[0x100,0x10C)`。`0x06A7AAF0` 整体擦 272 B 至 `+0x10F` | 336 B |
| `mbedtls_ssl_config` | `0x06A7ABB6` 清 184 B，`0x838−0x780=0xB8` | `0x06A79D48/74` 读改写最后的 `u32@+0xB4` 至 `+0xB7`。`0x06A7AC9A` 末尾擦 184 B | 248 B |
| `mbedtls_ctr_drbg_context` | `0x06AC238C` 清 320 B，`0xBF0−0xAB0=0x140` | `0x06AC2634/38` 写 `+0x138/+0x13C` 的熵函数和参数，`0x06AC25B8/BE` 读取，至 `+0x13F`。`0x06AC2684` 擦 320 B | 384 B |
| `mbedtls_entropy_context` | `0x06AC27B2` 初始化 `+8` 的摘要对象、`+0xE0` 的计数和 `+0xE4` 起 400 B。厂商相邻对象间距 `0xAB0−0x838=0x278` 即 **632 B** | `0x06AC2780..27AC` 限 20 项，每项 20 B，最后一项的末字在 `0xE4+19×20+16=0x270`，实际访问至 `+0x273`。`0x06AC27F4` 按同区间清理。[未] 尾部 4 B 的 C 填充定义 | 696 B |
| `mbedtls_x509_crt` | `0x06AC832C` 清 308 B，`0x06AC8334` 解析链时为后续节点同样申请 308 B | `0x06AC8396/83AC` 读写 `next@+0x130` 至 `+0x133`，`0x06AC7F80` 遍历并擦每个节点 308 B，首节点留给调用者 | 376 B |

[推] 每槽独自向 8 B 对齐再额外留 64 B。上下文没有按通用 mbedTLS 头文件重建。调用方提供的工作区在连接存活时保持独占且地址稳定，所有指针指向工作区内的不同对象或同步调用的缓冲。不可复用其他版本的布局。

## 2. 函数原型与 BIO

- [核] `0x06AB0340..48` 调 `ssl_config_defaults(conf,0,0,0)` 选择客户端、流式、默认预设。`0x06A79FF2/0x06A79FEA` 写入最小和最大版本各两字节，均传 3、3。`0x06A7A112..122` 仅端点 0 进 `0x06AD9184`，端点 1 返回 `-0x7080`。
- [核] `0x06AB0518..052C` 调 `ctr_drbg_seed(drbg,entropy_func,entropy,custom,len)`（第五参为栈上长度），再调 `ssl_conf_rng(conf,ctr_drbg_random,drbg)`。两个随机回调均为 `int(void *,u8 *,u32)`。`0x06AC27B2` 登记两个底座源。[未] 源质量和硬件来源。播种失败终止握手。
- [核] `0x06AB056A/057E` 分别传认证模式 0 和 2。`0x06A79D74` 保存至配置字 bit2..3。CA 链和 CRL 在 `0x06A79E38` 写入 `+0x54/+0x58`。`0x06AC83C2` 按尾零与 PEM 头判断，`0x06AC8334` 接收原始 DER。解析返回正数表示存在未成功解析的条目，封装要求 0。`0x06A79F44` 复制主机名到 `ssl+0xE4` 指针指向的新分配，`0x06AD4BB0..4C18` 用于 ClientHello 的 server_name，`0x06A78D6E..80` 传给证书验证。`0x06A7A046` 取会话 `+0x64` 验证位，无会话返回全 1。
- [核] `0x06A79D9E` 接收 `R0=ssl, R1=ctx, R2=send, R3=recv, [SP]=recv_timeout`。入口压入 8 B 后读 `[SP+8]`，依次将 ctx、三个函数指针写入 `+0x28/+0x1C/+0x20/+0x24`。下列原型按 ARM AAPCS，长度为本机 32 位 size_t。

| 回调 | [核] 间接调用点 | 返回值约定 |
|---|---|---|
| `int send(void*,const u8*,u32)` | `0x06A754B4`，传剩余长度及当前发送位置 | 部分发送返回实际字节数。`0x06AD4B24` 暂不可写或 EINTR 返回 **−26752 / −0x6880**（WANT_WRITE），其他发送错误 −78 |
| `int recv(void*,u8*,u32)` | `0x06A7615C`，传接收区尾部和剩余长度 | 接收为字节数，0 为 TCP EOF。`0x06AD4A4A` 暂不可读或 EINTR 返回 **−26880 / −0x6900**（WANT_READ），其他接收错误 −76 |
| `int recv_timeout(void*,u8*,u32,u32)` | `0x06A76148` 以 R3 传配置 `+0x90`。指针为空时走普通 recv | `0x06AD4A90` 按毫秒转 timeval，超时 −26624 / −0x6800。Rust 传 NULL，统一在外层控制截止时间 |

[推] BIO 单次只做非阻塞收发，借用现有 lwIP 互斥和锁内 errno。同步等待沿用 20 ms 分片，异步等待使用原 fd 的 reactor 槽，不在临界区或持锁状态调用握手、等待或唤醒。相同操作遇到 WANT 时按返回方向等待并用原参数重试。超时或取消未完成的写之后必须弃用连接，避免下一笔数据被当成前一笔重试。

## 3. 内存所有权与回归边界

[核] `0x06A79BFC/9C22` 各分配 0x414D B，指针在 `+0x5C/+0xB0`。setup 失败路径 `0x06A79C5A..9C82` 释放并清指针。正常路径由 `0x06A7AAF0` 擦除并释放。分配经 `0x06AD21E8 → 0x06A8F538 → 0x068092C2`，释放经 `0x06AD21EE → 0x06A8F556 → 0x068092F2`。每连接记录至少 33,434 B，证书链、密钥、握手对象及主机名另计，全部由 OSLO 堆承担。Rust 端无 alloc，库的 free 不负责关闭自定义 BIO 的 socket。

[推] 初始化次序为熵、DRBG、CA、配置、SSL。五项初始化后再执行任何可能返回错误的步骤，退出时严格反向释放，最后由原 TCP 所有者关闭 fd。仅对健康会话尝试一次非阻塞 close_notify，清理不因其失败而跳过。不能将 OSLO 申请的对象交给 APP 释放。

[核] `0x06A8F538..54E` 在申请后经 `0x06809104` 清零，`0x06AC80A6..C2` 另行分配并复制证书 DER。[推] CA 输入和主机名只需覆盖初始化调用。`TlsWorkspace` 含五个槽和一个稳定存放的 fd，共 2,048 B，编译时检查尺寸。Rust 流可以移动，底层指针始终指向独占借用的工作区。复用工作区前先销毁流。

[核] 原版 APP `0x07394C10` 调用 #23 `ql_rtos_get_free_heap_size()`，经过 `0x06A53F10 → 0x06A72950` 跳到 ROM 指针 `0x1211`，取 R0 为无符号读数。[未] 计入哪些内存池、延迟释放及其他 OSLO 任务的影响。该数值只供同条件下比较趋势，不能单独证明每块记录内存都已归还。

## 4. 接口与等待约束

- [核] HAL 的 `tls` feature 启用 `net`。先 `net::init()`，再把已连接的 `sync::TcpStream` 移交给 `TlsStream::connect(socket, &mut workspace, host, verification, timeout_ms)`。流实现 `embedded_io::{Read, Write}`。握手和后续每次操作各有非零等待预算，`set_timeout_ms` 可传入本次操作剩余的毫秒数。
- [核] `Verification::Pem(&CStr)` 接收尾部含一个 NUL 的 PEM，可含多张根证书。`Verification::Der(&[u8])` 接收单张 DER。两者都要求证书链验证、主机名和验证结果通过。显式的 `InsecureSkipVerification` 仅限受控实验，无法确认对端身份。示例命令没有关闭验证的选项，失败直接上报。
- [核] 加开 `embassy` 后先 `async_io::init()`，`AsyncTlsStream::connect(...).await` 消耗 `AsyncTcpStream`，保留其原槽位，实现 `embedded_io_async::{Read, Write}`。取消已开始的握手会清理整条连接。取消进行中的读写会使流失效，调用方应立即丢弃。加密计算仍在调用任务执行。
- [核] 同步 DNS 持有 lwIP 全局锁。`lwip_close` 的 `0x065FC04A → 0x066935C4 → 0x06589F3E → 0x0658A00E` 路径等待 TCPIP 工作完成，`0x06589710..26` 把 0 等待值转为无限等待。[推] 20 ms 只限制一次 select，无法限制锁竞争、DNS、证书运算和 close 等内部步骤。创建、读写和销毁均在 IRQ 开启的任务上下文执行，不能持有网络锁再调用 TLS。

## 5. net_demo 的信任根与实机验收

[核] [demo-roots.pem](../apps/net_demo/src/demo-roots.pem) 选自本机 Git for Windows 的 `mingw64/etc/ssl/certs/ca-bundle.crt`（Mozilla 公共 CA 集合），只含下列公开证书。指纹按每张证书的 DER 计算。产品应按服务端链和自身更新策略选择信任根。

| 根证书 | SHA-256 |
|---|---|
| DigiCert Global Root G2 | `cb3ccbb76031e5e0138f8dd39a23f9de47ffc35e43c1144cea27d46a5ab1cb5f` |
| DigiCert Global Root G3 | `31ad6648f8104138c738f39ea4320133393e3a18cc02296ef97c2ac9ef6731d0` |
| GTS Root R1 | `d947432abde7b7fa90fc2e6b59101b1280e0e1c7e4e40fa3c6887fff57a7f4cf` |
| GTS Root R4 | `349dfa4058c5e263123b398ae795573c4e1313c83fe68f93556cd5e8031b3c7d` |
| ISRG Root X1 | `96bcec06264976f37460779acf28c5a7cfe8a3c0aae11a8ffcee05c0bddf08c6` |

[推] 在正确日历时间、已驻网并激活 PDP 的设备上，用 CR 或 LF 结束命令。

1. 输入 `HTTPS` 或 `HTTPS example.com`。后台 `net_bg` 的栈为 32 KiB，reactor 仍为 12 KiB。固定 TCP 443，SNI 和 HTTP Host 使用同一域名。TCP 连接预算 8 s，TLS 握手预算 15 s。发送 `GET / HTTP/1.0` 后，状态行的所有分段共用 15 s 等待预算。成功打印 `TLS1.2 verified` 及最多 72 字节可打印首行。
2. 比较首轮预热后连续多次请求的 `heap_before` 与 `heap_after`。采样覆盖 DNS 前至全部对象析构后。交替测试可用站点、不可达站点以及证书不匹配的受控测试站点。失败时确认没有未认证的 HTTP 请求，心跳和 `reactor=` 持续推进。若同等负载下堆读数持续阶梯式下降，应暂停长测并跟踪底座分配。
3. [未] 实网证书链可能轮换，当前域名的链、固件支持的套件、RTC 校时、峰值用量和失败后的 OSLO 堆回收均需实机确认。遇到 `err=-9984`（−0x2700）优先查证书、主机名和时间。主机模拟覆盖 100 次重复连接、五项逆序释放、失败回滚、WANT 重试、超时和异步取消。镜像检查 N10/N11 另核对认证模式 2、TLS 版本上下界、回调、堆采样和释放调用顺序。
