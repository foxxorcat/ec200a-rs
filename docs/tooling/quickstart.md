# 5 分钟新建独立项目

适用于 EC200A-CNHA 的 BETA0905 底座。在 Windows、Linux 或 macOS 上准备好 [Rust 和 Python](../../README.md#快速开始)。Windows 使用 `python`，Linux 和 macOS 使用 `python3`，也可以用 `EC200A_PYTHON` 指定已安装 Capstone 和 lzma 的解释器。以下构建与预检命令不需要模组。**实际下载仅支持 Windows。**

## 1. 新建、构建并预检

选择以下一种方式，目标目录必须尚不存在。

### 推荐直接安装 CLI

在 SDK 仓库外执行，确认 Cargo 的二进制目录已加入 PATH。无需手动克隆或保留 SDK 工作树。

```text
cargo install --git https://github.com/foxxorcat/ec200a-rs.git --locked ec200a-cli
ec200a-cli init ./my-board --name my-board
cd my-board
ec200a-cli doctor
```

安装版默认生成 Git 依赖。`doctor` 显示 `standalone` 和数据目录。可在首次使用前设置 `EC200A_HOME`，建议使用绝对路径。默认位置和脚本校验方式见[工具链说明](dev_debug_toolchain.md#sdk-mode)。

### 仓内开发 SDK

```text
git clone https://github.com/foxxorcat/ec200a-rs.git
cd ec200a-rs
cargo ec200a init ../my-board --name my-board
cargo --offline ec200a doctor
```

留在 SDK 根目录。`doctor` 显示 `repo`。开发版直接使用仓内脚本和 `vendor/`，应用通过 `path` 引用相邻 SDK，便于联调。安装版也可用 `ec200a-cli --sdk-root ../ec200a-rs doctor` 显式选择仓库。

两条路径的 `init` 都会按需联网补充工具链和 Cargo 缓存，下载并核对[厂商材料](../../vendor/README.md)，再生成工程、编译并预检。省略工程目录时只准备本机环境。已有正确输入会复用，大小或摘要不符立即停止。若生成工程后预检失败，保留项目，排查后按下文重建即可。

Linux 和 macOS 会跳过 Windows 下载引擎。Windows 只想编译和预检时也可在 `init` 后加 `--no-flash-tools`，后续单独运行 `flash --dry-run` 也要加上同一选项。此模式仍需原厂固件 ZIP，仍校验镜像、包内容和擦除计划。要在 Windows 上执行真实下载，先用不带这个选项的 `ec200a-cli init`（仓内用 `cargo ec200a init`）补齐工具，再重新预检。

<a id="templates"></a>

### 选择工程模板

[核] 创建工程时，`init` 和 `new` 都接受 `--template`，省略时使用 `sync`。`init` 会准备依赖、生成工程、编译并预检。`new` 生成工程和独立锁文件并缓存目标依赖，不构建也不预检，适合 SDK 已准备好的环境。未传项目目录的 `init` 只准备 SDK，不能指定模板。

| 模板 | 适用场景 | 启动行为 |
|---|---|---|
| [`sync`](../../tools/ec200a-cli/template/main.rs) | 最小同步程序，和首页预览相同 | 打开 Port3，处理 `PING` 和软下载 |
| [`embassy`](../../tools/ec200a-cli/template/embassy.rs) | 异步串口与独立 ThreadX 任务 | 用 `#[embassy_executor::main(...)]` 启动，`WORK` 读取 4 KiB 工作线程的计数 |
| [`bringup-eth`](../../tools/ec200a-cli/template/bringup-eth/main.rs) | 新板 RMII 与电流测量 | 默认只开控制台，不拨号、不注册网卡、不写 NV、不改睡眠策略 |

仓内备齐离线缓存后，可选其中一条命令。第二条还需按[重建步骤](#3-修改后重建)对 `../board-test` 编译和预检。

```text
cargo --offline ec200a init ../async-board --template embassy --offline
cargo --offline ec200a new ../board-test --template bringup-eth
```

## 2. 编辑项目

创建时选择尚不存在的目录。省略 `--name` 时沿用目录名。包名以 ASCII 字母或下划线开头，后续可用字母、数字、下划线和连字符。目录名本身可含中文和空格。

- [模板](../../tools/ec200a-cli/template/)使用独立的 `[workspace]`、`Cargo.lock` 和 `.cargo/config.toml`，目标为 `armv7r-none-eabi`。将锁文件纳入自己的版本库，忽略 `target/` 和 `dist/`。
- 安装版默认使用 Git。仓内生成的 `Cargo.toml` 用本机绝对 `path` 依赖 `ec200a-rt` 和 `ec200a-hal`。团队共享时可改成相对路径，例如相邻仓库的 `../ec200a-rs/crates/ec200a-rt`。另行记录 SDK 提交号，Cargo 锁文件不固定本地路径的源码版本。
- [运行时构建脚本](../../crates/ec200a-rt/build.rs)导出 `ec200a.ld`。应用的 `build.rs` 只对二进制传入 `-Tec200a.ld`。保留模板的同步入口或 Embassy 入口及 Release 配置。宏会生成 `.keep` 锚点和 `rust_main` 导出，无需手写 C 入口或复制链接脚本。
- HAL 和运行时默认同步，异步项目对两者启用 `embassy`。网络、外设和控制接口直接可用，Release LTO 裁剪未使用的实现。旧项目去掉其他 SDK feature 和模板中转发它们的配置，按[更新日志](../../CHANGELOG.md)迁移 Panic 记录。工程自行限制复位、射频、写 NV 等操作的调用权限。
- 使用 RMII 时先读[被动快照与使用边界](../hal/hal_api.md#rmii)。注册可能写入持久配置。
- 在 `src/main.rs` 写业务代码。默认模板用 `#![no_std]`、固定缓冲和 [HAL prelude](../../crates/ec200a-hal/src/prelude.rs)，未安装 Rust 分配器。启动后通过 USB port 3 输出 `EC200A ready`，整行 `PING` 返回 `PONG`。整行 `BOOT` 会触发复位进入下载模式，勿用它测试连通性。

<a id="pin-sdk"></a>

### 独立托管与版本锁定

`new` 与带目录的 `init` 都接受以下选项。

- `--sdk-url URL` 指定 Git 仓库，默认 `https://github.com/foxxorcat/ec200a-rs.git`。`--sdk-tag`、`--sdk-rev`、`--sdk-branch` 三选一。仅给版本选项也会采用 Git。省略版本时按默认分支解析，应用锁文件记录实际提交。
- `--sdk-path DIR` 改用本地 SDK，与所有 Git 参数互斥。它只选择依赖源码。全局 `--sdk-root DIR` 选择仓内模式，切换脚本和原厂材料的位置。
- CLI 和应用分别锁定版本。`cargo install --locked` 使用 CLI 自己的依赖锁文件。要同时固定工具源码，安装时另加 `--rev` 或 `--tag`。例如，待 `v0.1.0` 发布后，用 `cargo install --git https://github.com/foxxorcat/ec200a-rs.git --tag v0.1.0 --locked ec200a-cli` 安装，再用 `ec200a-cli init ./my-board --sdk-tag v0.1.0` 建项。

仓内默认 `path` 便于联调 HAL。生产工程如需独立托管，可在 `v0.1.0` 标签发布后，将应用 `Cargo.toml` 的 `[dependencies]` 中两条 SDK 路径依赖替换为以下配置。两者使用同一标签。

```toml
ec200a-rt = { git = "https://github.com/foxxorcat/ec200a-rs.git", tag = "v0.1.0" }
ec200a-hal = { git = "https://github.com/foxxorcat/ec200a-rs.git", tag = "v0.1.0" }
```

异步工程在两条依赖中都保留 `features = ["embassy"]` 和原有的 `embassy-executor` 依赖。手动切换依赖时，在可联网的开发机上从应用目录运行以下命令，更新独立工程的锁文件并缓存 Git 源码。

```text
cargo fetch --target armv7r-none-eabi
```

检查并提交应用自己的 `Cargo.lock`。在其他机器上先用同一命令加 `--locked` 填充缓存，再按下文离线构建。Git 依赖只固定 Rust 源码，打包和预检还需要初始化后的 CLI 与原厂材料。建议 CLI 与 SDK 使用同一版本。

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

新工程直接选 `--template embassy`，参考[异步入口与完整串口服务](../../tools/ec200a-cli/template/embassy.rs)。迁移已有同步工程时，为 `ec200a-rt` 添加 `features = ["embassy"]`，为 HAL 增加 `"embassy"`，并在 `[dependencies]` 中添加 `embassy-executor = "=0.10.0"`，不要选择其他平台执行器。只在**独立项目目录**更新应用锁文件。依赖已缓存时可运行 `cargo generate-lockfile --offline`。异步入口写法及执行器约束见[HAL 指南](../hal/hal_api.md#embassy-异步入口)。

## 3. 修改后重建

使用安装版时，在应用根目录直接执行以下命令。省略 `--project` 时读取当前目录的 `Cargo.toml`。

```text
ec200a-cli build
ec200a-cli flash --dry-run
ec200a-cli size --call-graph --top 5
```

使用源码版时，在 SDK 根目录执行以下命令。

```text
cargo --offline ec200a flash --project ../my-board --build --dry-run
```

成功时应看到 `BUILD PASS  app=my-board` 和 `DRY RUN PASS app=my-board`。前者包含 ARM Release 编译、镜像检查、压缩、打包和回环，后者额外核对摘要、原厂内容、FBF、BLF 和暂存目录，随后在 USB 枚举前退出。

默认构建输出只显示摘要，`-v` 或 `--verbose` 可实时查看子进程日志。AI 代理可在独立项目目录直接运行以下离线命令。

```text
ec200a-cli build --json
ec200a-cli size --call-graph --top 1 --json
ec200a-cli flash --dry-run --json
```

批量运行时，PowerShell 用 `$env:EC200A_OUTPUT = 'json'`，Unix shell 用 `export EC200A_OUTPUT=json`。显式 `--json` 或 `-v` 优先。设为 `compact` 可恢复默认。只解析 stdout 并检查退出码。失败时先看 `stage` 和 `failed_checks`，需要上下文再查看 `stderr_tail` 和 `log_path`。详见[输出协议](dev_debug_toolchain.md#cli-output)。`--json` 不会自动加 `--dry-run`。

本地工具缺失时先跑 `doctor`。已有 ELF 可直接用 `size` 比较不同实现的内存代价。两个命令都支持 `--json`。详见[环境与内存诊断](dev_debug_toolchain.md#diagnostics)。

```text
cargo --offline ec200a doctor
cargo --offline ec200a size --project ../my-board --top 5 --stack-warn 1024
```

`size` 默认不重建。源代码有改动时可加 `--build`。结果中的剩余空间是 APP 地址窗口扣除静态占用后的值。单帧只统计能识别的入口指令。加 `--call-graph` 查看最深直接调用链，或加 `--call-graph --entry rust_main` 聚焦主线程。分配任务栈时还须考虑间接调用、底座和中断用栈。

检查项目下 `dist/my-board/` 中的三份报告。

| 文件 | 通过条件 |
|---|---|
| `check.txt` | 通用 ABI、软下载路径、LZMA、IRQ1 和 SDK1 零分配及无 WFE/WFI 检查均通过 |
| `verify.txt` | ZIP 内容、APP 窗口、FBF 大小和描述符通过 |
| `verify_orig_roundtrip.txt` | BETA0002 原厂镜像回环通过 |

### 可选的同底座差分预检

[核] 保留两次已通过构建检查的单层 QFlash ZIP，按旧版、新版顺序指定输入。`diff` 需要本机有权使用的官方 `adiff` 可执行文件，可通过 `--tool` 或 `EC200A_FOTA_TOOL` 指定。`doctor` 只检查该可选路径，缺失不阻断构建。已有差分包可直接从 `inspect` 开始。仓内将 `ec200a-cli` 换成 `cargo --offline ec200a`。

```text
ec200a-cli fota diff --old old.zip --new new.zip --out dist/dfota --tool <adiff.exe>
ec200a-cli fota inspect --pkg dist/dfota/package.bin --manifest dist/dfota/manifest.json --json
ec200a-cli fota push --pkg dist/dfota/package.bin --dry-run
```

[核] 以上命令不访问设备。`push --dry-run` 模拟专用 A/B 探针，普通模板没有该协议。`ec200a-cli fota serve --pkg dist/dfota/package.bin` 默认在 `127.0.0.1:8080` 提供只读 `/package.bin` 和 `/manifest.json`。[推] 仅在可信本机或隔离网络使用，独立认证发布清单。厂商程序、完整 ZIP 和差分包均留在本地。[未] 新 CLI 的实机推送与断电恢复。真实写入会覆盖暂存文件、提交持久化升级并复位，先阅读[三次确认和失败处置](dev_debug_toolchain.md#fota-cli)。

<a id="bringup-eth"></a>

## 新板首次检查与 D2 测流

[核] 下面是 `bringup-eth` 的命令契约。[未] 模板尚未上板。请先核对 [RMII 接线和电源域](../abi/eth_pm_abi.md#rmii-pins)。一次发送一条完整命令，等待回包。出现错误就停止，保留现场。涉及确认的命令须等提示出现后，在 30 秒内另发匹配的 `CONFIRM` 行。其他非空行、超时或损坏的命令会使旧确认失效。不要批量粘贴。

| 步骤 | REPL 命令 | 观察与副作用 |
|---|---|---|
| 1. 基础检查 | `PING`、`SYS`、`PM`、`ADC` | 核对运行状态、开关机原因、堆余量、睡眠阻塞位和 ADC0/1。先确认 ADC 输入在允许电压范围内。 |
| 2. 检查启动条件 | `ETH SNAP`、`ETH CFG` | 前者只读 RAM。后者校验两份启动配置。若关闭，先核实器件和供电再考虑第 3 步。 |
| 3. 按需更改下次启动 | `ETH ENABLE` → `ETH ENABLE CONFIRM` 或 `ETH DISABLE` → `ETH DISABLE CONFIRM` | **写 NV**。先备份配置，保证供电。不会自动复位。若启用状态改变，另行重启后回到第 2 步。 |
| 4. 只读 PHY | `ETH PROBE` | 底座和 EMAC 就绪才提交有界 MDIO 读。预期 PHYAD 0、`0000:0128`，记录 BMCR 和 BMSR。ID 不符禁止注册。 |
| 5. 建立接口 | `ETH REGISTER <mac> <ip> <mask> <gateway>` → `ETH REGISTER CONFIRM` | **注册本身也可能多次写 NV**。只在隔离网段使用本板唯一的单播 MAC（六组两位十六进制，冒号分隔）和有效 IPv4，网关须与主机同网段且地址不同。已注册时跳过。 |
| 6. 检查和选路 | `ETH STATUS`、`ETH DHCP` 或 `ETH STATIC <ip> <mask> <gateway>`，按需 `ETH DEFAULT <ipv4>` → `ETH DEFAULT CONFIRM` | 状态查询可能读清中断位或等待底座。DHCP 和静态设址无需二次确认，立即改变当前网络，先停止业务。默认出口按接口本机 IPv4 选择，会影响 4G 和全局 DNS。 |

[推] D2 测流应另开测试窗口，停用网络业务和其他负载，使用独立稳定的 VBAT 供电。断电接好串流跳线上的电流表，核对量程和峰值压降，再上电连接 USB。记录 `PM` 初值及 PHY 供电状态。

1. [核] 依次请求 `PM SLEEP_PREP` 和 `PM SLEEP_PREP CONFIRM`。模板要求 USB 在线、自动睡眠关闭、QSCLK 阻塞且无其他投票。只管理本任务创建的临时票。
2. [核] 等待拔线提示后在 10 秒内断开 USB，保持 VBAT。若 USB 仍连接，取消窗口。通过检查后开启自动睡眠、释放临时票，留出约 60 秒静默测流窗口，再尝试恢复原禁睡状态。
3. [推] 从提示起至少等 70 秒再接回 USB，用 `PM` 核对结果和策略。同步记录电流曲线。[未] D2 返回计数只能辅助观察，不能证明持续深睡、唤醒时刻或具体电流。详见[睡眠投票](../hal/hal_api.md#低功耗观测和投票)。

## 离线准备

已安装 `armv7r-none-eabi` 及 LLVM 工具、已缓存两份锁文件对应的主机与 ARM crate 时，将[原始下载材料](../../vendor/README.md#校验原包)放到同一个本地目录，如 `../downloads`。各平台都需要 BETA0002 固件 ZIP，只有 Windows 默认还要 QPYcom ZIP。已有本机输入时无需重复提供它们。

**安装版**还需要 Cargo 已缓存 SDK 的 Git 源码和对应版本。`--cache-dir` 仅提供原厂包和 Python wheel。Cargo 在断网模式下也会拒绝首次检出 `file:///` 地址。切换机器前应准备相同的 Cargo 缓存，或用 `--sdk-path` 指向本地源码。以下为两个备选命令，均从应用的父目录运行。

```text
ec200a-cli init ./my-board --offline --cache-dir ./downloads
ec200a-cli init ./my-board --offline --cache-dir ./downloads --sdk-path ./ec200a-rs
```

**仓内开发**使用以下命令。两个 `--offline` 分别约束 Cargo 启动器和 SDK 初始化。

```text
cargo --offline ec200a init ../my-board --name my-board --offline --cache-dir ../downloads
```

- Python 需有 `venv`、`pip` 和 `lzma`。已有可导入 `capstone` 和 `lzma` 的解释器时无需 wheel。否则需在缓存目录另放 Capstone 5.0.7 wheel，CLI 会在 `EC200A_HOME/venv/`（仓内为 `tools/.venv/`）内安装。Windows x64 使用下载表中固定摘要的文件，Linux 和 macOS 使用与本机匹配的二进制 wheel，离线安装不访问软件源。
- `EC200A_OBJCOPY` 与 `EC200A_NM` 可分别指定工具的完整路径。默认依次找 PATH 中的 `llvm-*`、`arm-none-eabi-*`，再找当前 Rust 工具链的 `llvm-tools`。
- 离线缺少 Rust 依赖时，在同一工具链可联网的环境运行一次 `cargo ec200a init`。若只缺厂商材料，用 `--cache-dir` 指向有权使用的**原始下载文件**，不要把下载的四项 ZIP 直接放进 `vendor/`。

## 日常使用

使用源码版时在 SDK 根执行以下命令，分别用于另建一个工程、单独构建和预检已有包。

```text
cargo --offline ec200a new ../another-board
cargo --offline ec200a build --project ../my-board
cargo --offline ec200a flash --manifest-path ../my-board/Cargo.toml --dry-run
```

安装版可直接在应用目录操作。要选择其他输出目录，构建与预检应传入相同的 `--out-dir`。内置示例 `--example` 仅限仓内模式。

```text
ec200a-cli build --out-dir dist/custom
ec200a-cli flash --out-dir dist/custom --dry-run
```

外部入口要求一个独立 Cargo 包和一个二进制目标。路径相对调用目录解析。`--project` 是 `--manifest-path` 的别名，两者都接受目录或清单。首次自选输出目录应为空，以后可由同一清单和二进制复用。`.ec200a-build` 记录归属，项目搬家后请选择新的空输出目录。请保留模板的软下载路径以通过通用检查。修改依赖后在项目内更新自己的锁文件再构建。

**以下操作需要在线设备。** `ec200a-cli monitor --timestamps --reconnect` 连接唯一 REPL，`--log ./dist/repl.log` 可追加接收日志，Ctrl+C 关闭。下载前先退出监控释放端口。

Linux 和 macOS 需要系统驱动提供可读写的串口节点。若自动识别不到 REPL，先核实 USB 接口归属，再用 `--port` 指定实际节点，例如 Linux 的 `/dev/ttyUSB3` 或 macOS 的 `/dev/cu.usbmodem123`。端口号仅为示例。不要按设备序号猜测接口。详见[主机平台与端口选择](dev_debug_toolchain.md#主机平台与端口选择)。

**Windows 真实下载会按原厂计划擦写整包。** 先核对[擦写范围、备份与恢复条件](dev_debug_toolchain.md)，再考虑使用 `ec200a-cli flash --project . --ping --monitor` 下载已预检的包。此命令会操作设备，成功后沿用 PING 句柄进入监控。失败后保留日志，不自动重试。
