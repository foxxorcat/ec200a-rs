# EC200A-CNHA 文档索引

本文档集适用于 BETA0002 包内的 BETA0905 底座。首次构建从[项目说明](../README.md)开始，改动前查阅[仓库约定](../AGENTS.md)。[核] 表示有原始材料或实测支持，[推] 表示推断，[未] 表示证据不足。

## HAL 与硬件

- [HAL 接口与迁移](hal/hal_api.md)涵盖默认同步和 `embassy` 两种配置、Trait、所有权、错误及回归方法。
- [工业物联网 HAL 能力与缺口](hal/roadmap_and_gaps.md)按近期原语、随板外设和不封装项列出 BETA0905 的证据、风险与分阶段验收方法。
- [模组引脚与总线](hal/pinout_periph.md)对照模组脚、芯片 GPIO 和 Rust 令牌。接线前先核对电压域和复用冲突。
- [低功耗、片上外设与选脚](hal/power_and_onchip_periph.md)给出 ADC、RTC、看门狗、PWM、睡眠投票及 EVB 验收证据。

## 底座 ABI

- [内存地图](abi/memory_map.md)、[启动交接和 RTOS](abi/boot_abi.md)、[USB port 3 与诊断记录](abi/usb_port3.md)按上电到应用接管的顺序说明运行条件。
- [OSLO 全量清单](abi/oslo_inventory.md)按原始编号列出 475 项的指针、HAL/RT 使用点、拒绝原因及候选条件，另核对熵源、音调、蜂窝与外设。
- [OSLO 能力](abi/oslo_capabilities.md)、[QuecPython 片内接口](abi/qpy_onchip_abi.md)、[以太网、低功耗与文件系统](abi/eth_pm_abi.md)记录各服务的调用前提与边界。
- [UART0 调试日志与 UART2 归属](abi/uart_debug_abi.md)核对普通日志、异常输出与 AT 通道的占用边界，列出无 USB 调试的验证条件。
- [音频、PCM 和 UART2 流控](abi/audio_pcm_abi.md)说明[录放接口](hal/hal_api.md#audio)的块长、迟到回调隔离、外接总线与引脚互斥。
- [厂商 FOTA 与 APP 升级](abi/fota_abi.md)梳理包校验、升级参数分区和重启流程，列出数据保留与恢复待验项。
- 接入 FFI 时同时核对[导出表说明](abi/oslo_exports.md)、[导出地址 CSV](abi/oslo_exports.csv) 和 [ql 符号 CSV](abi/ql_symbols.csv)。

## 网络

- [蜂窝信号与小区](net/cellular_abi.md)、[驻网、PDP 和 lwIP](net/net_abi.md)覆盖联网及同步、异步 socket。
- [TLS 客户端](net/tls_abi.md)说明证书与连接生命周期。[RNDIS、转发与防火墙](net/net_firewall_abi.md)区分原生 NAT 和显式代理。

## 主机工具链

- [更新日志与迁移](../CHANGELOG.md)列出公开版本与待发布变化。
- [`doctor` 与 `size`](tooling/dev_debug_toolchain.md#diagnostics)用于离线检查环境、分析静态内存和单函数栈帧。用 [`stacks`](tooling/dev_debug_toolchain.md#stacks) 对照已有转储中的 ThreadX 栈高水位。另见[工业集成探针](tooling/dev_debug_toolchain.md#industrial)。
- [FOTA 主机命令](tooling/dev_debug_toolchain.md#fota-cli)说明同底座 ZIP 比对、官方差分工具配置、清单核验、HTTP 分发与 Port3 推送确认。
- [FOTA A/B 独立验收探针](../tools/tests/fota_ab_probe/README.md)说明两份 QFlash 包的离线生成、差异检查和升级前后的版本与 NV 哨兵核对方法。另附纯主机 PCM 与 IMA-ADPCM 测试。
- [工具索引](../tools/README.md)列出构建脚本、离线测试和文档检查入口。
- [5 分钟新建独立项目](tooling/quickstart.md)介绍 `cargo install --git` 独立安装和仓内 `cargo ec200a` 两条路径，均可一次建项、构建并预检，也可使用离线缓存。
- [示例串口命令](tooling/demo_commands.md)列出五个示例的连接方法、网络命令、外设环回接线及可能写入数据或复位的操作。
- [下载、调试与故障回放](tooling/dev_debug_toolchain.md)涵盖全包擦写范围、CLI 验收、JTAG、原厂 Dump 和 GDB。
- [原厂输入](../vendor/README.md)记录包的用途与摘要。[IDA 工具](../tools/ida/README.md)说明如何只读复核 ABI。

从仓库根执行 `python -B tools/tests/check_docs.py` 检查仓库内的 Markdown 相对链接和锚点。
