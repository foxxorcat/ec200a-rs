# ec200a-rs

[简体中文](README.md) · English

ec200a-rs is a `no_std` Rust SDK for the **EC200A-CNHA** module (ASR1803S, ARMv7-R) running the **BETA0905** firmware. It includes a hardware abstraction layer (HAL), a runtime and the `ec200a-cli` host tool. Start your 4G application with `#[ec200a_rt::entry]` and use the ThreadX kernel and cellular stack already running in the module's OSLO firmware.

> This independent, unofficial project has no affiliation with Quectel or ASR. It does not distribute vendor firmware or flashing tools. Flashing can erase data or brick the module, and wiring errors can damage hardware. Check that you have permission to use the vendor materials and proceed at your own risk.
>
> **The API is still evolving in 0.x.** Before `1.0`, testing on new boards may lead to breaking changes in public APIs, trait signatures and CLI arguments. For production projects, pin the SDK to a commit or release tag you have tested.

[Quick start](#quick-start) · [Code preview](#code-preview) · [Examples](#examples) · [Documentation](#documentation) · [Changelog](CHANGELOG.md)

## Features

| Area | Support and test coverage |
|---|---|
| Rust drivers | [Use the same peripheral with two generations of drivers](docs/hal/hal_api.md#同一实例接入两版驱动). ARM compile tests cover `embedded-hal` 1.0 and 0.2. UART1 loopback passed with `embedded-io` and `embedded-io-async` 0.7 and 0.6. |
| Embassy | The executor runs on ThreadX. Tests on the board cover timer wakeups, cross-thread `block_on` and asynchronous I/O. |
| GPIO and buses | [GPIO/EXTI, PWM0, SPI0 and UART1](docs/hal/pinout_periph.md#55-汇总接线表) passed loopback tests. I²C0 has blocking and async APIs. Timing and acknowledgements from an external device still need testing. |
| Pin ownership | UART2 hardware flow control reserves TX, RX, RTS and CTS. [Pin tokens](docs/hal/hal_api.md#pin-ownership) prevent SPI1 and PCM from using the same four pads at once. Hardware handshaking and PCM timing still need board tests. |
| PCM audio | The experimental [`audio` API](docs/hal/hal_api.md#audio) supports 8 and 16 kHz mono capture, playback and playback events. Tests are offline only. External codecs require the PCM pins and I²C0. |
| Measurement and power | Board tests cover both ADC channels, RTC timing, watchdog resets and power management sleep votes. Deep sleep current remains unmeasured. |
| 4G networking | Tested network registration, data calls, TCP, UDP (including recovery after an oversized datagram) and a TLS 1.2 client with certificate and hostname verification. |
| Cellular services | Use [`net`](docs/hal/hal_api.md#modem-services) for device and SIM identifiers, network time, SMS notifications, single-message reads and sends, and USB network status. Changing USB sharing settings requires an explicit call. |
| Storage and diagnostics | Dual-slot nonvolatile storage supports 128 B, 512 B and 1 KiB records. The [two-stage panic recorder](docs/hal/hal_api.md#nv-v2-和显式-panic-转存) writes to RAM on panic. After a warm reset the application can explicitly save the record to storage. Both stages have been tested on hardware. |
| RMII Ethernet | The [`eth` module](docs/hal/hal_api.md#rmii) provides YT8512H diagnostics and explicit network interface control. Tests are offline only. A live link still needs verification on the target board. |
| Host CLI | Create, build and check a project in one command. Check the toolchain and memory use, monitor serial output across resets, replay a dump in GDB or flash a full image on Windows. |

## Quick start

On Windows x64, Linux or macOS, install stable Rust with rustup, a host linker and 64-bit Python 3. Put `cargo` and `python` (`python3` on Linux and macOS) on `PATH`. The first two steps require no hardware.

### 1. Create a standalone project

**We recommend installing the CLI directly.** Start outside any SDK checkout and choose a new project directory. The binary includes the templates and packaging scripts. Cargo fetches the HAL and runtime from Git by default.

```text
cargo install --git https://github.com/foxxorcat/ec200a-rs.git --locked ec200a-cli
ec200a-cli init ./my-board --name my-board
cd my-board
```

**To work on the SDK itself**, use the following commands instead and stay in the repository root. The application uses local `path` dependencies so you can edit the HAL and runtime alongside it.

```text
git clone https://github.com/foxxorcat/ec200a-rs.git
cd ec200a-rs
cargo ec200a init ../my-board --name my-board
```

`init` downloads missing tools and [vendor files](vendor/README.md), generates the project, builds it and runs the preflight checks. Linux and macOS skip the Windows flashing engine. Once you see `BUILD PASS` and `DRY RUN PASS`, try changing `EC200A ready` in the application's `src/main.rs`. [Prepare the cache](docs/tooling/quickstart.md#离线准备) before going offline.

Both `init` and `new` accept [`--template`](docs/tooling/quickstart.md#templates). The default, `sync`, matches the preview below. Choose `embassy` for an async console with a ThreadX worker or `bringup-eth` for YT8512H diagnostics and a D2 current measurement window. These two templates have only been tested offline.

Commit the application's `Cargo.lock`. Pin production builds with `--sdk-rev` or, once the tag is published, `--sdk-tag v0.1.0`. In existing projects, you can replace both SDK `path` entries with `git = "https://github.com/foxxorcat/ec200a-rs.git", tag = "v0.1.0"`. See [Pinning the SDK](docs/tooling/quickstart.md#pin-sdk).

### 2. Rebuild and check your changes

Run the installed CLI in the application directory. Find the image and [check reports](docs/tooling/quickstart.md#3-修改后重建) under `dist/my-board/`. **`--dry-run` stops before any device access.**

```text
ec200a-cli doctor
ec200a-cli build
ec200a-cli flash --dry-run
ec200a-cli size --call-graph --top 5
```

From the SDK root, use `cargo --offline ec200a flash --project ../my-board --build --dry-run`. [`doctor` and `size`](docs/tooling/dev_debug_toolchain.md#diagnostics) check local prerequisites and report memory use. `size --call-graph` gives a static lower bound for direct calls. With a matching dump and ELF, use [`stacks`](docs/tooling/dev_debug_toolchain.md#stacks) to compare it with each ThreadX thread’s observed stack high-water mark.

### 3. Flash and open the serial monitor

> **The next command flashes the full package. It can overwrite the bootloader, filesystem and calibration data.** Review the [prerequisites and recovery options](docs/tooling/dev_debug_toolchain.md#13-一键刷机的实施条件), back up your data, use a stable power supply, connect only one target and close other serial tools. The vendor's beta package is for functional testing only. Its terms prohibit mass production.

This step requires Windows 10 version 1809 or later and an application on the board that already accepts `BOOT` over the USB REPL. **`--offline` restricts Cargo's network access. It does not prevent flashing.**

```text
ec200a-cli flash --ping --monitor
```

From the SDK root, use `cargo --offline ec200a flash --project ../my-board --ping --monitor`. The CLI flashes the checked package, waits for USB re-enumeration and probes the application with `PING` for up to 30 seconds. After `PING PASS`, type `PING` in the monitor and press Enter. The template replies `PONG`. Press `Ctrl+C` to exit. If the probe times out, save the logs and investigate startup before attempting another flash.

To monitor an existing application, run `ec200a-cli monitor --timestamps --reconnect`.

## Code preview

These are the first 23 lines of the [project template](tools/ec200a-cli/template/main.rs). The runtime provides `#[ec200a_rt::entry]` by default. Apply it to a function that takes no arguments and never returns.

```rust
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use ec200a_hal::{console::Console, prelude::*};

// The runtime starts this task only after checking the BETA0905 hand-off.
#[ec200a_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let Ok(mut repl) = Port3::open(p.port3) else {
        loop {
            let _ = Task::sleep_ms(1000);
        }
    };
    let _ = repl.write_all(b"EC200A ready\r\n");
    serve(repl)
}
```

`Port3::open` checks the runtime context and opens the USB serial port. It also accepts an already open port. The `serve` loop processes one command per line. Keep its explicit `BOOT` handler so you can re-enter download mode.

For concurrency, use `spawn_task!` to start a ThreadX thread or `#[embassy_executor::main(...)]` to run the async executor. See the [entry point and thread examples](docs/hal/hal_api.md#入口与线程).

## Examples

`--example` requires an SDK checkout. From the initialized repository root, run `cargo --offline ec200a build --example bringup`. Replace `bringup` with any example name below.

| Example | What it does |
|---|---|
| [bringup](examples/bringup/src/main.rs) | Starts the application and prints a heartbeat over USB serial once a second. |
| [embassy_demo](examples/embassy_demo/src/main.rs) | Schedules async tasks with Embassy timers and reports application heap usage. |
| [os_demo](examples/os_demo/src/main.rs) | Coordinates ThreadX tasks with mutexes and queues. |
| [periph_demo](examples/periph_demo/src/main.rs) | Reads the ADC and RTC, tests bus loopback and exercises the filesystem and power management. |
| [net_demo](examples/net_demo/src/main.rs) | Attempts one 4G data call at startup and demonstrates TCP, HTTPS, SMS and network diagnostics. |

Select **Quectel USB REPL Port** (port 3, `MI_20`) at 115200 baud, 8N1, no flow control. Every example except `bringup` supports `PING`. **`BOOT` resets the module into download mode.** Keep it out of connectivity tests. See [serial commands and wiring](docs/tooling/demo_commands.md).

## Roadmap and limitations

**Planned as boards and applications require (TODO)**

- Verify YT8512H power, clocking, packet transfer and routing alongside 4G on the target board. Test UART2 handshaking and SPI1 loopback. Check [audio routing](docs/abi/audio_pcm_abi.md), PCM clocks, capture and playback data, and late events after close.
- Extend call event handling, SIM detection and SMS storage selection.
- The development branch includes [host tools for official differential updates](docs/tooling/dev_debug_toolchain.md#fota-cli) and a [HAL API for local submission](docs/hal/hal_api.md#fota). An [A to B board test](docs/abi/fota_abi.md#ab-board) confirmed the version change and retention of one NV record. Live transfers with the new CLI, APP-only writes, retention of all user data and recovery after power loss remain unverified.

**Out of scope (Won't-Do)**

- UART0 belongs to the firmware debugger and I²C1 pins serve the radio. Neither is available as a general-purpose peripheral. The HAL omits RTC alarms and hardware version queries because the firmware only provides stubs.
- The HAL excludes bindings to the vendor's C HTTP and MQTT clients and direct NOR flash writes for self-updates. PCG32 is deterministic, so it does not implement `CryptoRng`. Never use it to generate keys.

The [HAL roadmap](docs/hal/roadmap_and_gaps.md#qpy-gaps) explains the evidence, pin conflicts and remaining tests.

## Development and testing

[ec200a-sys](crates/ec200a-sys/) binds the firmware ABI, [ec200a-rt](crates/ec200a-rt/) provides the runtime and [ec200a-hal](crates/ec200a-hal/) exposes peripherals and networking. All three are `no_std` and use no `alloc`. The [entry macro](crates/ec200a-macros/) runs on the host at compile time. Of the [examples](examples/), only `embassy_demo` installs an application allocator. The CLI and offline test tools live in [tools/](tools/README.md).

Install the `armv7r-none-eabi` Rust target and cache dependencies before running the [public checks](.github/workflows/ci.yml) offline. They require no vendor package or private dump. For the full CLI suite, append `-- --include-ignored` to the `cargo test` command. Those extra tests require local firmware, artifacts for all five examples, a matching dump and ELF, and `arm-none-eabi-gdb` and `arm-none-eabi-readelf` on `PATH`. See the [HAL guide](docs/hal/hal_api.md) and [repository conventions](AGENTS.md).

```text
cargo clippy --workspace --all-targets --offline --locked -- -D warnings
cargo test --manifest-path tools/ec200a-cli/Cargo.toml --target host-tuple --offline --locked
python -B tools/tests/test_hal.py
python -B tools/tests/test_vendor_inputs.py
python -B tools/tests/check_docs.py
```

## Documentation

[Documentation index and suggested reading order](docs/README.md) (in Chinese)

| Topic | References |
|---|---|
| Setup and debugging | [Host tools, flashing, dumps and GDB replay](docs/tooling/dev_debug_toolchain.md) · [Firmware, QPYcom, QFlash and checksums](vendor/README.md) |
| Startup and memory | [OSLO handoff and runtime](docs/abi/boot_abi.md) · [Flash and RAM layout](docs/abi/memory_map.md) · [USB port 3](docs/abi/usb_port3.md) |
| HAL | [Traits, errors, borrowing and offline tests](docs/hal/hal_api.md) |
| Peripherals | [On-chip devices and power management](docs/hal/power_and_onchip_periph.md) · [QuecPython, USB, SMS and storage](docs/abi/qpy_onchip_abi.md) · [Pinout and buses](docs/hal/pinout_periph.md) · [RMII, power management and filesystem](docs/abi/eth_pm_abi.md) · [Audio, PCM and UART2](docs/abi/audio_pcm_abi.md) |
| Networking | [Cellular signal](docs/net/cellular_abi.md) · [PDP, lwIP and async scheduling](docs/net/net_abi.md) · [TLS](docs/net/tls_abi.md) · [RNDIS, forwarding and firewall](docs/net/net_firewall_abi.md) |
| OSLO interfaces | [Capabilities](docs/abi/oslo_capabilities.md) · [Export table guide](docs/abi/oslo_exports.md) · [Export CSV](docs/abi/oslo_exports.csv) · [ql symbols](docs/abi/ql_symbols.csv) |

## License and third-party materials

Original code and documentation are available under `MIT OR Apache-2.0`. Choose the [MIT License](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE). Dependencies and third-party materials retain their own terms. See the [trust root notes](docs/net/tls_abi.md#demo-roots) for the sample certificates' provenance, MPL-2.0 notice and fingerprints.

Keep vendor ZIP files, `SWDConsole.exe` and build artifacts containing vendor images local. Do not commit them or include them in source releases. Download links do not grant redistribution rights. The beta package permits functional testing only and prohibits mass production.

## AI acknowledgements

**Gemini** and **GPT** assisted with architecture, reverse engineering and verification, implementation, and documentation review.
