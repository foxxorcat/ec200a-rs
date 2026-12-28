# 5 分钟新建独立项目

适用于 EC200A-CNHA、BETA0002 包内的 BETA0905 和 Windows PowerShell 7。先按[首次构建](../../README.md#首次构建)备好 ARM 目标、Cargo 缓存、Python 和二进制工具。以下三步全程离线，不需要连接模组。

## 1. 从 SDK 根目录构建主机工具

```powershell
$sdk = (Get-Location).Path
cargo build --manifest-path tools/ec200a-cli/Cargo.toml --target host-tuple --release --offline --locked
$cli = Join-Path $sdk "tools/ec200a-cli/target/$(rustc --print host-tuple)/release/ec200a-cli.exe"
```

保留 SDK 目录和其中的 CLI。使用绝对路径调用它，切换工作目录后仍能定位 SDK 下的构建脚本以及自行准备的[原厂 ZIP](../../vendor/README.md) 和 [SWDConsole](dev_debug_toolchain.md)（预检也需要）。

## 2. 在仓库旁新建项目

```powershell
$project = Join-Path (Split-Path -Parent $sdk) 'my-board'
& $cli new $project --name my-board
Set-Location -LiteralPath $project
```

选择尚不存在的目录。省略 `--name` 时沿用目录名。包名以 ASCII 字母或下划线开头，后续可用字母、数字、下划线和连字符。目录名本身可含中文和空格。

- [模板](../../tools/ec200a-cli/template/)使用独立的 `[workspace]`、`Cargo.lock` 和 `.cargo/config.toml`，目标为 `armv7r-none-eabi`。将锁文件纳入自己的版本库，忽略 `target/` 和 `dist/`。
- `Cargo.toml` 用本机绝对 `path` 依赖 `ec200a-rt` 和 `ec200a-hal`。团队共享时可改成相对路径，例如相邻仓库的 `../ec200a-rs/crates/ec200a-rt`。另行记录 SDK 提交号，Cargo 锁文件不固定本地路径的源码版本。
- [运行时构建脚本](../../crates/ec200a-rt/build.rs)导出 `ec200a.ld`。应用的 `build.rs` 只对二进制传入 `-Tec200a.ld`。保留 `.keep` 锚点、`rust_main` 入口和 Release 配置，无需复制链接脚本、工具或原厂包。
- 模板的 `net` feature 默认关闭，首次生成独立锁文件时已解析 HAL 的可选网络依赖。需要网络时在工程的 `[features]` 下加 `default = ["net"]`，仍可使用 `--offline --locked`。这不会启用蜂窝控制或整机电源操作。
- 在 `src/main.rs` 写业务代码。默认模板用 `#![no_std]`、固定缓冲和 [HAL prelude](../../crates/ec200a-hal/src/prelude.rs)，启用 `periph`，未安装 Rust 分配器。启动后通过 USB port 3 输出 `EC200A ready`，整行 `PING` 返回 `PONG`。整行 `BOOT` 会触发复位进入下载模式，勿用它测试连通性。

## 3. 构建并验证完整下载包

```powershell
& $cli flash --project . --build --dry-run
```

成功时应看到 `BUILD PASS  app=my-board` 和 `DRY RUN PASS app=my-board`。前者包含 ARM Release 编译、镜像检查、压缩、打包和回环，后者额外核对摘要、原厂内容、FBF、BLF 和暂存目录，随后在 USB 枚举前退出。

检查 `dist/my-board/` 中的三份报告。

| 文件 | 通过条件 |
|---|---|
| `check.txt` | 通用 ABI、软下载路径、LZMA、IRQ1 和 SDK1 零分配及无 WFE/WFI 检查均通过 |
| `verify.txt` | ZIP 内容、APP 窗口、FBF 大小和描述符通过 |
| `verify_orig_roundtrip.txt` | BETA0002 原厂镜像回环通过 |

## 日常使用

```powershell
# 在新项目内单独构建，再对已有包做预检
& $cli build --project .
& $cli flash --manifest-path ./Cargo.toml --dry-run

# 也可直接调用 SDK 构建脚本，使用自选的独占输出目录
pwsh -NoProfile -File "$sdk/tools/build.ps1" -ManifestPath ./Cargo.toml -OutDir ./dist/custom
& $cli flash --project . --out-dir ./dist/custom --dry-run
```

外部入口要求一个独立 Cargo 包和一个二进制目标。路径相对调用目录解析。`--project` 是 `--manifest-path` 的别名，两者都接受目录或清单。首次自选输出目录应为空，以后可由同一清单和二进制复用。`.ec200a-build` 记录归属，项目搬家后请选择新的空输出目录。请保留模板的软下载路径以通过通用检查。修改依赖后在项目内更新自己的锁文件再构建。

**以下操作需要在线设备。** `& $cli monitor --timestamps --reconnect` 连接唯一 REPL，`--log ./dist/repl.log` 可追加接收日志，Ctrl+C 关闭。下载前先退出监控释放端口。

**真实下载会按原厂计划擦写整包。** 先核对[擦写范围、备份与恢复条件](dev_debug_toolchain.md)，再考虑使用 `& $cli flash --project . --ping --monitor` 下载已预检的包。此命令会操作设备，成功后沿用 PING 句柄进入监控。失败后保留日志，不自动重试。
