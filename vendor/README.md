# EC200A-CNHA 原厂构建输入

[工具链与擦写边界](../docs/tooling/dev_debug_toolchain.md)说明两种包的分工和校验方法。仓库直接保存下列两份原始发布包，普通 Git 克隆即可取得完整文件。无需从官网下载、解压或重打包。两份 ZIP 由厂商提供，保留包内的 Beta 软件声明，向外分发前请核对厂商许可。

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
