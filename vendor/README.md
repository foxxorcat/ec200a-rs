# EC200A-CNHA 原厂固件与工具下载

以下下载地址来自[移远 EC200A 系列产品页](https://www.quectel.com.cn/product/ec200a-series)。如直链失效，请回到该页按型号和版本查找。公开源码版不分发厂商文件，下载链接和本项目双许可均不授予再分发权。两份固件包内的 `Quectel_Disclaimer_for_Software_BETA_Version.pdf` 限功能验证，禁止用于批量生产。

## 固件包

安装版运行 `ec200a-cli init`，参考包位于 [`EC200A_HOME`](../docs/tooling/dev_debug_toolchain.md#sdk-mode) 下的 `vendor/`。源码版在 SDK 根目录运行 `cargo ec200a init`，使用本目录。两者都调用[本地准备工具](../tools/build/vendor_inputs.py)核对大小及 SHA-256，按需下载，准备好后丢弃临时下载文件。可改用[离线缓存](../docs/tooling/quickstart.md#离线准备)。已有目标文件若不匹配，工具会停止并保留现场。不要将原始下载文件直接放到本目录。

| 输入 | 字节数 | 用途 |
|---|---:|---|
| [QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip](https://www.quectel.com.cn/wp-content/uploads/2026/03/QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip) | 16,432,105 | 官网下载的四项 ZIP。内层 `.bin` 也是 ZIP，含 BETA0905 FBF（9,534,100 B）和 OSLO（6,111,232 B） |
| `vendor/QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip` | 32,336,134 | 同名的 **SDK 本地参考包**，共 24 项。保留内外两层压缩流和内层包，重建目录、顺序及时间字段。结果与既有参考包逐字节相同，未改动 BLF、FBF 或任何镜像内容 |
| [QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip](https://developer.quectel.com/wp-content/uploads/2024/09/QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip) | 16,743,860 | 仅作布局来源。此次访问旧链接返回 HTML。构建已固定单层路径、压缩方式和 BETA0606 排除指纹，无需下载或提供旧包 |

[打包](../tools/build/pack_zip.py)、[校验](../tools/build/verify_zip.py)和[主机预检](../tools/ec200a-cli/src/flash/plan.rs)使用 SDK 本地参考包。可分别用 `--layout-ref` 和 `--ref` 对照本地 BETA0001 原件。任何情况下都不能混入 BETA0606 镜像。含厂商内容的下载包只输出到本地 `dist/`，不得提交。

Linux、macOS 自动跳过 QPYcom 和 SWDConsole。Windows 也可使用 `init --no-flash-tools`，后续 `flash --dry-run` 需同样加 `--no-flash-tools`。此选项保留固件校验，不能用于真实下载。[公开 CI](../.github/workflows/ci.yml) 仅用合成样本，不需要此处的任何下载文件。

## 校验原包

离线缓存按原名放置当前平台需要的文件，使用已含 Capstone 的解释器时可省略 [Windows x64 wheel](https://pypi.org/project/capstone/5.0.7/#files)。在 Windows 上可用 `certutil -hashfile 文件名 SHA256` 独立核对。

Linux 和 macOS 建议用 `EC200A_PYTHON` 指向已安装 Capstone 和 lzma 的 Python 3。否则需能创建 venv，pip 将按平台匹配 Capstone 5.0.7 二进制 wheel。离线模式只从指定的本地缓存查找。下表的 wheel 哈希仅对应 Windows x64，其他平台请事先从可信来源独立核验。

```text
5c1b295c6e0d04e645754d01824c1b68623af1f14d50e934b5437c290436e8bb  QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip
7f1e50c51d1c1309724e94c73b7794ef1b810c2bda75ddc73143aa935245ad47  QPYcom_V4.2.0.zip
4ab8bcb7da8f221ff45926ca168ca33e76f7237d06fbf3c10780002faa2670e1  capstone-5.0.7-py3-none-win_amd64.whl
```

以下为两项本地生成结果，最后一行仅供持有 BETA0001 原件时交叉核对。重复运行 `cargo --offline ec200a init --offline` 可重新验证前两项。

```text
98e13a8feb52ff34896277ff57b6d9cafad404cd3b3561faa56a68645961b4a0  vendor/QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip
13fc957a9d93305a51badafebbc52f7e414ba8997ddd67fc3c7b1545fa1388e3  tools/swdconsole/SWDConsole.exe
499b1170c77c4bc19a9f7b4e0e8b866d848132c3ebcbf66880163ee7c6193a42  QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip
```

## 主机工具

| 厂商下载 | 用途和验证范围 |
|---|---|
| [QPYcom_V4.2.0.zip](https://www.quectel.com.cn/wp-content/uploads/2026/03/QPYcom_V4.2.0.zip) | Windows，203,672,513 B。`init` 仅提取 `QPYcom_V4.2.0/exes/blf_tools/SWDConsole.exe`（7,515,648 B），供 [CLI 预检与下载](../docs/tooling/dev_debug_toolchain.md#11-本机引擎和实际参数)使用。`init` 和 `--dry-run` 均不启动该 EXE |
| [QPYcom_Ununtu24.zip](https://www.quectel.com.cn/wp-content/uploads/2026/11/QPYcom_Ununtu24.zip) | 按厂商链接保留文件名拼写，供查阅。当前 CLI 的下载和串口工作流只在 Windows 验证，未验证此包 |
| [QFlash_V7.4_CN.zip](https://developer.quectel.com/wp-content/uploads/2024/09/QFlash_V7.4_CN.zip) | 可选的厂商图形化工具。构建、打包和 CLI 预检不依赖 QFlash。使用前先确认[全包擦写与恢复条件](../docs/tooling/dev_debug_toolchain.md) |
