# EC200A-CNHA 原厂构建输入

[工具链与擦写边界](../docs/tooling/dev_debug_toolchain.md)说明两种包的分工和校验方法。公开源码版不分发下列文件。请将获授权的两份 ZIP 按原文件名放在本目录，不要解压或重打包。私有开发副本如已有原件，直接核对下方摘要。

- [移远原厂 BETA0002 下载地址](https://www.quectel.com.cn/wp-content/uploads/2026/03/QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip)。下表和 SHA-256 来自本项目已验证的本地原件。请核对实际下载文件，摘要不同即停止。
- BETA0001 仅作布局参考，需另从获授权的渠道取得。两包内的 `Quectel_Disclaimer_for_Software_BETA_Version.pdf` 限功能验证，禁止用于批量生产。下载地址和项目双许可均不授予厂商文件再分发权。

| 原厂 ZIP | 字节数 | 构建用途 |
|---|---:|---|
| `QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip` | 16,743,860 | 仅提供 ZIP 路径和压缩方式，禁止将其中的 BETA0606 镜像打进刷机包 |
| `QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip` | 32,336,134 | 唯一的底座镜像来源，含 BETA0905 FBF（9,534,100 B）和 OSLO（6,111,232 B） |

[打包](../tools/pack_zip.py)和[校验](../tools/verify_zip.py)默认读取这两个文件。[主机预检](../tools/ec200a-cli/src/flash/plan.rs)还校验 BETA0002 原包的 SHA-256。请将生成物放在 `dist/`，不要覆盖本目录中的原件。

## 校验原包

在仓库根执行 `Get-FileHash -Algorithm SHA256 -Path vendor/*.zip`，按文件名核对完整摘要。

```text
499b1170c77c4bc19a9f7b4e0e8b866d848132c3ebcbf66880163ee7c6193a42  QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip
98e13a8feb52ff34896277ff57b6d9cafad404cd3b3561faa56a68645961b4a0  QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip
```
