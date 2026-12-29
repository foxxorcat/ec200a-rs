# FOTA A/B 独立验收探针

[核] [A/B 离线测试](../test_fota_ab.py)用同步模板在仓库外新建两个独立工程，分别编入 `FOTA-TEST-A` 和 `FOTA-TEST-B`，结束时只清理自己的临时工程。A、B 是两次构建的标识。[未] 模组双启动槽、自动回滚和断电恢复。

## 离线运行

在仓库根目录执行。主机测试需要 Python 3.11+ 和 Rust。完整检查还需[已初始化的 SDK](../../../docs/tooling/quickstart.md)、ARM 目标和本地 BETA0002 参考包。

~~~text
python -B tools/tests/test_fota_ab.py --host-only
python -B tools/tests/test_fota_ab.py
~~~

可加 `--cli <本地 ec200a-cli 可执行文件>`。两个入口都先跑串口协议模拟和音频参考测试。完整检查再用 CLI 构建 ARM Release，逐包检查镜像 28/28、IRQ1、SDK1 零分配及无 WFE/WFI、X1 复位调用者、ZIP 23/23、底座原包回环 22/22，并从 `rust_main` 追踪必需调用。保留 `size.json` 中的 `size --call-graph` 结果，要求识别出的单帧均小于 1024 B。静态链是可见下界，未计入全部间接调用、OSLO 栈和动态开销。

两份完整 QFlash 包仅在双包检查均通过后发布到本机，禁止入库或公开分发。

- `dist/fota_ab/A/EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fota-test-a.zip`
- `dist/fota_ab/B/EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fota-test-b.zip`

比较的是解压后每个成员的内容。允许差异仅限 `app.bin`、9,534,100 B FBF 中偏移 `0x1966A0` 起的 `0x60000` B APP 窗口及描述符 `size`、`check32` 两个字段。原包回环 ZIP 仅用作对照。重复执行更新带探针标记的输出，保留无关文件。脚本不访问设备、不生成或投递差分包，也不操作 `dist/dfota_file.bin`。

[核] Windows Rust 1.97.1 离线结果如下。两版各 23 个 ZIP 成员中 21 个相同，FBF 的 APP 窗口外仅 `check32` 改变。未压缩的 23,152 B 镜像只在 `0x55B4` 处相差一个版本字符。工具链变化后请以本次生成的 `SHA256SUMS.txt` 和 `size.json` 为准。

| 构建 | `app.bin` | 最大静态单帧 | `rust_main` 静态链下界 |
|---|---:|---:|---:|
| `FOTA-TEST-A` | 11,698 B | 584 B | 1,920 B `+indirect +ffi` |
| `FOTA-TEST-B` | 11,699 B | 584 B | 1,920 B `+indirect +ffi` |

## 人工验收边界

