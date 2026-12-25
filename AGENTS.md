# AGENTS.md — EC200A Rust 固件仓库工作纪律

本仓库是 EC200A（ASR1803S，ARMv7-R）纯 Rust 固件工程。**所有在本仓库工作的 agent / 开发者
都必须遵守以下 5 条铁律**，以及目录与底座约定。

## 5 条铁律

1. **禁止根目录散落过程文档。**
   仓库根目录只允许：`AGENTS.md`、`README.md`、`Cargo.toml`、`Cargo.lock`、`.gitignore`、
   `.cargo/`、`crates/`、`apps/`、`tools/`、`docs/`、`vendor/`、`dist/`。
   调研笔记、实验记录、临时报告一律不要放根目录；需要长期保留的结论写进 `docs/` 对应主题文件。

2. **禁止数字前缀临时脚本。**
   不要新增 `17_xxx.py`、`18_xxx.py` 这类序号脚本或一次性脚本。工具一律用有语义的名字放进
   `tools/`（如 `pack_zip.py`、`verify_zip.py`、`check_image.py`、`lzma_alone.py`）；
   一次性试验放 `tools/scratch/`（已 gitignore），用完即弃。

3. **构建产物只进 `dist/`。**
   `cargo build` 产物在 `target/`（gitignore）；`build.ps1` 的 ELF 副本、`*.raw.bin`、`app.bin`、
   `*_fbf.bin`、`*.zip`、`check.txt`、`layout*.txt`、`verify*.txt`、`SHA256SUMS.txt`
   全部只写 `dist/<App>/`。不要把二进制、ZIP、报告提交到仓库，也不要写到仓库外。

4. **文档原地更新，不堆勘误。**
   `docs/` 里的文档只保留**当前最终事实**：发现错误就直接改正文（连同表格/数字/哈希），
   不要追加 "勘误/更正/历史记录/旧版本" 之类的段落或作废表格。过时内容直接删除；
   需要考古请查只读归档（见下）。

5. **每次改代码必须通过 `tools/build.ps1`。**
   任何对 `crates/`、`apps/`、`tools/`、`Cargo.toml`、链接脚本的改动，提交前必须运行：

   ```powershell
   pwsh -File tools/build.ps1 -App bringup
   ```

   要求 `check.txt`（汇编/ABI/镜像检查）、`verify.txt`（ZIP 校验）、
   `verify_orig_roundtrip.txt`（BETA0002 底座回环）**全部 PASS**，否则不得提交/交付。
   只改 `docs/` 时可跳过，但要在提交说明里注明。

## 目录结构

```
Cargo.toml                  workspace（crates/* + apps/*）
.cargo/config.toml          默认 target = armv7r-none-eabi
crates/ec200a-sys/          OSLO 固定地址常量 + extern "C" FFI 声明（+ 绝对地址 stub）+ 诊断保留区
crates/ec200a-rt/           link.ld（基址 0x07330000）、APP 头 3 指针、entry0/4/8、.bss 清零、
                            版本防呆（0x06B51BBC / 0x06ACB071）、panic_handler
crates/ec200a-hal/          USB port 3（TX 门控 0x06B32F54 + open/write/read）、软进下载
                            （0x07C7F048=0x444B4E4F + cache flush + reset）
apps/bringup/               bring-up 应用：每秒 "pure rust alive #<n>"，收到 "BOOT" 进下载
tools/build.ps1             唯一构建入口（cargo → llvm-objcopy → LZMA → check → pack → verify）
tools/lzma_alone.py         raw → LZMA-alone app.bin
tools/check_image.py        汇编/ABI/镜像核对（Capstone + nm；含 LZMA 头校验）
tools/pack_zip.py           生成单层 ZIP（布局借 BETA0001，镜像 100% 取 BETA0002）
tools/verify_zip.py         ZIP 校验（硬断言 FBF == 9,534,100 B）
tools/ida/                  只读 IDA MCP 辅助脚本（不参与构建；见其 README）
docs/                       memory_map.md / boot_abi.md / usb_port3.md / ql_symbols.csv
vendor/                     BETA0001 布局参考包 + BETA0002 源包（gitignore；本地必备）
dist/<App>/                 构建产物（gitignore）
```

