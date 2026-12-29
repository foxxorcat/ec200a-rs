# 主机工具

日常操作统一从 SDK 根目录运行 `cargo ec200a`。首次使用见[独立项目指南](../docs/tooling/quickstart.md)。已准备好[离线缓存](../docs/tooling/quickstart.md#离线准备)和本地输入后，可直接构建并预检。以下命令都不访问模组。变更与迁移见[更新日志](../CHANGELOG.md)。

```text
cargo --offline ec200a doctor
cargo --offline ec200a build --app bringup
cargo --offline ec200a size --app bringup --top 5
cargo --offline ec200a flash --app bringup --dry-run
```

[`doctor`](ec200a-cli/src/doctor.rs) 只读检查工具链和本地输入。[`size`](ec200a-cli/src/size.rs) 分析 ARM ELF 静态 RAM 和单帧下界，搭配 `--call-graph` 跟踪直接调用链。两者可加 `--json`，详见[诊断说明](../docs/tooling/dev_debug_toolchain.md#diagnostics)。

| 目录 | 职责 |
|---|---|
| [ec200a-cli/](ec200a-cli/) | Windows、Linux 和 macOS 主机 CLI、独立项目模板和集成测试。[构建入口](ec200a-cli/src/build.rs)负责定位 SDK、调用 Cargo 和调度脚本。 |
| [build/](build/) | `init` 调用 [vendor_inputs.py](build/vendor_inputs.py) 准备原厂输入。Linux、macOS 自动跳过下载引擎，Windows 可指定 `--no-flash-tools`。`build` 依次执行 [压缩](build/lzma_alone.py)、[镜像与 IRQ1 检查](build/check_image.py)、[打包](build/pack_zip.py)和[独立校验](build/verify_zip.py)，包含原包回环。 |
| [tests/](tests/) | ARM 编译契约与反例、Rust 主机模拟、原厂输入测试和文档链接检查。 |
| [ida/](ida/README.md) | 独立复核 ABI 和导出表，查询本地 IDA 数据库，检查 OBM 装载参数。构建和测试均不依赖 IDA。 |

固件旧注释中的构建脚本现位于 `tools/build/`。原 PowerShell 转发入口已移除，独立项目使用 `cargo --offline ec200a build --project ../my-board`。

## 离线检查

[公开 CI](../.github/workflows/ci.yml) 在 Ubuntu 和 Windows 上检查 SDK 与主机 CLI。默认测试使用模拟输入。下述外部工程和私有回放测试需先备齐本地材料，在 `tools/ec200a-cli/` 运行 `cargo test --offline --locked -- --include-ignored`。

```text
python -B tools/tests/test_hal.py
python -B tools/tests/test_vendor_inputs.py
python -B tools/tests/check_docs.py
```

- [test_hal.py](tests/test_hal.py) 编译 [ARM 契约](tests/hal_contracts.rs)、[线程宏模拟](tests/task_host.rs)、[主机外设测试](tests/hal_host.rs)和[以太网模拟](tests/eth_host.rs)，并调用可独立运行的 [test_proxy.py](tests/test_proxy.py)。[UDP 替身](tests/udp_mock.rs)由两套主机测试共用。
- [CLI 集成测试](ec200a-cli/tests/project.rs)在仓库外构建[三种原样模板](../docs/tooling/quickstart.md#templates)，另验 [Embassy 与 ThreadX 探针](tests/embassy_entry.rs)和 [RMII 探针](tests/eth_entry.rs)。均做完整镜像检查、打包和离线预检。
- [feature_matrix.py](tests/feature_matrix.py) 对默认同步、`embassy` 两组配置执行 Clippy 与单路 Rustdoc。在 SDK 根目录运行 `python -B tools/tests/feature_matrix.py`。
- [test_industrial.py](tests/test_industrial.py) 在仓库外用 Embassy 模板构建[工业节点](tests/industrial_node.rs)，检查符号、静态工作区、独立锁文件、镜像和预检。加 `--host-only` 仅运行命令解析测试，不需要厂商材料。完整步骤见[集成探针](../docs/tooling/dev_debug_toolchain.md#industrial)。
- [test_vendor_inputs.py](tests/test_vendor_inputs.py) 默认使用临时样本。将 `EC200A_VENDOR_CACHE` 指向含[原厂下载包](../vendor/README.md)的目录可额外验证真实缓存及复用，全程禁止网络回退。
- [check_docs.py](tests/check_docs.py) 检查仓库内的 Markdown 相对链接和锚点。CLI 集成测试的工具与产物要求见[开发与测试](../README.md#开发与测试)。

`tools/.venv/`、`tools/swdconsole/` 和 `tools/scratch/` 仅供本机使用，不提交环境、厂商工具或原始日志。
