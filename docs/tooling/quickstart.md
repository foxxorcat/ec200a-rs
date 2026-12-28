# 5 分钟新建独立项目

适用于 EC200A-CNHA 的 BETA0905 底座。在 Windows、Linux 或 macOS 上准备好 [Rust 和 Python](../../README.md#快速开始)，进入 SDK 根目录。Windows 使用 `python`，Linux 和 macOS 使用 `python3`，也可以用 `EC200A_PYTHON` 指定解释器。以下构建与预检命令不需要模组。**实际下载仅支持 Windows。**

## 1. 新建、构建并预检

```text
cargo ec200a init ../my-board --name my-board
```

首次会编译主机 CLI，按需联网补充工具链和 Cargo 缓存，下载并核对[厂商材料](../../vendor/README.md)。之后自动运行 `new` 与 `flash --build --dry-run`。只想配置 SDK 时运行 `cargo ec200a init`。已有正确输入会复用，大小或摘要不符立即停止，不会覆盖本地文件。若创建成功但后续检查失败，保留项目，排查后按下文重建，无需重新创建。

Linux 和 macOS 会跳过 Windows 下载引擎。Windows 只想编译和预检时也可在 `init` 后加 `--no-flash-tools`，后续单独运行 `flash --dry-run` 也要加上同一选项。此模式仍需原厂固件 ZIP，仍校验镜像、包内容和擦除计划。要在 Windows 上执行真实下载，先用不带这个选项的 `cargo ec200a init` 补齐工具，再重新预检。

## 2. 编辑项目

创建时选择尚不存在的目录。省略 `--name` 时沿用目录名。包名以 ASCII 字母或下划线开头，后续可用字母、数字、下划线和连字符。目录名本身可含中文和空格。

- [模板](../../tools/ec200a-cli/template/)使用独立的 `[workspace]`、`Cargo.lock` 和 `.cargo/config.toml`，目标为 `armv7r-none-eabi`。将锁文件纳入自己的版本库，忽略 `target/` 和 `dist/`。
- `Cargo.toml` 用本机绝对 `path` 依赖 `ec200a-rt` 和 `ec200a-hal`。团队共享时可改成相对路径，例如相邻仓库的 `../ec200a-rs/crates/ec200a-rt`。另行记录 SDK 提交号，Cargo 锁文件不固定本地路径的源码版本。
- [运行时构建脚本](../../crates/ec200a-rt/build.rs)导出 `ec200a.ld`。应用的 `build.rs` 只对二进制传入 `-Tec200a.ld`。保留模板里的 `#[ec200a_rt::entry]` 和 Release 配置。宏会生成 `.keep` 锚点和 `rust_main` 导出，无需手写 C 入口或复制链接脚本。
- 模板的 `net` feature 默认关闭，首次生成独立锁文件时已解析 HAL 的可选网络依赖。需要网络时在工程的 `[features]` 下加 `default = ["net"]`，仍可使用 `--offline --locked`。这不会启用蜂窝控制或整机电源操作。新板使用 YT8512H 时，可在 HAL 的 `features = ["periph"]` 中追加 `"eth"`，先读[被动快照与使用边界](../hal/hal_api.md#rmii)。注册可能写入持久配置。
- 在 `src/main.rs` 写业务代码。默认模板用 `#![no_std]`、固定缓冲和 [HAL prelude](../../crates/ec200a-hal/src/prelude.rs)，启用 `periph`，未安装 Rust 分配器。启动后通过 USB port 3 输出 `EC200A ready`，整行 `PING` 返回 `PONG`。整行 `BOOT` 会触发复位进入下载模式，勿用它测试连通性。

### 选择入口与并发方式

`ec200a-rt` 默认提供 `#[ec200a_rt::entry]`，无需额外配置。在[模板](../../tools/ec200a-cli/template/main.rs)的 `fn main() -> !` 中，调用 `serve(repl)` 前可以插入下面这段代码。保留 `_worker` 绑定，让线程在串口服务期间持续运行。

```rust
let _worker = spawn_task!(name = "worker", priority = 101, stack = 4096, || {
    loop {
        let _ = Task::sleep_ms(250);
    }
}).unwrap();
```

每个调用点只能启动一次。需要传入数据时用[带上下文的写法](../hal/hal_api.md#threadx-线程)。线程创建可能失败，产品代码应处理 `SpawnError`。

要改用 Embassy，可直接参考[异步入口与完整串口服务](../../tools/tests/embassy_entry.rs)。为外部项目的 `ec200a-rt` 添加 `features = ["embassy"]`，HAL 的 features 改为 `["periph", "embassy"]`，并在 `[dependencies]` 中添加 `embassy-executor = "=0.10.0"`，不要选择其他平台执行器。在**独立项目目录**运行 `cargo generate-lockfile --offline`，然后回到 SDK 目录。异步入口写法及执行器约束见[HAL 指南](../hal/hal_api.md#embassy-异步入口)。

## 3. 修改后重建

继续留在 SDK 根目录，执行以下命令。

```text
cargo --offline ec200a flash --project ../my-board --build --dry-run
```

成功时应看到 `BUILD PASS  app=my-board` 和 `DRY RUN PASS app=my-board`。前者包含 ARM Release 编译、镜像检查、压缩、打包和回环，后者额外核对摘要、原厂内容、FBF、BLF 和暂存目录，随后在 USB 枚举前退出。

检查项目下 `dist/my-board/` 中的三份报告。

| 文件 | 通过条件 |
|---|---|
| `check.txt` | 通用 ABI、软下载路径、LZMA、IRQ1 和 SDK1 零分配及无 WFE/WFI 检查均通过 |
| `verify.txt` | ZIP 内容、APP 窗口、FBF 大小和描述符通过 |
| `verify_orig_roundtrip.txt` | BETA0002 原厂镜像回环通过 |

## 离线准备

已安装 `armv7r-none-eabi` 及 LLVM 工具、已缓存两份锁文件对应的主机与 ARM crate 时，将[原始下载材料](../../vendor/README.md#校验原包)放到同一个本地目录，如 `../downloads`。各平台都需要 BETA0002 固件 ZIP，只有 Windows 默认还要 QPYcom ZIP。两个 `--offline` 分别约束 Cargo 启动器和 SDK 初始化。使用已有完整 SDK 时不需指定缓存目录。

```text
cargo --offline ec200a init ../my-board --name my-board --offline --cache-dir ../downloads
```

- Python 需有 `venv`、`pip` 和 `lzma`。已有可导入 `capstone` 和 `lzma` 的解释器时无需 wheel。否则需在缓存目录另放 Capstone 5.0.7 wheel，CLI 会在 `tools/.venv/` 内安装。Windows x64 使用下载表中固定摘要的文件，Linux 和 macOS 使用与本机匹配的二进制 wheel，离线安装不访问软件源。
- `EC200A_OBJCOPY` 与 `EC200A_NM` 可分别指定工具的完整路径。默认依次找 PATH 中的 `llvm-*`、`arm-none-eabi-*`，再找当前 Rust 工具链的 `llvm-tools`。
- 离线缺少 Rust 依赖时，在同一工具链可联网的环境运行一次 `cargo ec200a init`。若只缺厂商材料，用 `--cache-dir` 指向有权使用的**原始下载文件**，不要把下载的四项 ZIP 直接放进 `vendor/`。

## 日常使用

在 SDK 根执行以下命令，分别用于另建一个工程、单独构建和预检已有包。

```text
cargo --offline ec200a new ../another-board
cargo --offline ec200a build --project ../my-board
cargo --offline ec200a flash --manifest-path ../my-board/Cargo.toml --dry-run
```

如果在项目目录开发，可直接用 `init` 最后打印的 `ec200a-cli` 绝对路径调用（Windows 文件名为 `ec200a-cli.exe`），或将其所在目录加入 PATH。保留 SDK 目录。以下示例假定 CLI 已在 PATH 中。

```text
ec200a-cli build --manifest-path Cargo.toml --out-dir dist/custom
ec200a-cli flash --project . --out-dir dist/custom --dry-run
```

外部入口要求一个独立 Cargo 包和一个二进制目标。路径相对调用目录解析。`--project` 是 `--manifest-path` 的别名，两者都接受目录或清单。首次自选输出目录应为空，以后可由同一清单和二进制复用。`.ec200a-build` 记录归属，项目搬家后请选择新的空输出目录。请保留模板的软下载路径以通过通用检查。修改依赖后在项目内更新自己的锁文件再构建。

**以下操作需要在线设备。** `ec200a-cli monitor --timestamps --reconnect` 连接唯一 REPL，`--log ./dist/repl.log` 可追加接收日志，Ctrl+C 关闭。下载前先退出监控释放端口。

Linux 和 macOS 需要系统驱动提供可读写的串口节点。若自动识别不到 REPL，先核实 USB 接口归属，再用 `--port` 指定实际节点，例如 Linux 的 `/dev/ttyUSB3` 或 macOS 的 `/dev/cu.usbmodem123`。端口号仅为示例。不要按设备序号猜测接口。详见[主机平台与端口选择](dev_debug_toolchain.md#主机平台与端口选择)。

**Windows 真实下载会按原厂计划擦写整包。** 先核对[擦写范围、备份与恢复条件](dev_debug_toolchain.md)，再考虑使用 `ec200a-cli flash --project . --ping --monitor` 下载已预检的包。此命令会操作设备，成功后沿用 PING 句柄进入监控。失败后保留日志，不自动重试。
