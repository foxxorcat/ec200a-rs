# ec200a-rs — EC200A 纯 Rust 固件（BETA0002 / BETA0905 底座）

EC200A（ASR1803S，ARMv7-R）应用侧纯 Rust 固件工程：从 OSLO 交接进入，建立 ThreadX 任务，
跑 USB REPL 心跳，并可在收到 `BOOT` 后软进 OBM 下载模式。

当前应用 `bringup` 的**真机行为**（已在旧 `4117db09…` 镜像上验证，行为等价）：

* REPL（USB port 3）每秒输出 `pure rust alive #<n>`；
* 收到 `BOOT` 后写 `0x07C7F048 = 0x444B4E4F` → 清 cache → `ql_power_reset()` →
  打印 `DL magic set, reset to download` 并切换出下载口；
* 版本防呆：底座不是 BETA0002 / BETA0905 时不建任务、不复位，OSLO/AT 口存活。

## 工具链

* Rust **edition 2024**（workspace `resolver = "3"`；rustc ≥ 1.85，本机 1.97.1），target `armv7r-none-eabi`
* `llvm-objcopy`（LLVM 或 rustlib 自带）、python 3（`capstone` + `lzma`）
* 裸机 target 没有 `libtest`：各 crate 已把 `[lib]`/`[[bin]]` 的 test/bench/doctest target 关掉
  （`test = false` 等），因此 `cargo check --all-targets`、`cargo build --release`、`cargo test`、
  rust-analyzer 都正常；逻辑检查用 `tools/check_image.py`（由 `tools/build.ps1` 调用）。

## 快速开始

```powershell
# 前置：rust target armv7r-none-eabi、llvm-objcopy、python(带 capstone+lzma)、
#       vendor/ 下放好 BETA0001 布局参考包 + BETA0002 源包（`vendor/QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip`、`vendor/QPY_OCPU_BETA0002_EC200A_CNHA_FW.zip`；说明见该目录 `README.md`）
pwsh -File tools/build.ps1 -App bringup
```

产物在 `dist/bringup/`：

| 文件 | 说明 |
|---|---|
| `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_bringup.zip` | **刷机包**（单层布局；布局借 BETA0001，镜像 100% 取 BETA0002） |
| `..._bringup_fbf.bin` | 打补丁后的 BETA0905 FBF（9,534,100 B；仅 APP 窗口 + size/check32 变化） |
| `..._orig_roundtrip.zip` | 纯 BETA0002 回环验证包（底座/布局校验用） |
| `app.bin` / `bringup.raw.bin` / `bringup.elf` | LZMA-alone APP / 平坦镜像（0x07330000 起）/ ELF |
| `check.txt` / `verify.txt` / `verify_orig_roundtrip.txt` | 汇编·ABI 检查 / ZIP 校验 / 回环校验报告 |
| `SHA256SUMS.txt` | 上述产物哈希 |

## 结构

```
crates/ec200a-sys/    OSLO 固定地址 + extern "C" FFI（绝对地址 stub）+ 诊断保留区 0x07C7F100
crates/ec200a-rt/     link.ld（基址 0x07330000）、APP 头 3 指针、entry0/4/8、.bss 清零、
                      版本防呆（0x06B51BBC / 0x06ACB071）、panic_handler
crates/ec200a-hal/    USB port 3（TX 门控 0x06B32F54 + open/write/read）、软进下载
apps/bringup/         bring-up 应用（心跳 + BOOT 检测）
tools/                build.ps1 / lzma_alone.py / check_image.py / pack_zip.py / verify_zip.py / ida/
docs/                 memory_map.md / boot_abi.md / usb_port3.md / ql_symbols.csv
vendor/               BETA0001 布局参考包 + BETA0002 源包（gitignore，本地必备）
dist/                 构建产物（gitignore）
```

## 文档

* [`docs/memory_map.md`](docs/memory_map.md) — Flash 分区、RAM 布局、MPU 属性、保留 RAM
* [`docs/boot_abi.md`](docs/boot_abi.md) — 底座版本、LOGO 解压要求、OSLO `[+0/+4/+8]` 契约、
  软进下载 `0x07C7F048` 与 2.85 s 超时机制
* [`docs/usb_port3.md`](docs/usb_port3.md) — port 3 初始化、TX 门控、错误码、诊断块
* [`docs/ql_symbols.csv`](docs/ql_symbols.csv) — 符号表（271 项）
* [`AGENTS.md`](AGENTS.md) — 仓库工作纪律（必读）

## 底座红线

所有地址属 **BETA0002 / BETA0905**：FBF `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin`
= 9,534,100 B；OSLO = `FALCON_CP_MIFI_TX_lzma.bin` = 6,111,232 B；APP 窗口 `0x60000`；
`[0x06BF2F84] = 0x06ACB071`。BETA0001（BETA0606 FBF 9,418,516 B）只作 ZIP 布局模板，
其镜像字节禁止进入本工程；`tools/verify_zip.py` 硬拒绝 9,418,516 B 的 FBF。

## 只读归档

`../ec200a_fw/` 与 `../ec200a-rust/` 是只读逆向归档（原始/解包镜像、IDA 数据库、
分析文档、旧版 pure_app 与打包脚本），保留原样用于溯源；本仓库不依赖它们构建。
