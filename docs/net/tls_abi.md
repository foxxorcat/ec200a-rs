# OSLO TLS 1.2 客户端 ABI（BETA0002 / BETA0905）

[核] 指本版原始指令、交叉引用和导出表能直接确认。[推] 为 Rust 的封装决策。[未] 需要实机或厂商进一步验证。地址为 p4 偶入口，名称和 Thumb 指针逐一对应 [oslo_exports.csv](../abi/oslo_exports.csv)。使用 [ida_eval.py](../../tools/ida/ida_eval.py) 查询 p4 数据库副本的函数、调用和反编译，结合 [export_oslo_exports.py](../../tools/ida/export_oslo_exports.py) 的表项与原始字节复核。IDA 将多个尾跳清零的函数识别成 noreturn，需同时看跳板参数和调用者。以下仅适用于该固件。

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
- [核] `0x06AB0518..052C` 调 `ctr_drbg_seed(drbg,entropy_func,entropy,custom,len)`（第五参为栈上长度），再调 `ssl_conf_rng(conf,ctr_drbg_random,drbg)`。两个随机回调均为 `int(void *,u8 *,u32)`。`0x06AC27B2` 登记时间采样和共享软件 PRNG，见 [HAL 熵源核查](../hal/hal_api.md#beta0905-熵源核查)。[未] 初始熵质量和硬件来源。播种失败终止握手。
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

[核] 原版 APP `0x07394C10` 调用 #23 `ql_rtos_get_free_heap_size()`，经过 `0x06A53F10 → 0x06A72950` 跳到低地址 `0x1211`，R0 返回 [OSLO 共享动态池](../abi/oslo_capabilities.md#runtime-diagnostics)的总长减去已用量。池不可用也可能返回 0。[未] 延迟释放及其他 OSLO 任务的影响。该数值只供同条件下比较趋势，不能单独证明每块记录内存都已归还。

## 4. 接口与等待约束

- [核] 同步 TLS 默认可用，异步 TLS 另需 `embassy`。先 `net::init()`，再把已连接的 `sync::TcpStream` 移交给 `TlsStream::connect(socket, &mut workspace, host, verification, timeout_ms)`。流实现 `embedded_io::{Read, Write}`。握手和后续每次操作各有非零等待预算，`set_timeout_ms` 可传入本次操作剩余的毫秒数。
- [核] `Verification::Pem(&CStr)` 接收尾部含一个 NUL 的 PEM，可含多张根证书。`Verification::Der(&[u8])` 接收单张 DER。两者都要求证书链验证、主机名和验证结果通过。显式的 `InsecureSkipVerification` 仅限受控实验，无法确认对端身份。只有手动输入 `HTTPS_INSECURE` 才选择此模式。认证失败不会重试、降级或发送 HTTP 请求。
- [核] 加开 `embassy` 后先 `async_io::init()`，`AsyncTlsStream::connect(...).await` 消耗 `AsyncTcpStream`，保留其原槽位，实现 `embedded_io_async::{Read, Write}`。取消已开始的握手会清理整条连接。取消进行中的读写会使流失效，调用方应立即丢弃。加密计算仍在调用任务执行。
- [核] 同步 DNS 持有 lwIP 全局锁。`lwip_close` 的 `0x065FC04A → 0x066935C4 → 0x06589F3E → 0x0658A00E` 路径等待 TCPIP 工作完成，`0x06589710..26` 把 0 等待值转为无限等待。[推] 20 ms 只限制一次 select，无法限制锁竞争、DNS、证书运算和 close 等内部步骤。创建、读写和销毁均在 IRQ 开启的任务上下文执行，不能持有网络锁再调用 TLS。

<a id="demo-roots"></a>

## 5. net_demo 的信任根与实机验收

[核] [demo-roots.pem](../../examples/net_demo/src/demo-roots.pem) 的前五张来自本机 Git for Windows 的 `mingw64/etc/ssl/certs/ca-bundle.crt`。其余 14 张来自本机 certifi 2024.02.02 的 Mozilla 公共 CA 集合，前五张也已逐张与该集合比对。19 张均检查了 CA 基本约束、有效期、自签名和 DER 的 SHA-256。生产部署应按实际站点和更新策略维护更小的信任集。

**第三方许可告知**　随示例保留的证书子集取自上述公共信任集合。保留 [certifi](https://github.com/certifi/python-certifi) 对 Mozilla 证书集合的 MPL-2.0 告知，PEM 源文件见上方链接。各证书的权利归相应权利人，项目的 MIT / Apache-2.0 双许可不替换第三方条款。

> This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

| 根证书 | SHA-256 |
|---|---|
| DigiCert Global Root G2 | `cb3ccbb76031e5e0138f8dd39a23f9de47ffc35e43c1144cea27d46a5ab1cb5f` |
| DigiCert Global Root G3 | `31ad6648f8104138c738f39ea4320133393e3a18cc02296ef97c2ac9ef6731d0` |
| GTS Root R1 | `d947432abde7b7fa90fc2e6b59101b1280e0e1c7e4e40fa3c6887fff57a7f4cf` |
| GTS Root R4 | `349dfa4058c5e263123b398ae795573c4e1313c83fe68f93556cd5e8031b3c7d` |
| ISRG Root X1 | `96bcec06264976f37460779acf28c5a7cfe8a3c0aae11a8ffcee05c0bddf08c6` |
| SSL.com TLS ECC Root CA 2022 | `c32ffd9f46f936d16c3673990959434b9ad60aafbb9e7cf33654f144cc1ba143` |
| SSL.com TLS RSA Root CA 2022 | `8faf7d2e2cb4709bb8e0b33666bf75a5dd45b5de480f8ea8d4bfe6bebc17f2ed` |
| SSL.com Root Certification Authority ECC | `3417bb06cc6007da1b961c920b8ab4ce3fad820e4aa30b9acbc4a74ebdcebc65` |
| SSL.com Root Certification Authority RSA | `85666a562ee0be5ce925c1d8890a6f76a87ec16d4d7d5f29ea7419cf20123b69` |
| GlobalSign Root CA | `ebd41040e4bb3ec742c9e381d31ef2a41a48b6685c96e7cef3c1df6cd4331c99` |
| GlobalSign Root CA - R3 | `cbb522d7b7f127ad6a0113865bdf1cd4102e7d0759af635a7cf4720dc963c53b` |
| GlobalSign Root CA - R6 | `2cabeafe37d06ca22aba7391c0033d25982952c453647349763a3ab5ad6ccf69` |
| DigiCert Global Root CA | `4348a0e9444c78cb265e058d5e8944b4d84f9662bd26db257f8934a443c70161` |
| ISRG Root X2 | `69729b8e15a86efc177a57afb7171dfc64add28c2fca8cf1507e34453ccb1470` |
| USERTrust RSA Certification Authority | `e793c9b02fd8aa13e21c31228accb08119643b749c898964b1746d46c3d4cbd2` |
| USERTrust ECC Certification Authority | `4ff460d54b9c86dabfbcfc5712e0400d2bed3fbc4d4fbdaa86e06adcd2a9ad7a` |
| GDCA TrustAUTH R5 ROOT | `bfff8fd04433487d6a8aa60c1a29767a9fc2bbb05e420f713a13b992891d3893` |
| TrustAsia Global Root CA G3 | `e0d3226aeb1163c2e48ff9be3b50b4c6431be7bb1eacc5c36b5d5ec509039a08` |
| TrustAsia Global Root CA G4 | `be4b56cb5056c0136a526df444508daa36a0b54f42e4ac38f72af470e479654c` |

### 5.1 证书链定位

[核] 用户的 `b66f56f` 实机上，RTC 读数正常，`HTTPS example.com:443` 返回 −9984。第 2 至 4 次 `heap_after` 约为 1,575,264 B（±32 B），这组失败路径样本没有持续下降。旧版在负返回码分支直接退出，未记录本次验证位。

[核] 主机仅加载指定 PEM，开启证书和主机名校验，限定 TLS 1.2、P-256 与 AES128-GCM-SHA256。针对同一域名分别要求 ECDSA 和 RSA 认证。两条链的叶证书签发者分别为 `Cloudflare TLS Issuing ECC CA 3` 和 `Cloudflare TLS Issuing RSA CA 3`。结果如下。

| 信任集 | example.com ECDSA | example.com RSA |
|---|---|---|
| 原五张 | 找不到本地签发者 | 找不到本地签发者 |
| 原五张加 SSL.com TLS ECC Root CA 2022 | HTTP 200 | 找不到本地签发者 |
| 原五张加 SSL.com TLS RSA Root CA 2022 | 找不到本地签发者 | HTTP 200 |
| 当前 19 张 | HTTP 200 | HTTP 200 |

[核] 同一主机以新包验证 `www.cloudflare.com`、`www.baidu.com`、`www.qq.com`、`www.aliyun.com`，均返回 HTTP 200。模组实测结果见下节。[推] 缺这两张 SSL.com 根能解释原现象。[未] 失败样本没有保留证书链和验证位，无法追认具体根或套件。CDN 链可能因时间、位置和 ClientHello 改变。

[核] 导出 #374 的 Thumb 指针为 `0x06A7A047`，原型 `uint32_t mbedtls_ssl_get_verify_result(const mbedtls_ssl_context *ssl)`。偶入口先读 `ssl+0x34`，为空再读协商中的 `ssl+0x38`，取会话 `+0x64`。`0x06A78D68…80` 将协商会话的该字段地址交给验证函数。同步和异步共用 `Session::step`，在握手直接返回 `-0x2700` 或要求认证且握手成功时，先读取结果再决定能否继续。失败时 `Error::TlsVerify(mask).code()` 保持 −9984，完整掩码在释放前保存。

| `verify_flags` 位 | 解释 |
|---|---|
| `0x00000001 / 0x00000200` | EXPIRED / FUTURE，检查证书有效期和模组时钟 |
| `0x00000004` | CN_MISMATCH，检查 DNS 名、SNI 与证书 SAN |
| `0x00000008` | BADCERT_NOT_TRUSTED，检查根、缺失中间证书和签发链 |
| `0x00004000 / 0x00008000 / 0x00010000` | BAD_MD / BAD_PK / BAD_KEY，检查签名算法、密钥类型和参数策略 |
| `0xFFFFFFFF` | 无可用校验结果，不逐位解释。握手已失败时即使位掩码为零也拒绝连接 |

### 5.2 实机验收和回归方法

[核] `1fbd56b` 真机使用 19 张根证书的默认验证路径，连续执行以下六次请求，全部返回 `TLS1.2 verified` 和 HTTP 200 OK。六次 `heap_after` 位于 1,578,080…1,578,816 B，跨度 736 B，未见每次连接残留 33.4 KiB 记录缓冲的趋势。这组样本未覆盖长时间运行或反复超时。

| 命令 | 成功次数 |
|---|---:|
| `HTTPS example.com` | 3/3 |
| `HTTPS_ASYNC example.com` | 2/2 |
| `HTTPS www.baidu.com` | 1/1 |

1. 输入 `NITZ` 核对当前 RTC，再交替执行 `HTTPS example.com:443` 和 `HTTPS_ASYNC example.com`。两者也可省略主机名。只允许端口 443，SNI 与 HTTP Host 使用剥离端口后的同一域名。TCP 预算 8 s，握手预算 15 s。同步首行及异步收发各自共享 15 s 预算。预期显示 `TLS1.2 verified` 和 HTTP 状态行。
2. 两个客户端都在 32 KiB 的 `net_bg` 内运行，主执行器继续运行心跳。异步客户端真实使用 `AsyncTcpStream`、`AsyncTlsStream`、共享 `net_reactor` 及 `embedded_io_async`。专用的静态信号量交给 `block_on_static` 等待，防止取消后迟到的 Waker 访问失效的栈。观察 `net alive` 与 `reactor=` 计数及超时后下一次连接。
3. 校验失败保留 `err` 和 `verify_flags`。仅限受控诊断，单独手动输入 `HTTPS_INSECURE example.com`，只发送无凭据的 `GET / HTTP/1.0`。成功标记 `UNVERIFIED`，只能帮助区分认证问题与其他握手问题。下一条 `HTTPS` 必须重新严格认证。
4. 交替测试成功、证书失败、网络超时。比较预热后 DNS 前与全部析构后的 `heap_before/heap_after`，检查长测趋势。主机模拟覆盖 100 次重复连接、五项逆序释放、负握手结果的多位掩码、WANT 重试、超时和异步取消。镜像检查 N10…N12 覆盖认证模式、版本、根包、BIO、堆采样、失败读位及同步/异步释放。