[推] 在官方差分工具中选择上述 **A 为旧包、B 为新包**。保留这对 ZIP 及其摘要，确保样机运行的 A 与旧包逐字节匹配。此前 `bringup` 到 `os_demo` 的 11,016 B 样本不能用于这对镜像。[核] [旧板实测](../../../docs/abi/fota_abi.md#ab-board)已验证这对构建的版本切换和单条 NV 哨兵保留。Port3 在 120 s 窗口后才恢复。[未] 整个 FDI 保留与中途断电恢复。

**仅限可恢复的授权样机。** 操作者须独占物理 Port3，停用串口转发、自动发送和其他包文件访问者，确认稳定供电、备份、可用空间和独立恢复途径。先排除任何已提交或待处理的升级。只有厂商授权的成品升级包才可作为输入。先从独立可信渠道认证官方发布清单，逐项核对机型、底座、实际源和目标构建、授权分区、长度与 SHA-256。完整 QFlash ZIP、裸 APP、归档样本以及传输方自报的摘要都不能单独满足这些条件。详见[厂商 FOTA 与风险边界](../../../docs/abi/fota_abi.md#local-fota)。

设备仅核对两次输入及文件回读结果，无法认证串口操作者、验证外部清单的签名或证明没有待升级项。若发送方可自行操纵确认通道，或任何前提未满足，停止在只读检查。下面是协议说明，脚本不会代发命令。

每次只送一行，使用 CR、LF 或 CRLF，等到应答才发下一行。推荐单个 LF。若 CR 和 LF 分批抵达，排队中的 LF 也可能使保守的空队列检查失败。所有确认都须在看到对应提示后单独发送，限 30 秒。无关行、超长、合并输入、串口错误、检测到 USB 断开或超时使确认失效。启动仅打开控制台。空闲时 `PING` 返回 `PONG`。模板软下载隔离为单独的 `BOOT` 请求与 `BOOT CONFIRM` 确认，仅允许在本次启动未尝试暂存之前使用，会复位整机。

| 阶段 | 请求 | 应答或独立确认 |
|---|---|---|
| 版本 | `VER` | 编译标识、启动守卫适用的 BETA0002/BETA0905 及 #135 实际版本文本。查询不成功显示 `unavailable` |
| 哨兵 | `NV WRITE <token>` | 另发 `NV WRITE CONFIRM` 才写入专用 `NvStoreV2<512>` 键 `fota_ab_probe` 并回读。token 为 1…32 个 ASCII 字母、数字、下划线或连字符，保留 `CONFIRM`，勿填秘密 |
| 记录基线 | `NV CHECK` | 只读输出槽、代次与 token。记录三者，缺失或错误先停止 |
| 提议接收 | `FOTA RECV <len> <sha256>` | 本地操作者从已独立认证的清单另行输入 `FOTA RECV CONFIRM <len> <sha256>`。匹配且 HAL 守卫通过才截断 `QUEC_fota_pkg.bin`。长度为十进制 2056…3801088、8 字节对齐，摘要为 64 个十六进制字符 |
| 分块 | 每次收到 `READY HEX` 后单独送 `HEX <hex>` | 每块 1…128 B，两个十六进制字符编码一字节。每次等待输入限 30 秒，禁止超出剩余长度 |
| 校验 | 收到 `STAGED FOTA VERIFY` 后送 `FOTA VERIFY` | 30 秒内请求。精确长度和 SHA-256 回读通过后才调用 #104。失败保留现场 |
| 持久提交 | #104 返回 0 后 30 秒内送 `FOTA COMMIT` | 核准独占、供电、备份及恢复后另发 `FOTA COMMIT CONFIRM`。再次回读包，随后才允许 #105。错误时介质可能已改变 |
| 整机复位 | #105 返回 0 后 30 秒内送 `FOTA REBOOT` | 操作者确认 I/O 已排空后另发 `FOTA REBOOT CONFIRM` 才调 #92。Port3 入队无法证明主机已收到数据 |

从尝试暂存开始，探针只接收当前步骤。任何异常会终止事务并丢弃内存授权，余下本次启动只接受 `PING`、`VER`、`NV CHECK`。不会自动删除部分文件、重复提交或复位。特别是调用过 #105 后，即使没有复位也要保留现场并按厂商恢复流程判断。#105 返回 0 不能证明安装成功。重新上线后再次采集 `VER` 和 `NV CHECK`，对照目标构建、底座与哨兵三项，另验业务健康状态和冷启动。

## 纯主机音频参考

[核] [独立 Rust 参考](audio.rs)使用固定数组，无堆分配，不编入 A、B 或 HAL。8 kHz 单声道 S16LE 每 20 ms 是 160 个样本、320 B，适合已有 `playback_blocking(Rate::Hz8000)` 的一次 `write_block`。提示脉冲为 1 kHz、峰值 1024，约 −30 dBFS，两端各 2 ms 渐变。原始 IMA-ADPCM 每块 80 B，低半字节先行，预测值与步长索引初始均为零，编解码两端各自跨块保留状态，不含 WAV 头。测试只检查内存中的样本、已知向量、饱和和连续性。未调用真实播放，物理音量、输出路由、排空及阻塞时长见[音频 ABI](../../../docs/abi/audio_pcm_abi.md#tone)。