## 底座版本（铁律之外的第二条红线）

* 本仓库所有地址/镜像属 **BETA0002 / BETA0905**：FBF `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin`
  = **9,534,100 B**，OSLO `FALCON_CP_MIFI_TX_lzma.bin` = **6,111,232 B**，APP 窗口 `0x60000`，
  resolver 槽 `[0x06BF2F84] = 0x06ACB071`。
* `vendor/QPY_OCPU_BETA0001_EC200A_CNHA_FW.zip`（FBF **BETA0606** 9,418,516 B / OSLO 6,021,120 B）
  **只作为单层 ZIP 布局/压缩模板**，禁止取其任何镜像字节。`tools/verify_zip.py` 会硬拒绝 9,418,516 B 的 FBF。
* 改 `ec200a-sys` 地址前，必须先在归档的 BETA0905 反汇编里核对（`docs/ql_symbols.csv` 为准）。

## 只读逆向归档（不要修改/删除）

`../ec200a_fw/` 与 `../ec200a-rust/` 是只读逆向归档：原始/解包镜像、IDA 数据库
（`decomp/app.dec.i64`、`oslo/oslo_p*.bin.i64`）、分析文档、旧版 pure_app 与打包脚本。
它们保留原样用于溯源；**不要在其中新增/修改/删除文件**，也不要把归档路径写进本仓库的
构建脚本（`tools/` 只读 `vendor/`）。

## 约定

* **工具链 / edition**：Rust **edition 2024**（workspace `resolver = "3"`；需 rustc ≥ 1.85，本机 1.97.1）。
  裸机 target `armv7r-none-eabi` 没有 `libtest`/`std`，所以每个 crate 的 `[lib]`/`[[bin]]` 都显式
  `test = false`（lib 另有 `doctest = false`、`bench = false`）——**不要删掉这些字段**，否则
  `cargo check --all-targets` / rust-analyzer 会报 `can't find crate for test`。
  `cargo check --all-targets`、`cargo build --release`、`cargo test` 都应静默成功；逻辑验证不靠
  `cargo test`，而是 `tools/check_image.py` + ZIP 校验（由 `tools/build.ps1` 串起）。
  edition 2024 写法：`unsafe fn` 内的 unsafe 操作也要显式 `unsafe { }` 块；`extern` 块写 `unsafe extern`；
  属性写 `#[unsafe(no_mangle)]` / `#[unsafe(link_section = ...)]` / `#[unsafe(naked)]`。
* **文档**：`docs/memory_map.md`（Flash/RAM/MPU）、`docs/boot_abi.md`（LOGO 解压、OSLO 交接、
  软进下载与 2.85 s 超时）、`docs/usb_port3.md`（port 3、TX 门控、错误码、诊断块）、
  `docs/ql_symbols.csv`（符号表）。新事实写进对应主题文件并原地更新。
* **代码**：`unsafe` 只出现在 `ec200a-sys`/`ec200a-rt`/`ec200a-hal` 的硬件/ABI 边界；
  `apps/*` 只调用 HAL 封装。`#![no_std]`、无 `alloc`、`panic = abort`。
* **ABI 常量单一来源**：地址只在 `crates/ec200a-sys/src/addr.rs` 定义；`tools/check_image.py`
  保留一份独立期望表用于交叉核对（两者必须一致）。
* **产物命名**：`dist/<App>/EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_<App>.zip`（刷机包）、
  `..._<App>_fbf.bin`、`..._orig_roundtrip.zip`（纯 BETA0002 底座回环验证包）、
  `app.bin`、`<App>.raw.bin`、`<App>.elf`、`check.txt`、`layout*.txt`、`verify*.txt`、`SHA256SUMS.txt`。
* **Git**：提交前 `git status` 应干净（`target/`、`dist/`、`vendor/`、`tools/scratch/` 已忽略）；
  提交说明写清改动点与 `build.ps1` 结果。不要提交二进制/ZIP。
