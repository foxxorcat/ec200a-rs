# EC200A-CNHA 原厂固件与工具下载

以下下载地址来自[移远 EC200A 系列产品页](https://www.quectel.com.cn/product/ec200a-series)。如直链失效，请回到该页按型号和版本查找。公开源码版不分发厂商文件，下载链接和本项目双许可均不授予再分发权。两份固件包内的 `Quectel_Disclaimer_for_Software_BETA_Version.pdf` 限功能验证，禁止用于批量生产。

## 固件包

打包需要下列两份 ZIP，均按原文件名放在 `vendor/`，不要解压或重打包。字节数和[摘要](#校验原包)来自已验证的本地原件。请核对实际下载文件，摘要不同即停止。

| 原厂 ZIP | 字节数 | 构建用途 |
|---|---:|---|
| [QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip](https://www.quectel.com.cn/wp-content/uploads/2026/03/QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip) | 32,336,134 | 唯一的底座镜像来源，含 BETA0905 FBF（9,534,100 B）和 OSLO（6,111,232 B） |
| [QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip](https://developer.quectel.com/wp-content/uploads/2024/09/QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip) | 16,743,860 | 仅提供 ZIP 路径和压缩方式，禁止将其中的 BETA0606 镜像打进刷机包 |

[打包](../tools/pack_zip.py)和[校验](../tools/verify_zip.py)默认读取这两个文件。[主机预检](../tools/ec200a-cli/src/flash/plan.rs)还校验 BETA0002 原包的 SHA-256。请将生成物放在 `dist/`，不要覆盖本目录中的原件。

## 校验原包

在仓库根执行 `Get-FileHash -Algorithm SHA256 -Path vendor/*.zip`，按文件名核对完整摘要。

```text
499b1170c77c4bc19a9f7b4e0e8b866d848132c3ebcbf66880163ee7c6193a42  QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip
98e13a8feb52ff34896277ff57b6d9cafad404cd3b3561faa56a68645961b4a0  QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip
```

## 主机工具

| 厂商下载 | 用途和验证范围 |
|---|---|
| [QPYcom_V4.2.0.zip](https://www.quectel.com.cn/wp-content/uploads/2026/03/QPYcom_V4.2.0.zip) | Windows 版。`ec200a-cli flash` 及其 `--dry-run` 需要其中的 `exes/blf_tools/SWDConsole.exe`。将该文件放到 `tools/swdconsole/`，核对[工具链 §1.1](../docs/tooling/dev_debug_toolchain.md#11-本机引擎和实际参数) 的版本和 SHA-256。该摘要仅针对 EXE |
| [QPYcom_Ununtu24.zip](https://www.quectel.com.cn/wp-content/uploads/2026/11/QPYcom_Ununtu24.zip) | 按厂商链接保留文件名拼写，供查阅。当前 CLI 的下载和串口工作流只在 Windows 验证，未验证此包 |
| [QFlash_V7.4_CN.zip](https://developer.quectel.com/wp-content/uploads/2024/09/QFlash_V7.4_CN.zip) | 可选的厂商图形化工具。构建、打包和 CLI 预检不依赖 QFlash。使用前先确认[全包擦写与恢复条件](../docs/tooling/dev_debug_toolchain.md) |
