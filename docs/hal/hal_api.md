# ec200a-hal 接口与迁移指南

适用于 EC200A-CNHA、BETA0905 和 `armv7r-none-eabi`。[核] 表示可由源码、编译、离线测试、实板记录或链接的 ABI 证据核对。[推] 表示根据证据作出的判断。[未] 标出有待实板验证的行为。离线回归与实板记录分列，实测限于注明的 EVB、底座、接线和测试窗口。

## 选择功能和 Trait

[核] [HAL](../../crates/ec200a-hal/Cargo.toml) 和[运行时](../../crates/ec200a-rt/Cargo.toml) 都只保留一个可选 feature。新项目可直接选择[工程模板](../tooling/quickstart.md#templates)。

| 用法 | 两个依赖的配置 | 可用能力 |
|---|---|---|
| 同步 | 省略 `features` | ThreadX、控制台、片上外设、文件和 NV、PM、系统诊断、[蜂窝服务](#modem-services)、TCP/UDP、DNS、TLS、[RMII](#rmii)、[PCM 音频](#audio)和显式控制接口 |
| 同步加异步 | 两者均设 `features = ["embassy"]` | 另有执行器与时间驱动、EXTI 等待、异步串口与总线、异步套接字、TLS 和播放事件等待。参见[异步入口](#embassy-异步入口) |

[核] 旧工程需移除其他 SDK feature 和模板中转发它们的配置。需要 Rust Panic 摘要时在入口显式调用 `ec200a_rt::enable_panic_record()`。编译开关不再隔离整机控制、蜂窝恢复、USB 共享或持久化操作。产品应把这些调用集中到受授权的任务，先停业务并核实前置条件。链接驱动不会自动拨号、改 NV 或接管引脚。

[核] 两种模式都重导出 `embedded_hal` 1.0、`embedded_hal_02` 0.2.7、`embedded_io` 0.7、`embedded_io_06` 0.6 和 `rand_core` 0.10 / 0.9 / 0.6 的对应版本。异步另有 `embedded_hal_async`、`embedded_io_async` 和 `embedded_io_async_06`。同步事件队列仍用 `embassy-sync` 的临界区互斥。HAL 和运行时均为 `no_std`、零 `alloc`，沿用[锁文件](../../Cargo.lock)。Release LTO 可裁剪未引用的驱动，实际占用用 [`size`](../tooling/dev_debug_toolchain.md#diagnostics) 核对。ThreadX、lwIP 和 TLS 还会使用 OSLO 的资源。

### 同一实例接入两版驱动

[核] 已有类型直接实现以下 [0.2 Trait](../../crates/ec200a-hal/src/compat02.rs)，无须再领令牌。旧版和新版同时导入时，`delay_us`、`write` 等同名方法可能产生 `E0034`。按模块起别名并用 Trait 限定调用即可。

| 驱动 | 0.2 接口 | 与 1.0 共用的行为 |
|---|---|---|
| `Input`、`ExtiInput`、`Flex` | `digital::v2::InputPin` | 读取实际电平 |
| `Output`、`Flex` | `OutputPin`、`StatefulOutputPin`、`ToggleableOutputPin` | 共用成功写入的驱动值。未知状态不能翻转 |
| `Delay` | `DelayMs`、`DelayUs`，支持 `u8/u16/u32` | 委托 `DelayNs`，保留 tick 向上取整 |
| `Spi<Blocking>` | `Transfer<u8>`、`Write<u8>` | 原位传输复用 32 B 分片，返回传入的切片 |
| `I2c0<Blocking>` | `Read`、`Write`、`WriteRead` | 进入 FFI 前拒绝非法 7 位地址和空阶段，防止空写下溢 |

```rust
use ec200a_hal::{delay::Delay, embedded_hal::delay::DelayNs, embedded_hal_02::blocking::delay as old};

pub fn settle(delay: &mut Delay) {
    old::DelayUs::delay_us(delay, 500u16);
    DelayNs::delay_ms(delay, 5);
}
```

[核] 两版字节流 Trait 均覆盖 `Uart`、`Port3`、`TcpStream` 双向收发，以及 `UartRx` 只读和 `UartTx` 只写。叠加 `embassy` 会为异步 UART、Port3 和 `AsyncTcpStream` 增加对应异步实现。[0.6 适配](../../crates/ec200a-hal/src/io06.rs) 委托给 0.7，沿用同一错误值、短读写、EOF、等待和 `flush` 行为。`ErrorKind` 在版本间按已知种类映射，未知种类保留 `Other`。

[核] **不提供 `nb` 读写。** `embedded-hal` 0.2.7 自身依赖 `nb` 0.1.3 → 1.1.0，HAL 无直接依赖、重导出或单独的 `embedded-hal-nb` feature。UART 和 Port3 只提供现有固有接口和字节流 Trait。[串口写入口](../abi/usb_port3.md) 可能永久等待内部信号量，HAL 不增设发送任务或队列。OSLO SPI 全双工传输是同步整笔调用，没有可独立轮询的单字发送和接收接口，故不实现 `FullDuplex<u8>`。

## 入口与线程

### 同步入口

[核] `ec200a-rt` 默认导出 `#[ec200a_rt::entry]`，[独立项目模板](../../tools/ec200a-cli/template/main.rs)直接使用。原有手写入口仍可用。应用保留 `#![no_std]`、`#![no_main]` 和链接配置。以下片段只展示签名，完整镜像还要保留模板里的串口服务和显式软下载路径。

```rust
#[ec200a_rt::entry]
fn main() -> ! {
    loop {
        let _ = ec200a_hal::os::Task::sleep_ms(1000);
    }
}
```

[核] [过程宏](../../crates/ec200a-macros/src/lib.rs)只使用主机标准 `proc_macro`。函数须为私有、安全、同步、无泛型、无参数的 Rust 函数，显式返回 `!`。保留依赖名 `ec200a-rt`，每个二进制只放一个入口。宏在匿名常量内生成 `.keep` 锚点和导出名为 `rust_main` 的 C ABI 函数，丢弃一个 `usize` 参数后调用原函数。不要另写锚点或同名导出。[启动桩与版本检查](../abi/boot_abi.md)仍在业务代码之前执行，主任务栈 16 KiB、优先级 100。

[核] 在 ARM 任务入口中可用 `Port3::open(p.port3)` 获取[独占控制台](../../crates/ec200a-hal/src/console.rs)，它检查 BETA0905 resolver、CPU 模式、IRQ 和当前任务。普通收发通过 `Port3`，只有独占控制台有消耗自身的 `enter_download() -> !`。该方法会写下载标记并复位整机。先确认授权、停止新请求、排空存储与通信。裸 `Port3` 令牌不提供此方法。

[核] 五个内置示例与三套模板都使用入口宏和安全控制台。`bringup` 与 `net_demo` 采用同步入口，后者在同步驻网和拨号结束后通过 `Executor::run` 启动异步服务。其余三个示例使用下方的异步入口。四个零分配应用与三套模板都启用 `#![forbid(unsafe_code)]`。只有 [`embassy_demo` 的堆初始化](../../examples/embassy_demo/src/alloc_setup.rs) 需要把链接器保留区交给 `LlffHeap`。该包默认拒绝 `unsafe`，仅允许这一处原始内存交接，并以原子标记拒绝重复初始化。

[核] `Console::available()` 查询待收长度。`try_read(&mut buf)` 最多读取一批，空环或空缓冲返回 `Ok(0)`，负返回码和越界长度报错。两者适合需要保持原轮询周期的命令行。开口后可从不同任务调用 `ec200a_hal::console::write_all(bytes)`，它最多尝试 64 次入环，返回最后一次写入的字节数或负状态。短写时其他任务的输出可能穿插，入环成功不代表主机已收到。需要按字节流语义处理完整写入时使用 `embedded_io::Write::write_all`。

### 一次性静态槽

[核] [`ec200a_hal::StaticCell<T>`](../../crates/ec200a-hal/src/static_cell.rs) 用一次原子比较交换决定唯一拥有者。无分配、无 OS 调用、不屏蔽 IRQ。静态共享要求 `T: Send`，成功取得的 `&'static mut T` 可独占使用或转为共享引用。跨线程发布仍需满足 Rust 的线程安全要求。

```rust
use ec200a_hal::StaticCell;

static RX: StaticCell<[u8; 256]> = StaticCell::new();

fn take_rx() -> Option<&'static mut [u8; 256]> {
    RX.try_init([0; 256])
}
```

- `try_init(value)` 再次调用返回 `None` 并丢弃传入值。`init(value)` 重复调用会 panic。`try_init_with(|| value)` 仅由成功者执行构造器。槽不会复位，构造时重入同样被拒绝。
- [推] 闭包构造不保证原地初始化。大工作区优先考虑编译期静态初始化，再检查 Release ELF 的实际帧。`net_demo` 的共享状态和命令缓冲使用 `StaticCell`，更大的 `Scratch` 使用编译期初始化的 `embassy_sync::mutex::Mutex`，工作线程一次 `try_lock` 后持有到程序结束。HAL 重导出锁定版本的 `embassy_sync`。
- [核] 命令槽用 `IDLE → PENDING → BUSY → DONE → IDLE` 发布状态，仅在短临界区交接缓冲区的独占引用。数据复制、收发和唤醒都在临界区外。不要在关中断区释放可能触发 Waker 的锁。

### Embassy 异步入口

[核] 在外部工程的 `[dependencies]` 中为 `ec200a-rt` 设置 `features = ["embassy"]`，并直接声明 SDK 已用的 `embassy-executor = "=0.10.0"`，不选 `platform-*`。为 HAL 同样启用 `["embassy"]`。上游宏生成的代码会按 `::embassy_executor` 查找依赖。

```rust
#[embassy_executor::main(entry = "ec200a_rt::entry", executor = "ec200a_rt::embassy::Executor")]
async fn main(spawner: embassy_executor::Spawner) {
    spawner.spawn(console().unwrap());
}

#[embassy_executor::task]
async fn console() {
    core::future::pending::<()>().await;
}
```

[核] 这里用 `pending` 占位。可用 `new --template embassy` 生成[完整异步串口与 ThreadX 工作线程](../../tools/ec200a-cli/template/embassy.rs)。`embassy` 还重导出 `ec200a_rt::embassy::{task, Spawner}`。上游宏先生成同步 `fn main() -> !`，再交给 `entry`，不要把 `entry` 直接叠在 `async fn` 上。0.10 的 `task` 函数先返回任务令牌的 `Result`，示例在 `spawn` 之前解包。

[核] [适配器](../../crates/ec200a-rt/src/embassy/adapter.rs)在应用线程取得单例，成功初始化后才向启动闭包传入本地 `Spawner`。自动入口模式下，运行时检查取得 `Spawner` 的线程是否为执行器所有者。重复启动执行器或创建信号量失败时调用线程按秒休眠。沿用原有 5 ms 系统时基、临界区外的信号量等待与唤醒。不要混用自动入口与手动 `init/run`，也不要从其他线程取本地 `Spawner`。

### ThreadX 线程

[核] `spawn_task!` 在 HAL 默认配置下可用，也由 `os` 和 `prelude` 重导出。在已启用 IRQ 的任务上下文调用。将返回的 `Task` 保存在工作期间一直存活的变量中，从创建方丢弃句柄会请求异步删除该线程。

```rust
use ec200a_hal::prelude::*;

pub fn start_worker(period_ms: u32) -> Result<Task, SpawnError> {
    spawn_task!(name = "worker", priority = 101, stack = 4096,
        context = period_ms, |ms: u32| {
            loop {
                let _ = Task::sleep_ms(ms);
            }
        })
}
```

- 不传数据时省略 `context`，执行体写成 `|| { ... }`。任务体是独立函数，不能隐式捕获局部变量。上下文须为具体的 `Send + 'static` 类型，按值移交。调用表达式仍按 Rust 规则求值，失败时已传入的值也会被消费。
- 传入不含 NUL 的非空字符串字面量，宏补终止符。优先级 `0..=252`，数字越小越优先。栈按字节传给 OSLO，宏保守要求至少 204 B 以覆盖对齐损耗。实际应为任务体、上下文和底层调用留足栈空间。Rust 侧只使用静态槽与栈，线程对象和栈由 OSLO 分配。
- [一次性交接](../../crates/ec200a-hal/src/os/spawn.rs)以宏展开位置区分槽位，和线程名无关。配置错误返回 `InvalidConfig`，不占槽。取得槽位后先写上下文并以 Release 发布，再调用 `Task::spawn`。即使新线程先于创建函数返回，也只有一次 Acquire 能取走数据。创建失败返回 `Os(Error)` 并取回尚未交出的值。调用过创建函数后永久封槽，后续合法调用返回 `AlreadyStarted`，即使线程已退出或创建失败也一样。若线程在首次调度前就被删除，不能依赖上下文析构执行。

[核] 两种入口与线程宏均已通过离线 ARM 验证。[未] 新入口在实板上的启动、抢占时序与任务栈余量仍需单独验证。

## RNG 与熵源

**仅用于非安全用途。** [核] [Rng](../../crates/ec200a-hal/src/rng.rs) 采用独立的 16 B PCG32 状态，适合退避、抖动、可复现测试。禁止用于密钥、令牌、密码学 nonce 或 TLS。所有版本均不实现 `CryptoRng`。没有隐式系统熵、`getrandom` 或全局随机状态。

- `Rng::seed_from_u64(seed)` 或 `Rng::from_seed([u8; 16])` 可复现。`Rng::from_ticks(stream)` 只在构造时调用一次 OS 的 5 ms 系统计数，流编号取低 63 位。交接完成后在任务中使用，重启或计数回绕都可能重复。
- `next_u32`、`next_u64`、`fill_bytes(&mut [u8])` 和 `try_fill_bytes` 只需独占 `&mut self`，不调 FFI，不关 IRQ，不依赖调度或锁。最后一项的固有方法返回 `Result<(), Infallible>`。各版 `SeedableRng` 和 0.6/0.9 `RngCore`、0.10 `TryRng` / `Rng` 共享同一实例和序列。多任务各持自己的实例或由调用者同步。

显式选定种子。下例展示如何给 0.10 泛型驱动提供非安全用途的抖动数据。

```rust
use ec200a_hal::{rand_core, rng::Rng};

pub fn jitter(seed: u64) -> u32 {
    fn sample(rng: &mut impl rand_core::Rng) -> u32 {
        rng.next_u32() & 31
    }
    let mut rng = Rng::seed_from_u64(seed);
    sample(&mut rng)
}
```

### BETA0905 熵源核查

[核] 在 p4 的 IDA 副本对照 Thumb 原始指令，以 [导出表](../abi/oslo_exports.csv) 和 [名称散列脚本](../../tools/ida/export_oslo_exports.py) 复核。474 个静态项和 1 个预置项中未命中 `rand`、`ql_rand`、`os_random`、`mbedtls_hardware_poll` 等 114 个候选拼写，两个内部采集回调也没有按地址直接导出。可定位的 mbedTLS 偶入口包括 #349 `ctr_drbg_init` `0x06AC238C`、#352 `entropy_init` `0x06AC27B2`、#355 `ctr_drbg_seed` `0x06AC266C`、#378 `entropy_func` `0x06AC290E`、#379 `ctr_drbg_random` `0x06AC2772`。[TLS](../net/tls_abi.md) 在 `0x06AB0518..052C` 用 `entropy_func` 播种 CTR_DRBG，再绑定 `ctr_drbg_random`。本轮保留 TLS 原路径。

[核] 初始化反编译受 `noreturn` 误标影响。原始 `0x06AC27DE/27EE` 两次调用 `0x06AC2780`，源描述符每项 20 B。`0x06AC2888` 用 128 B 暂存采集，`entropy_func` 单次输出至多 64 B。

| 回调偶地址与调用链 | 阈值 B / strong | [核] 观察到的操作 |
|---|---|---|
| `0x06AD0058 → 0x06AC788C → 0x066695BC` | 4 / 0 | 对时间差换算，返回 4 B |
| `0x06AD00BE → 0x06AD0084 → 0x069389CC` | 32 / 1 | 按字取共享软件加法 PRNG 的结果，55 项循环状态。此段未见 TRNG 寄存器读取、互斥或 IRQ 临界区 |

[推] strong 是库中登记的属性，不能证明底层有硬件熵。共享状态未见同步，不能保证并发安全。上层还有循环和日志路径，不适合在 IRQ 关闭时调用。HAL 不调用这些内部入口，也不借用 TLS 的状态。

[未] 原厂软件源的初始种子来源、实际熵质量、外层是否另行串行化、最坏调度延迟和 ASR1803S 是否另有可用 TRNG 均未确认。未将其归为 tick 单独播种或硬件熵池。

## 外设与时间

[核] 从 `peripherals::Peripherals::take() -> Option<Peripherals>` 一次领取令牌。构造器按关联类型校验总线和引脚组合。需要稍后复用时传 `p.gpio28.reborrow()`，驱动借用结束后才能再次使用原引脚。`release()` 返回的 `Peri<'d, AnyPin>` 已擦除具体引脚类型。`PinId` 是引脚描述，不能凭编号创建独占令牌。

下表的 `M` 表示 `periph::Blocking` 或 `periph::Async`。除延时和另外注明的接口外，驱动的 `ErrorType::Error` 均为 `periph::Error`。`.code()` 保留 OSLO 或 HAL 的整数错误码，按使用的 Trait 选择 `Error::kind`。GPIO 和 SPI 无法确认细分原因时给出 `Other`。

| 类型与主要签名 | 标准接口 | 使用约束 |
|---|---|---|
| `Input::new(pin)`、`Input::with_pull(pin, Pull)`、`ExtiInput::new(pin, Pull)` | `InputPin`，EXTI 叠加 `embassy` 支持 `digital::Wait` | 电平等待读取初值、使能后复查。边沿以事件计数判断，取消或完成时注销。回调只计数并在临界区外唤醒 |
| `ExtiInput::count_edges_for(trigger, ms).await` | `Result<u32, periph::Error>`，需 `embassy` | 武装前读基线，窗口内只注册一次。任务消费回调后重使能，按回绕差返回次数 |
| `ExtiInput::count_edges_with_stats(trigger, ms).await` | `Result<gpio::EdgeStats, periph::Error>`，需 `embassy` | `edges` 为回调数，`rearms` 为成功重使能调用数，不含首次使能。截止时最后一次回调可计入且不再重使能 |
| `Output::new(pin)`、`new_with(pin, initial_high: bool)`、`set_level(bool)` | `OutputPin`、`StatefulOutputPin` | 默认低。`is_set_high` 和 `toggle` 使用最近成功设置的驱动值，实际引脚采样用输入接口 |
| `Flex::new(pin)`、`set_input(Pull)`、`set_output(bool)` | `InputPin`、`OutputPin`、`StatefulOutputPin` | 初始为输入。未切为输出时写入、驱动值未知时查询均返回 `INVALID_ARG`。切回输入会清除缓存 |
| `delay::Delay`、`try_delay_ms(u32) -> Result<(), os::Error>` | `DelayNs` 的 `delay_ns/us/ms` | 仅在 IRQ 开启的任务上下文阻塞。零延时直接返回。正值按 5 ms 向上取整并多留一个 tick 补偿相位，按回绕差值检查。Trait 无错误返回，OS 错误会 panic。纳秒参数不代表纳秒精度 |
| `os::systicks() -> u32`、`Task::sleep_ms(u32)`、`embassy_time::Timer::after_millis(u64)` | OS 计数、任务休眠和异步等待 | 系统计数为 200 Hz。执行器任务优先使用 `Timer`，不要用阻塞延时做精密时序 |
| `Spi<'d, M>::new_blocking/new_async(bus, clk_pin, mosi, miso, cs, mode, clk)` | 同步和异步 `SpiBus<u8>` | `mode: u8` 为 0…3，`clk: u8` 为 0…6 的索引，传 OSLO 时加 7。`port()`、`init_rc()` 是诊断值。独占硬件 CS。独立 GPIO 片选另用 `ExclusiveDevice` |
| `I2c0<'d, M>::new_blocking/new_async(bus, sda, I2cMode)` | 同步和异步 `I2c<SevenBitAddress>` | SCL 专用，SDA 占 GPIO35。7 位地址原样传入。同步 `probe` 会实际读一个字节，可能改变从机状态 |

[核] SPI 同步 `transfer_bytes` 和 1.0 `SpiBus::transfer` 支持收发长度不同。已完成的传输没有待排空缓冲。取消异步等待不会中止已经开始的 OSLO 调用，重配引脚前执行 `flush().await`，它会等待共享 worker 退出已取消的作业。worker 只持有静态数据，成功才向仍存活的 future 回拷结果。SPI 和 I²C 共用一个作业槽，另有一个等待者位置，更多提交者要在应用层串行化。

[核] [`spi::ExclusiveDevice::new(bus, cs, delay)`](../../crates/ec200a-hal/src/spi/device.rs) 取得整条总线、独立 `OutputPin` 与 `DelayNs`。构造先拉高，非空事务只选中一次。同步 `SpiDevice<u8>` 与 `embassy` 下的异步实现均支持 `Read`、`Write`、`Transfer`、`TransferInPlace`、`DelayNs`。跳过空读写和零延时，收发仅一侧为空时保留另一侧。全空只确认 CS 高，不提交总线作业。延时前及事务末尾排空，出错也尝试释放。`DeviceError::{Bus,Cs,BusAndCs}` 保留总线和片选错误。选中失败后也尝试复位 CS，无法保证故障引脚的实际电平。

[核] 异步取消立即尝试拉高 CS，下一笔非空事务选中前先 `flush().await`。丢弃 future 时无法报告引脚错误。取回 `into_parts()` 后重配前也要排空。在 IRQ 开启的任务上下文轮询和取消。`Delay` 的异步版本按正数向上取整至 5 ms 再加一 tick，依赖运行时定时器。[推] **SPI0 硬件 CS 脚 37 必须 NC**，见[接线约束](pinout_periph.md#soft-cs)。[未] 外部器件对截短事务、停钟和精细延时的容忍度。

[核] I²C 支持单读、单写、`write_read` 和同向连续分段。合法地址的 `transaction(addr, &mut [])` 为空操作。空读写阶段、越界地址、超限缓冲均返回 `INVALID_ARG (-22)`。多段合并与异步 worker 每个方向最多 256 B，简单同步调用直接传用户切片。读后再写需要 OSLO 不支持的方向转换，整笔操作在触碰总线前返回 `UNSUPPORTED (-95)`。`-308` 对应 `i2c::ErrorKind::Bus`，不能据此认定地址 NACK。详见[总线 ABI 与接线](pinout_periph.md)。

下面的寄存器读取只要求标准 Trait。调用方提供设备地址与寄存器号，并确认设备允许重复 START。

```rust
use ec200a_hal::embedded_hal::i2c::I2c;

fn read_reg<B: I2c>(bus: &mut B, addr: u8, reg: u8) -> Result<u8, B::Error> {
    let mut value = [0];
    bus.write_read(addr, &[reg], &mut value)?;
    Ok(value[0])
}
```

<a id="pin-ownership"></a>

### UART2 硬件流控与 SPI1 共用引脚

[核] HAL 的 [UART2](../../crates/ec200a-hal/src/uart.rs) 硬件流控需要四个引脚。将旧 `new_with_flow(..., false)` 换成 `new_blocking`，使用流控时改为以下构造。叠加 `embassy` 可换为同参数的 `new_async_with_rts_cts`。仅在主串口已从 AT 通道交接给应用时使用。

```rust
use ec200a_hal::{peripherals::PcmPins, uart::Uart};

// p 由 Peripherals::take() 取得。以下两个外设使用不同的引脚组。
let uart = Uart::new_with_rts_cts(
    p.uart2, p.gpio14, p.gpio8, p.gpio18, p.gpio19, 115_200,
)?;
let _pcm = PcmPins::reserve(p.gpio3, p.gpio4, p.gpio2, p.gpio1);
```

[核] 依次为 TX 67、RX 68、RTS 65 输入和 CTS 64 输出。流控构造遇到已开 `−2` 直接拒绝，不改 DCB、不关闭原端口。拆分后，两半均释放才结束对复用脚的借用。DTR 66 另与 UART1 RX 共脚。[未] 首次打开的握手、背压与关闭后原复用恢复见[板级核验](../abi/audio_pcm_abi.md)。

[核] [`PcmPins::reserve`](../../crates/ec200a-hal/src/peripherals.rs) 按模组脚 24…27 顺序占用 DIN、DOUT、SYNC、CLK，与 `Spi1` 共用四个令牌。使用 `reborrow()` 时保留返回值至使用结束。它不改 MFPR、不启动音轨。释放借用不会替应用排空 SPI 或 OSLO 回调。[未] 外部 PCM 时钟、数据路径及底座实际停流时间仍待验证。

<a id="audio"></a>

## PCM 整块录放与播放事件

[核] [`ec200a_hal::audio`](../../crates/ec200a-hal/src/audio.rs) 是实验性接口。先用 `audio::volume()?`、`audio::route()?` 读取底座的音量和运行时路由。`Audio::internal()` 要求已选内置编解码器。对于接 `SPK_P/N` 的板，先核对[内置通路和校准组](../abi/audio_pcm_abi.md#spk)。[核] 设置音量涉及[共享校准表和关中断等待](../abi/audio_pcm_abi.md#volume)，不提供 `set_volume`。

[推] 间歇播报可在 IRQ 开启的独立任务中，用 `playback_blocking` 打开一次，在同一条流上连续写入单声道有符号 16 位小端数据块。以下函数接收由 `Audio::internal()?` 取得的设备，提交完毕后将流交还调用者，由调用者决定何时停流。

```rust
use ec200a_hal::audio::{Audio, BlockingPlayback, Error, Rate};

fn submit<'a>(
    device: &'a mut Audio,
    blocks: &[[u8; 320]],
) -> Result<BlockingPlayback<'a>, Error> {
    let mut stream = device.playback_blocking(Rate::Hz8000)?;
    for block in blocks {
        stream.write_block(block)?;
    }
    Ok(stream)
}
```

[核] **写入成功只表示底座在调用内复制了数据。** `Drop` 请求停止，可能截断队列尾部。`#314` 先释放句柄，底座任务随后[异步回收音轨](../abi/audio_pcm_abi.md#blocking-playback)。快速重开仍可能因底座槽位或内存不足返回 `Error::OpenFailed`。HAL 无堆分配。[未] 末块出声到 D2 可安全进入的间隔需要实板测量，不能用返回值、事件或固定延时推定。

| 接口 | [核] 限制和失败行为 |
|---|---|
| `dev.playback_blocking(rate)?` | 返回 `BlockingPlayback`，不注册用户回调、不消耗事件名额，也没有事件方法。即使事件名额耗尽仍可打开。 |
| `dev.playback(rate)?`、`dev.recorder(rate)?` | 分别返回带事件的 `Playback` 和 `Recorder`。三种流均独占借用设备，同一时间全局只允许一条，重复打开返回 `Error::Busy`。均不可跨线程移动或共享。遗忘句柄不会回收槽。 |
| 两种播放流的 `write_block` | 每块 20 ms，`Rate::Hz8000` 每块 320 B，`Rate::Hz16000` 每块 640 B。拒绝奇数、半块和超长输入。只接受已核实的同步复制模式。队列满时可能无限等待，不要阻塞执行器。 |
| `Recorder::read_block` | 录音缓冲至少 `rate.block_bytes()`，每次只传入一块容量，成功返回字节数。过小则在取队列前拒绝。底座的 −1 不能区分空队列与其他错误。剩余时长 ≤20 ms 时提前拒读，避免触发底座异步自动关闭。 |
| `Playback::try_event`、`next_event().await` | 前者立即取原始事件，后者仅 `embassy` 可用。16 项静态单生产者单消费者队列，满或生产者重入时丢弃新事件。录音回调固定由底座记录日志。 |

[核] 外接时按模组顺序调用 `PcmPins::reserve(p.gpio3, p.gpio4, p.gpio2, p.gpio1)`，再调用 `Audio::external(pins, p.i2c0, p.gpio35)`。需交出静态令牌，即使失败也不归还。这样可防止 SPI1 或 I²C0 在底座仍可能使用引脚时重新接管。仅接受已有外接路由和受支持的探测结果。HAL 不探测器件、不切通路、不写音量或保存配置。

[核] [#314 不等待回调排空，#317 没有用户上下文和注销保证](../abi/audio_pcm_abi.md)。只有 `playback` 注册固定函数入口。回调核对固件、任务上下文、音轨地址与代际，不解引用传入指针，也不接收应用缓冲或闭包。关闭时先原子递增代际并切换到关闭态，再请求底座停流。在途回调退出前不允许重开。对象校验或关闭失败时保留占用。每次启动最多尝试注册播放回调 **64 次**，注册失败也消耗一次，耗尽返回 `Error::Exhausted`。无事件播放和录音从打开到关闭均保持保留态，拒绝旧回调进入，不占用这些入口。

[推] 等待事件用 Embassy 或带专用常驻信号量的 `os::block_on::block_on_static`，禁止用栈信号量 `os::block_on`。取消会清理等待槽，已取出的唤醒仍可能迟到。唤醒在临界区外执行。不要并行使用 AT、原厂音频控制或切换电源状态。[未] 实板音频质量、模拟通路、通话抢占、外部时钟和底座最终释放时间。事件不能充当排空凭证。

## 串口与网络流

[核] 同步流使用 `embedded_io::{ErrorType, Read, Write}`，异步流使用 `embedded_io_async` 对应接口。两者共用 `ErrorType`。普通 `read(&mut [u8])` 和 `write(&[u8])` 返回 `Result<usize, Error>`，允许短读短写。空切片立即返回 `Ok(0)`。需要完整发送时使用相应 Trait 的 `write_all`。

| 类型与入口 | 错误 | 语义与迁移 |
|---|---|---|
| `Uart<'d, M>::new_blocking/new_async(bus, tx, rx, baud: u32)`、`split(self)` | `periph::Error` | 整口读写，拆分后 `UartTx` 写、`UartRx` 读，最后一半释放才关闭。异步 `UartRx::read<'a>(&'a mut self, &'a mut [u8]) -> RxFuture<'a>` 同时借用接收器和缓冲区。UART2 与 AT 通道有冲突风险 |
| `Uart<Blocking>::with_timeout_ms(ms)` | `TimedUart` 实现 `embedded_io` 的 `Read/Write`，兼容 0.6 和 0.7 | 独占借用整口，所有短读写共享从借用时起的预算，按 5 ms 系统 tick 向上取整。零预算不做非空收发。超时返回 `TIMED_OUT (-110)`，两版均映射到 `TimedOut`。无法抢占单次阻塞 FFI |
| `port3::Port3::new(p.port3)`、`new_async`、`enable_async`、`release` | `periph::Error` | 包装已打开的 USB REPL。固有 `read/write` 为阻塞调用。异步用 `read_async/write_async` 或全限定 Trait。接收 future 独占借用端口，不依赖具名返回类型。`write` 返回实际入环量 |
| `net::sync::TcpStream<'a>`、`net::async_io::AsyncTcpStream<'a>` | `net::Error` | `connect(SocketAddrV4, timeout_ms)` 的 0 选 10 秒默认值。同步读写超时 `None` 无限等，`Some(0)` 单次尝试。异步 `local_addr()` 读本地地址，`shutdown_write()` 仅关闭写方向 |
| `TcpListener`、`AsyncTcpListener` | `net::Error` | `bind(SocketAddrV4)` 后调用一次 `listen(backlog: u8)`。`accept(&mut self)` 成功得到子流和 `SocketAddrV4`，子流借用监听器。异步取消等待保留监听器 |
| `UdpSocket`、`AsyncUdpSocket`、`sync::resolve_v4(&str)` | `net::Error` | 数据报用 `bind_addr/send_to/recv_from`。DNS 是同步接口。`TlsStream<'a>` 和 `AsyncTlsStream<'a>` 是字节流，独占借用 `TlsWorkspace` 并持有底层 TCP 流 |

- [核] UART 和 Port3 暂无数据时等待，非空写返回 0 时让出任务再试。环满或内部错误 `-8` 仍上报。异步 Port3 Trait 首次非空读会尝试注册，直接调用 `read_async` 时未注册可按 5 ms 回退轮询。裸 `port3::read` 为非阻塞，返回 0 表示暂时为空。启动胶水使用的 `unsafe` 自由函数与拥有令牌的 API 不可并发抢读。见 [USB 与硬件 UART](../abi/usb_port3.md)。
- [核] 网络先 `net::init()`，异步再 `net::async_io::init()`。非空 TCP 读得到 `Ok(0)` 表示 EOF。异步 `EAGAIN` 交给 reactor，`EINTR` 重试。非空发送零进度返回 `WriteZero`。`Error::Socket(errno)` 保留实际正 errno，`Error::WriteZero.code()` 的 `-5` 为 HAL 诊断值。穷举 `net::Error` 的调用点须处理新增变体。串口和 TCP 的 `flush` 只表示 HAL 无积压，无法证明线路送达或对端 ACK。
- [核] BETA0905 在 `0x0663AC54` 清除提前关闭的监听器所关联的子连接本地端口。同步和异步 `accept` 直接用生命周期约束这一顺序，保留原方法名。显式类型改写为 `TcpStream<'_>` / `AsyncTcpStream<'_>`。同一监听器一次持有一条接入流，子流释放后才能再次接入。出向 `connect` 不借用父监听器，可保存为 `'static` 流。见 [lwIP 证据](../net/net_abi.md)、[LAN](../../examples/net_demo/src/lan.rs) 与 [代理](../../examples/net_demo/src/proxy.rs)。

```rust
use ec200a_hal::{
    embedded_io_async::Read,
    net::{Error, async_io::AsyncTcpListener},
};

async fn receive_one(listener: &mut AsyncTcpListener) -> Result<usize, Error> {
    let (mut child, _peer) = listener.accept().await?;
    let mut buf = [0; 128];
    let n = Read::read(&mut child, &mut buf).await?;
    drop(child);
    Ok(n)
}
```

<a id="modem-services"></a>

### 蜂窝查询、短信和 USB 网络

[核] 这些接口复用 `net`。在 IRQ 开启的任务中调用同步查询，把可能阻塞的操作放在工作线程，参见 [`net_demo`](../../examples/net_demo/src/main.rs)。回调只入队和唤醒。应用按需取值，不在启动日志里输出设备标识、短信或 APN。

| 用途 | [核] HAL 接口与边界 |
|---|---|
| 设备及 SIM | `Modem::identifiers()` 依次读取 `imei`、`iccid`、`imsi`，每项独立返回 `Result`。仅需一项时使用原有单项方法。`Identifier` 和 `Identifiers` 均不实现 `Debug` 或 `Display`。`as_bytes()` 显式取原文，示例的 `INFO` 仍输出完整标识，仅限可信终端。 |
| LTE 信号 | `let s = modem.signal_strength()?;` 只取一次 #188 的 36 B 缓存。`s.lte_rssi_dbm()` 从字 4 提取 −111…−15 的值，若 `rsrp_dbm()` 或 `rsrq_db()` 无效、遇哨兵值或超界则返回 `None`。`sinr_raw()` 保留有符号原值。[推] RSSI 单位按 dBm 解释。[未] 数据新鲜度、跨字段一致性和物理校准。见[底座转换](../net/cellular_abi.md)。 |
| 运营商和时间 | `operator_name()?.name()` 优先长名，为空则取短名。`nitz_time()?.checked_text()` 对空缓存返回 `Ok(None)`，非法 UTF-8 或控制字符报错。读取不设 RTC，文本有效不保证网络时间新鲜。 |
| 到达通知 | `Event::sms_arrival()` 提取存储、来源和原始 `u16` 索引。`me_index()` 仅接受普通 `0x1003`、kind 0、ME 1 且索引非 `0xFFFF`。先核对 `sms::usage()?.read`，再显式 `sms::read(index)`。普通 ME 无需再减一。读取可能置已读，通知不触发读取或删除。 |
| 短信收发 | `Storage::name()` 和 `Store::name()` 分别解释事件及 CPMS，未知值保留原码。`Encoding::for_text(text)` 沿用示例的 GSM-7 / UCS2 选择，`sms::send_text(number, text, encoding)` 仍校验单段限制。发送可能计费，提交成功不代表送达，失败勿自动重发。 |
| USB 网络 | `UsbNet::snapshot()` 依次读取 `worktype` 和 `status`，两项独立报告错误。绑定状态不能证明 USB 物理连接或公网可达。单项查询仍可用。`set_worktype` 写 NV，`open` / `close` 可能改动自动拨号。三者均须由应用显式授权调用。 |

[核] `net_demo` 保留原 USBNET 命令。查询不会调用三项控制方法。[未] VoLTE、SM 索引和实际共享恢复需分开验证。见[短信和 USBNET 证据](../abi/qpy_onchip_abi.md)及[身份字段边界](../net/cellular_abi.md)。

### APN、LTE 和 UDP 数据报

[核] `net` 下的 `Modem::read_default_apn` 使用 100 B 清零暂存。调用方可用 `[0; APN_CAPACITY]` 接收最多 99 B 内容，成功返回长度并清零余部。短缓冲返回 `BufferTooSmall`，错误不修改目标。#200 会请求持久写 NVRAM，HAL 不提供普通写入口。`CellInfo::serving_cells_lte()` 和 `neighbors_lte()` 借用 1024 B 快照，按六字段身份去重并优先保留服务项。`lte()` 保留全部原始记录和未知 flag。见[蜂窝诊断](../net/cellular_abi.md)。

[核] 小栈任务可复用调用者独占的存储。原有 `Modem::cell_info()` 和 `netmgr::netstat()` 按值返回的接口保留。

| 初始存储 | 原地更新 | 结果与错误 |
|---|---|---|
| `net::cellular::CellInfo::empty()` | `modem.cell_info_into(&mut cells)` | 预清零，阻塞查询。调用失败或任一制式条数超过 10 时清空，不暴露非法长度 |
| `net::netmgr::NetStats::empty()` | `net::netmgr::netstat_into(&mut stats)` | 先核底座指纹，失败时不更新，不要把旧快照当作新数据。成功后仍须逐项检查槽位与统计结果 |

[推] 避免在紧张的同步栈上临时构造大对象。可在静态工作区或长寿命的静态任务 Future 中持有存储。跨任务使用时必须保证访问互斥。NETSTAT 的多接口采样不保证同一时刻一致。

[核] `UdpSocket` 与 `AsyncUdpSocket` 共用[整包收发](../net/net_abi.md#43-udp-收发)。发送上限 65,507 B，建议先按 1,200 B 做应用预算。只在接收成功后使用 `buf[..n]`，`n=0` 是一份真实空包。`DatagramTooLarge(n)` 在接收时表示已分块丢弃整个 n 字节包，可以继续接收。出现 `DatagramDesync` 应关闭并重新绑定，避免把残包当新包。接收使用独占句柄，不要混用裸 fd。异步就绪等待可取消，实际消费和清理之间没有挂起点。超长包仅在清理函数中使用 128 B 暂存，正常路径直接写用户切片。

[核] 2026-12-28 的 [BETA0905 外部工程实测](../net/net_abi.md#qiact-cid1) 中，`accept-demo` 在 CID 1 激活前后两次读取默认 APN 均为 5 B，100 B 目标区余部全零。两次 `CellInfo` 均为 1 条 flag 0 服务项，去重后服务 1、邻区 0。激活后，同一个同步 UDP socket 连续得到 61 B、`DatagramTooLarge(61)`（容量 16 B）、61 B，第三个响应的 ID、来源与问题均匹配。[未] 实网异步清理、真实非零 flag 邻区以及同一快照内重复服务项的板上去重效果。

### 只读系统诊断

[核] [`ec200a_hal::sys`](../../crates/ec200a-hal/src/sys.rs) 无需 feature、外设令牌或网络初始化。在 OS 交接后、IRQ 开启的任务上下文调用。查询不会触发复位、关机或写 NV。

| 接口 | [核] 返回值和限制 |
|---|---|
| `power_on_reason()`、`power_down_reason()` | `PowerOnReason`、`PowerDownReason` 分开解释 [#93 和 #94](roadmap_and_gaps.md#sys)。0 为 `Unknown(0)`，超出 1…6 的原值也保留。`raw()` 供 `periph_demo STATUS` 和既有 `Pm` 的 i32 接口使用 |
| `heap_free()` | #23 的 OSLO 共享池估算剩余字节数。0 也可能代表池不可用。无法推断最大连续块、任务栈或 Rust APP 余量。`net::tls::oslo_free_heap()` 兼容转调 |
| `firmware_version()`、`model()`、`serial_number()` | #135…137 返回 `Result<DeviceText, sys::Error>`。内部预清零 64 B，仅 `as_bytes()` 暴露有效前缀。底座失败保留 `Os(rc)`，成功但空或无尾零则拒绝。SN 属敏感标识，按需查询，类型不派生 `Debug` 或 `Display`。#140 硬件版本是空桩，不提供接口 |

[核] `accept-demo` 刷后首次 `SYS` 和一次 Rust Panic 热复位后的 `SYS` 均读到型号 `EC200A`、固件 `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905`，SN 只报告成功及 17 B。两次上电原码均为 `2 Reset`，关机原码均为 `0 Unknown(0)`。`heap_free()` 分别为 1,795,040 B 和 1,919,648 B。两次启动采样时点不同，原因码本身无法区分这两次复位，也不能从堆差值推算单项开销。

<a id="runtime-health"></a>

### 在线线程栈、共享堆与开机原因

[核] ARM 两种模式都可直接调用 [`os_diag`](../../crates/ec200a-hal/src/os_diag.rs) 和 [`pm::boot_reason`](../../crates/ec200a-hal/src/pm.rs)。在 BETA0905 完成交接后，从开启 IRQ 的普通 SVC 任务采样。四个入口均检查底座指纹，无堆分配、等锁或关中断。返回值是各自采样时的副本，跨字段、跨调用都没有一致性保证。

| 接口 | [核] 如何解读 |
|---|---|
| `os_diag::current_task_info()` | `TaskInfo` 含内核优先级 `priority`、原始状态 `state`、可回绕的调度次数 `run_count`、入口整数 `entry`、可用栈长 `stack_size` 和按实时 SP 得到的 `current_used`。另读系统创建环计数 `created_count`，不解引用环或名称。不扫描栈，适合常规采样 |
| `os_diag::current_task_stack_stats()` | `StackStats` 的大小均以字节计。除 `stack_size`、`current_used` 外，`free_bytes` 为栈底连续 `0xEF` 前缀长，`peak_used` 为栈长减前缀长。两项均为 `Option<u32>`，仅在 `measured()` 为真时有值 |
| `os_diag::heap_stats()` | `HeapStats` 提供 OSLO 共享池的 `total_bytes`、`used_bytes`、`free_bytes`、`peak_used` 和按固定池容量减峰值得到的 `min_free_bytes`。包括分配器开销。不能据此推断最大连续块、Rust APP 堆或文件系统余量 |
| `pm::boot_reason()` | [#93](../abi/eth_pm_abi.md#boot-reason) 读取整机开机或复位原因，返回 `Result<pm::BootReason, pm::SnapshotError>`。保留 `Unknown(u32)`。`WatchdogOrException` 不能细分原因，`Reset` 也不能判定发起者。**不代表 D2 唤醒源**。原有 `sys` 和 `Pm` 方法保持兼容 |

[核] `os_diag` 以 `FirmwareMismatch`、`WrongContext`、`InvalidTask`、`InvalidHeap` 区分指纹、调用上下文、线程或栈界、池或计数异常。堆采样中两次已用计数不符也会失败，不自动重试。`pm::boot_reason()` 的指纹不匹配返回 `SnapshotError::Unsupported`，不会调用 #93。

[推] 下面的示例把“余量未知”和“采样失败”分开上报。业务按各线程的最坏负载设置阈值，不能将未知余量当作安全。

```rust
use ec200a_hal::os_diag;

fn stack_margin() -> Result<Option<u32>, os_diag::Error> {
    let stats = os_diag::current_task_stack_stats()?;
    Ok(stats.free_bytes)
}
```

[核] 扫描只覆盖本线程实时 SP 以下的完整对齐字，最多 16,384 次。栈超过 64 KiB、首字节已改变或直到 SP 都没有找到变化时，保留当前占用，水位和余量均为 `None`。栈底已改变可能表示余量耗尽。采样自身和抢占保存帧也会用栈，仅移动 SP 未写入的区域、恰好写成 `0xEF` 的数据可能使峰值偏低。详见[指令与并发边界](../abi/oslo_capabilities.md#runtime-diagnostics)。

[推] 让每个 ThreadX 工作线程在低频检查点自行取样，再汇总副本。Embassy 任务共享执行器线程的栈。需要全系统名称与水位时，对已有转储使用 [`ec200a-cli stacks`](../tooling/dev_debug_toolchain.md#stacks)。[未] 新接口的板上耗时、调度抖动、峰值覆盖度及各复位源触发结果。

### 受控复位、关机和蜂窝恢复

[核] 两种模式都提供 `sys::reboot(ShutdownReady::Drained) -> !` 与 `sys::power_down(ShutdownReady::Drained) -> !`。**#92 是无参复位，#91 是关机，HAL 固定 mode 1**。两者没有可依赖的成功返回值。只请求一次，异常返回则按秒休眠等待。没有写下载标记的路径。`Drained` 由应用主动声明，不能代替排空。仅限 IRQ 开启的控制任务，先停新请求、确认 NV 读回、关闭文件与共享网络、排空通信。关机前必须具备物理重新上电条件。[未] 受控复位和模式 1 关机的实板时间线。

[核] 显式控制方法包括 `Modem::{stop_data_call_confirmed,recover_ipv4,radio_state,set_cfun}`。单一控制任务独占 CID，先处理 RNDIS 和既有 socket。#124 返回 0 后仍要回查 #126。`stop_data_call_confirmed` 超时返回 `Error::Timeout`。在恢复流程中包装为 `RecoveryError::Control(Error::Timeout)`，不继续重拨。每次恢复尝试包含一次停拨确认、退避、一次显式 IPv4 重拨及状态校验。`RecoveryPolicy` 要求 1…8 次和有限的等待参数。没有后台任务。底座调用可能阻塞，详见[蜂窝恢复契约](../net/cellular_abi.md#recovery)。[未] #123 与 #143 对冷启动配置的影响，不把它们当作临时 RAM 开关。

<a id="rmii"></a>

### RMII 以太网与 YT8512H

[核] 直接访问 [`net::eth`](../../crates/ec200a-hal/src/net/eth.rs)。限 BETA0905，先完成运行时交接。首板在普通任务、IRQ 开启、时钟稳定时从下面的读取开始。不要同时运行其他 EMAC 控制、AT 配置或电源切换任务。

```rust
use ec200a_hal::net::eth::{self, EthNetif};

fn inspect() -> Result<(eth::Snapshot, Option<eth::Phy>), eth::Error> {
    let state = eth::snapshot()?;
    if state.enable != 1 || state.init_state != 2 || state.phy == 0 {
        return Ok((state, None));
    }
    let mut eth = EthNetif::take()?;
    Ok((state, Some(eth.probe()?)))
}
```

| 操作 | [核] 调用边界与可观察结果 |
|---|---|
| `snapshot()`、`ip_config()` | 被动读取 RAM。前者先验底座指纹，再两次核对使能、MDIO、PHY、基址、初始化和注册字段。后者需要已注册，复制地址、掩码、网关和两项 DNS。快照不能锁住 OSLO 的后续变化。 |
| `EthNetif::take()`、`probe()` | 独占 HAL 句柄，丢弃时只释放令牌。每笔读前核对对象范围、双向指针、PHYAD 0、回调、EMAC 基址和时钟。向 MDIO 控制器提交读命令，不发 PHY 写命令。忙或轮询超限返回 `MdioBusy` 或 `MdioTimeout`。按序读 2、3、0、1，返回合并 ID、BMCR、BMSR。BMSR 可带锁存位。 |
| `read_interrupt_status()`、`status()` | 前者另读寄存器 `0x13`，后者调用底座诊断，区分端口、管理 UP 和缓存 link。两者都可能消费中断状态。后者可能无界等待，不能用于定期探测。 |
| `boot_config()`、`set_boot_enabled(bool)` | 前者直接检查主、备记录头、长度、CRC 和内容，绕开底座自动修复。两份均缺返回 `None`。后者是**显式 NV 写入**，回读两份，未改变返回 `false`。生效需重新启动，不主动复位。失败可能只写完一份，停止并核查。 |
| `register(mac, StaticIpv4)`、`set_static`、`set_dns`、`set_up` | 控制操作前由应用调用 `net::init()`，HAL 另查 TCP/IP 队列和网卡签名。注册前再次查 PHY，要求现场和缓存 ID 均为 `0x00000128`，拒绝无效 MAC、IP 与网关相同及重复注册。**注册本身也可能改写 NV**。静态设址会停 DHCP。禁止从 TCP/IP 回调中等待自身。 |
| `dhcp()`、`set_default(ip)` | DHCP 客户端会清旧地址，返回的地址快照不能证明续租或连通性。切换默认出口要求唯一、已启用且有链路的 ETH 或蜂窝 IPv4，会影响全局路由、DNS 和共享蜂窝连接。回读默认指针不能证明内部 AT 成功。 |

[推] 上电前核对[接线、时钟及复位条件](../abi/eth_pm_abi.md#rmii-pins)。板级自行保留脚 62 和 RMII 引脚。首次读不到就绪对象时先检查供电、启动配置和 PHYAD，禁止用注册试探。持久操作只在有备份、供电稳定且允许中断业务的维护窗口执行。[未] 当前实板样本未启用 EMAC。新板的 MDIO 时序、寄存器读清、链路、租约、掉电恢复和 4G 共存均待验证，见[验收计划](roadmap_and_gaps.md#rmii-和-phy)。

## 文件、配置与其他边界

| 入口 | 返回值与注意事项 |
|---|---|
| `Fs::new(p.fs)`、`open(&self, path: &str, OpenMode)` | `Result<File, periph::Error>`。平坦文件名，路径缓冲 96 B 含 NUL。`File` 独立持有句柄，`Drop` 关闭。自由函数和 `File::open` 仍存在，`Fs` 令牌不提供全局文件互斥 |
| `File::read/write`、`write_all`、`seek_from(offset: i32, SeekOrigin)` | `SeekOrigin::{Start, Current, End}` 替代裸整数。兼容入口 `seek(offset, whence: u8)` 只接受 0…2。无 `ftell`，调用方跟踪位置。`write_atomic` 拒绝忽略 ASCII 大小写或前导斜杠后同名的临时路径，其删除再改名回退无法保证掉电原子性 |
| `Fs::nv(&mut self, key: &str) -> Result<NvStore<'_>, nv::Error>` | `fs::nv::Error` 单独区分损坏、冲突、验证失败等。借用期间独占 `Fs`。键限 1…16 个小写 ASCII 字母、数字和下划线，仅生成 `rust_<key>_a/b` 两个 APP 槽名 |
| `NvStore::load(&self)`、`save(&mut self, data: &[u8])` | 分别得到 `Result<Option<Record>, _>` 和 `Result<Record, _>`。容量 128 B，按 `u64` 序号择优，CRC32 和写后完整回读。写入报错后先重读。`remove_corrupt_backup` 仅显式维护损坏的备用槽。见 [NV ABI](../abi/qpy_onchip_abi.md) |
| `Fs::nv_v2::<512>(key)` 或 `::<1024>` | 两档分开命名。`load(work)`、`save(work, data)`、`save_if_changed(work, data)` 使用独占的 `&mut NvWorkspace<CAP>`，`RecordV2` 带 `slot`、`sequence` 与借用工作区的 `data`。`load` 在两槽均缺失时返回 `Ok(None)` |
| `Adc::read_mv(Channel)`、`Rtc::read()`、`Wdt::start(token, seconds)` | 分别返回 `Result<u16, periph::Error>`、`Result<(DateTime, u8), rtc::Error>`、`Result<Wdt<'_>, wdt::StartError>`。RTC 设置可写系统持久配置。软件 WDT 每次启动限一次有效初始化尝试 |
| `Pm::get_vbatt() -> u32`、`power_on_reason/power_down_reason`、`sleep_lock(key)` | 电压单位 mV。原因保留 `i32` 原码。锁返回 `Result<SleepLockGuard, periph::Error>`，按作用域释放 |

[核] 仍保留若干低层名称和诊断出口。`port()` 返回 OSLO 编号，可能和模组丝印不同。`fd() -> i32`、`File::handle() -> u16`、`Task/Queue/Semaphore::handle() -> *mut u8` 无所有权转移，不能据此自行关闭或在所有者释放后使用。`Task::current()` 可能为空。OS 操作使用 `os::Error`。栈信号量版 `os::block_on` 仅适用于所有唤醒都在返回前结束的 future。网络、定时器及其他可能迟到的唤醒使用 Embassy 或 `os::block_on::block_on_static` 和线程独占的常驻信号量。锁守卫不得跨 `.await`，`WakerSlot` 在临界区外执行 Waker 回调。

<a id="fota"></a>

### 本地官方 FOTA 包（实验性）

[核] [`ec200a_hal::fota`](../../crates/ec200a-hal/src/fota.rs) 在两种模式下都是阻塞接口。只接收 FDI 根文件 `PACKAGE_PATH`（`QUEC_fota_pkg.bin`），拒绝其他名称、目录、盘符或别名。每个阶段检查 SVC、IRQ 开启、BETA0905 指纹、当前任务和厂商下载活动字节。Rust 侧零分配，底座仍会申请堆内存。详见[调用链和局限](../abi/fota_abi.md#local-fota)。

**[推] 仅用于有授权和独立恢复途径的维护窗口。** 应用先认证发布清单，核对 SKU、底座、旧 APP 身份、目标版本、受影响分区及防降级策略。长度和 SHA-256 必须来自该清单，不能直接信任随下载送来的摘要。排除前一次遗留的待处理升级，备份数据，确保供电稳定。整个操作至重启需停用其他文件写者、厂商下载任务和相关 AT 操作。模块内互斥与两次回读无法阻止外部任务在底座重开文件时替换它。

[核] 对已写完并关闭的包，校验和授权提交分成两步。以下函数只取得校验令牌，调用方可在提交前终止。

```rust
use ec200a_hal::{fota::{self, Error, Package, Verified}, fs::Fs};

fn check_local<'a, 'd>(fs: &'a mut Fs<'d>, len: u32, trusted_sha256: [u8; 32])
    -> Result<Verified<'a, 'd>, Error>
{
    let package = Package::from_trusted_manifest(len, trusted_sha256)?;
    fota::verify_package(fs, fota::PACKAGE_PATH, package)
}
```

| 阶段 | [核] API 与失败处理 |
|---|---|
| 暂存 | `Package::from_trusted_manifest` 只接受 `0x808..=0x3A0000` B 且总长为 8 的倍数。这是保守限制，物理上限不代表剩余空间。`Writer::create(&mut fs, fota::PACKAGE_PATH, package)` 截断旧文件，`write(&chunk)` 逐块追加并关闭，拒绝空块与超长块。写错后对象不可续用，丢弃不删文件。仅在确认没有待处理升级时用 `remove_package` 显式清理。 |
| 校验 | `Writer::verify()` 或 `verify_package` 核对文件长度、完整回读、SHA-256 和关闭结果后调用 #104。`Error::Verify(0x204)` 表示标识不符，`0x205` 表示旧镜像不符。因工作区回收未证实，每次启动最多实际调用一次 #104，拒绝也计入。成功返回的 `Verified` 独占借用 `Fs`，不可复制、跨线程或重复提交。 |
| 高风险提交 | 业务确认后才能调用 `fota::commit_update(verified, fota::Confirm::PersistUpdate)`。再次完整回读后才进 #105。可能在认证完成前改变持久状态。`Error::Commit(rc)` 保留原始非零结果。只要调用过 #105，即使报错也禁止在本次启动经模块重写、清理或重试。 |
| 复位与验收 | `Ok(receipt)` 只表示 #105 返回 0。应用独立确认 I/O 已排空后可显式调用 `receipt.reboot(ec200a_hal::sys::ShutdownReady::Drained)` 请求 #92。无自动复位。复位后 UPTE 持久化参数连续第 12 次失败可进入无返回等待。重启后必须独立核对底座、APP 构建标识、配置及业务健康。 |

[核] [独立 A/B 探针](../../tools/tests/fota_ab_probe/README.md)用 `VER` 区分 `FOTA-TEST-A` 与 `FOTA-TEST-B`。`NV CHECK` 回读专用 `NvStoreV2<512>` 的槽、代次与哨兵。接收、提交和复位分别确认，暂存事务失败后本次启动仅接受只读指令。两份完整 ZIP 供官方差分工具作为源、目标输入，设备接收的应是另行授权且与源版本匹配的成品差分包。

[核] 未开放 #101…#103 下载、#107 或裸 NOR 接口。可用自有传输层提供分块数据。[核] [旧板实测](../abi/fota_abi.md#ab-board)确认 A → B 提交和版本切换，专用 NV 哨兵在再次软复位后仍可读。[未] 掉电恢复、回滚及其他文件保留。参见[验收边界](roadmap_and_gaps.md#fota)。

### NV v2 和显式 Panic 转存

[核] [v2](../../crates/ec200a-hal/src/fs/nv/v2.rs) 仅接受 512 和 1,024 B。用 `NvWorkspace::new()` 在静态区常量初始化，分别占 1,074 / 2,098 B。由一个普通任务独占，避免在小栈上构造或搬动工作区。写前重扫 A/B，未知 I/O 或同序异文时拒写。独立文件保存 v1 和两档 v2，升级由应用显式读旧、写新、核对并保留旧槽。#445 仍会按原厂头分配 OSLO 堆。[核] 与 FOTA 暂存共用 FDI。内部余量查询需无期限等锁，未提供 [`Fs::space_info()`](../abi/eth_pm_abi.md#fdi-space)。[未] 物理块映射、容量余量与断电可靠性。详见[记录格式](roadmap_and_gaps.md#nv-扩容与跨复位记录)。

[核] 同一 EVB 上，`NV2` 以独立键 `accp23` 在两档空槽上各写两份不同的满载数据。下表从 `rtc::Instant` 取 #111 差值，按标称 32,768 Hz 换算。计时覆盖单次 `save` 及其内部回读，另做的逐字节 `load` 比较和同值保存不计入。

| 容量 | A 槽，序号 1 | B 槽，序号 2 | 同值 `save_if_changed` 后再读 |
|---|---:|---:|---|
| 512 B | 372 tick，11.352 ms | 482 tick，14.709 ms | 仍为 B:2，512 B 一致 |
| 1,024 B | 332 tick，10.131 ms | 519 tick，15.838 ms | 仍为 B:2，1,024 B 一致 |

[核] 四次写入的返回内容、槽、序号及独立读回全部匹配。测试未访问 `rust_ab_test`。[未] 这些单次样本不代表最坏写入延迟，未量测物理擦写次数或断电原子性。

[核] 在应用入口调用 `ec200a_rt::enable_panic_record()`，底座交接验证通过后才对本次启动启用 Rust panic 记录。默认关闭。`ec200a_rt::crash::panic_record::has_pending()` 只读检查，`Some(true)` 表示有有效待处理摘要，`None` 表示槽正忙。读写均沿用 [CRSH 保留区](../../crates/ec200a-rt/src/crash/record.rs)。没有新增保留地址，不自动安装 OSLO 钩子或发起复位。正常启动后，应用在 IRQ 开启的任务上下文按需调用以下函数。运行时只接收返回已核对数据的闭包，无需依赖 HAL。

```rust
use ec200a_hal::fs::{Fs, nv::{Error, NvWorkspace}};
use ec200a_rt::crash::panic_record::{PersistError, persist_pending};

fn archive(fs: &mut Fs<'_>, work: &mut NvWorkspace<512>)
    -> Result<Option<u32>, PersistError<Error>>
{
    let mut journal = fs.panic_journal();
    persist_pending(|bytes| journal.save_if_changed(work, bytes).map(|r| r.data))
}
```

[核] `Ok(Some(generation))` 表示完整回读匹配，RAM 已标记消费。`Ok(None)` 表示没有有效待处理摘要。`Busy`、`Storage`、`Verify`、`Changed` 均不确认消费。回调必须返回存储端的真实回读值。再次启动遇到已成功写入的相同摘要时跳过写入。首因未消费时旧钩子、`clear` 和 `write_test` 不覆盖它。`crash::record()` 仍可读已确认的黑匣子。[未] 断电、栈用尽、保留区损坏或复位打断 RAM 提交后，不能保证摘要或代次延续。

[核] [一次 Rust Panic 热复位实测](../tooling/dev_debug_toolchain.md#accept-demo)中，触发前 `PANIC CHECK` 返回 `pending=none`。复位后首次检查在 `0x07C7F200` 的 `CRSH` 内找到第 1 代 `PAN1`，将 256 B 摘要存入专用 `rflt_panic_a`（A:1），完整回读匹配后置 `consumed=1`。随后独立 `load` 核对 NV 保留的未确认副本，再次 `PANIC CHECK` 返回 `pending=none`。该版 `accept-demo` 的检查命令会转存。[工业探针](../tooling/dev_debug_toolchain.md#industrial)将只读检查与转存命令分开。

## 电源与片上外设

[核] 以下 API 均要求普通任务、IRQ 开启，包括资源析构。心跳登记和打卡只用原子指令。详见[底座指令证据、30 个 GPIO 表和 EVB 验收](power_and_onchip_periph.md)。

### 低功耗观测和投票

- [核] `Pm::power_key_pressed(&self) -> Result<bool, SnapshotError>` 先检查 BETA0905 六个指纹字，再调用 [#98](../abi/oslo_inventory.md#电源键唤醒与时钟) 一次。失配或未知值返回 `Unsupported`。`true` 表示 PMIC 任务已报告按下，`false` 表示已松开或尚未报告。轮询可能漏过短按，不能定位 D2 唤醒源。接口不注册回调，不改变默认长按关机。
- `Pm::snapshot(&self) -> Result<PmSnapshot, SnapshotError>` 严格先比对 BETA0905 的指令、地址字面量和 resolver。任一失配返回 `Unsupported`，不触碰 PM 数据。只读固定宽度标量，不遍历环表，不建 OS 对象。`sleep_lock_count` 为环节点数，`blockers` 只保留低七位，按 `PmSnapshot::BLOCKER_NAMES` 的位序解码。`system_sleep` 是系统许可，`shallow_returns` 和 `d2_returns` 是回绕计数。各字段为顺序读，不能当作事务一致的快照。
- `Pm::autosleep_enable`、`Pm::sleep_lock`、自由函数和 `SleepLockGuard` 释放共用一把按需创建的 OS 任务互斥量。获取期间保护 create + set，释放期间保护 clear + delete。持票期间不占互斥量，可同时持多票。`SleepLock` 是兼容别名。需要检查失败时用 `guard.release()?`，否则 Drop 尽力释放。即使删除返回错误也不能重用句柄。
- [推] 建议单一任务决定是否允许睡眠。准备阶段先禁睡、拿到首票再按需打开总闸，避免底座在 create 与 set 之间求值时看到空票。HAL 锁不能串行化外部直接调用 OSLO 的代码。仅凭释放成功不能断定进入 D2。

[核] USB 活跃时，`PM VOTE` 的 baseline → locked → enabled → released → restored 实测节点数为 0 → 1 → 1 → 0 → 0，bit3 为 1 → 1 → 1 → 0 → 1，bit6 始终为 1。最终 `blockers=0x4a`、`autosleep=0`。此窗口未观察到 D2 返回。

### ADC 和 RTC

[核] `Adc::read_mv` 和 `Adc::read_timed` 只接受 `Channel::Adc0`（脚 45）、`Adc1`（脚 44）。输入 0…VBAT_BB，掉电不得反灌。每次正常采样 14 次 PMIC 事务，可等锁和重传。`Sample` 含 `millivolts`、`os_ticks`（5 ms）和 `rtc_ticks`（#111 原始时基）。零系统 tick 表示没有跨过 5 ms 边界。底层可能吞掉总线错误。

[核] `rtc::Instant::now()` 只读 #111，不持有日历令牌，无全局状态。`ticks()` 返回 u32 原值。`end.ticks_since(start)` 做回绕减法，`end.micros_since(start)` 用 u64 按 `Instant::HZ = 32_768` 向下取整。必须按时间先后传参，两个样本在同一次连续运行内相隔严格小于 2³² tick（标称 131,072 s）。[未] D2 或复位前后的连续性。见[时基证据与同窗标定](power_and_onchip_periph.md#72-本板观测结果与时基估算)。

[核] 本板 ADC0 接地、ADC1 接标称 1.8 V 的 VDD_EXT，每通道两批各十次采样的合并均值分别为 0.0 和 1,828.55 mV。本批采样耗时约 1.74…1.86 ms。#111 在同一次启动内相对主机单调钟约 32,787.39 Hz。库继续按标称值换算，精密比较可直接取 `ticks_since` 在主机上按本板实测频率计算。电源未经独立标定，不能将偏差全部归给 ADC。

[核] `Rtc::read` 校验日历及星期。设置入口从 `set` 改名为 `set_with_nvm_write`，可能改写 `PMIC_RTC_SETTING.nvm`，返回成功也不保证已持久化。原厂 APP 闹钟三处后端只返回零，因此 HAL 不提供闹钟和回调。`periph_demo` 只保留查询。

### PWM 引脚与时钟

[核] `Pwm0` 消耗 `gpio28`（脚 1 / GPIO117），`Pwm1` 消耗 `gpio30`（脚 4 / GPIO118）。不接收脚 6 的 `gpio46`。示例中的 `p` 是唯一的 `Peripherals`，在确认引脚空闲后才执行。`Clock::Fast` 与 `Clock::Slow` 分别对应原厂时钟选择值 0 和 1，名义频率 12,799,800 Hz 和 32,787 Hz，实际频率待测。

```rust
use ec200a_hal::pwm::{Clock, Config, Pwm0, Pwm1};

let cfg = Config::new(Clock::Fast, 16, 800, 400)?;
let first = Pwm0::new(p.gpio28.reborrow(), cfg)?;
let mut second = Pwm1::new(p.gpio30.reborrow(), cfg)?;
first.stop()?;
second.configure(Config::new(Clock::Fast, 16, 800, 0)?)?;
second.stop()?;
```

[核] `Config::new(clock, div, period, high)` 只接受 div 1…64、period 1…1024、high 0…period，非法值在硬件操作前返回 `Error::INVALID_ARG`。0% 和 100% 经 GPIO 输出常量，时钟引用数只统计实际波形。串行重配时先停旧输出，失败不会恢复旧波形。非末路只清本路功能时钟位，最后一路才允许原厂关闭组时钟。门控指纹失配报 `Error::UNSUPPORTED`。不得混用其他 PWM 所有者。对错误敏感的场景用 `stop` 并检查返回值。[核] 本板 PWM0 静态低、高及 16 Hz 双窗口通过。[未] 双路停启互扰、切换毛刺及仪器级频率和占空比精度。

### 多任务看门狗

[核] `static TASKS: wdt::Progress = wdt::Progress::new();` 支持 16 个固定槽。调用 `register()` 取得各自的 `Heartbeat`，容量耗尽返回 `None`。任务收到令牌后仅在完成有效工作或确认正常空闲时调用 `beat(&mut self)`。丢弃令牌不会注销该任务。先注册所有任务，再把 `Wdt::start` 返回的唯一句柄交给 `wdt.supervise(&TASKS)`，各任务需在首个窗口内重新打卡。

[核] 由应用确定窗口，留足调度和 OSLO 喂狗时间。每个周期末仅由监督任务调用一次 `finish_window()`。它原子地截取注册集和进度并清空当期打卡，全部到齐才调原厂 feed。重复打卡不累计。`NoTasks`、`Missing(mask)` 或 `Feed(error)` 会锁存，之后不再喂。用 `Heartbeat::mask` 关联缺席任务。**普通 Wdt 的 Drop 请求停止，监督器 Drop 保持狗运行**，维护时需显式 `stop`。无锁保证限于登记、打卡与位图交换。软件狗复位仍依赖 OSLO 正常调度及其内部互斥量。

[核] 本板监督器两窗喂狗，第三窗 `Missing(2)` 停喂。11.706 s 后主机首次看到 USB 消失，21.298 s 后正常接口恢复，补验 `PING` 和 PM 通过。复位前后原因码同为 2/0，不能单独作为看门狗标志。见[投票与复位时间线](power_and_onchip_periph.md#73-单独安排的有副作用试验)。

## 如何验证

```powershell
cargo fmt --all --check
cargo check --workspace --all-targets --offline --locked
cargo clippy --workspace --all-targets --offline --locked -- -D warnings
cargo test --workspace --offline --locked
cargo clippy -p ec200a-hal -p ec200a-rt -p ec200a-macros --offline --locked -- -D warnings
cargo clippy -p ec200a-hal -p ec200a-rt -p ec200a-macros --all-features --offline --locked -- -D warnings
$env:RUSTDOCFLAGS = '-D warnings'
cargo doc -p ec200a-hal -p ec200a-rt -p ec200a-macros --no-deps -j1 --offline --locked
cargo doc -p ec200a-hal -p ec200a-rt -p ec200a-macros --all-features --no-deps -j1 --offline --locked
python -B tools/tests/test_hal.py
```

[核] 裸机没有 `libtest`，根 `cargo test` 仅验证配置。[测试入口](../../tools/tests/test_hal.py)基于 ARM 元数据编译[正向契约](../../tools/tests/hal_contracts.rs)，验证同步和异步入口、线程宏、控制接口及两版 Trait。62 项反例逐项核对错误，包括静态槽生命周期与跨线程约束 2 项、入口宏 9 项、线程捕获与所有权 3 项、默认模式拒绝异步套接字、串口和音频事件等待 4 项，外接音频引脚与总线互斥、录放句柄禁止跨线程、无事件流禁止取事件和拒绝音量写入 7 项，FOTA 凭证、独占和下载边界 5 项，拒绝注册按键回调和改写信号快照 2 项，其余 30 项覆盖独占控制台与引脚复借、UART2 流控错接、SPI1 与 PCM 四脚互斥、监听器寿命、NV 容量、隐私标识、WDT 令牌及禁止的接口。

[核] [音频主机测试](../../tools/tests/audio_host.rs)共 11 项，交叉核对 6 个导出地址与入口指纹覆盖，并模拟双开、整块长度、复制模式、队列满空、回调重入、关闭后并发迟到、复用相同音轨地址、异步取消及入口耗尽。主机在事件名额耗尽前后各开关 128 次无事件播放，验证复用同址时仍拒收迟到事件。同步和 Embassy 各构建无事件和带事件两个临时 ARM 工程。前者 Release ELF 中 `audio::notify` 符号为 0，后者均保留 64 个不同地址的回调入口。四个工程均通过镜像 28 项（含 IRQ1、SDK1）、ZIP 23 项及原包回环 22 项。

[核] [线程测试](../../tools/tests/task_host.rs)用真实 `Task` 和模拟 FFI 验证并发争用、抢占、迟到回调、创建失败、参数校验与析构，共 4 项。另有[以太网测试](../../tools/tests/eth_host.rs) 5 项，交叉核对两份 CSV 的 13 个符号和 HAL 使用的 8 个入口，验证底座指纹、空对象拦截、MDIO 超时、网卡注册及路由选择、配置双份回读。主机用[外设模拟](../../tools/tests/hal_host.rs) 执行 54 个测试，含按键六处指纹逐项失配、未知按键值、LTE RSSI 边界与无效样本、静态槽重复初始化、构造器重入、16 线程竞争和 [蜂窝模拟](../../tools/tests/modem_host.rs) 的身份分项错误、NITZ、短信（拒绝奇数长度的十六进制输入和截断的 UCS2 字符）和 USBNET 查询，以及流控脚设置与已开拒绝处理。还覆盖停拨假成功与退避耗尽、软件片选选通及异步取消、v2 双槽与两阶段摘要转存、APN 拷贝、UDP 对齐与残包清理、系统诊断和 LTE 去重，以及四线程 PM 事务、56 个探针逐项失配拒读、USB 断连和投票失败清理、PWM 双向停机与部分失败、命令分包及确认过期、WDT 的 17 个线程争用 16 个槽位、新任务注册时保留其他任务已上报的心跳、两窗喂狗后单点停滞、计数回绕、RTC 写前校验、串口超时和 EXTI 取消。EXTI 模拟器按单次触发屏蔽，普通 IRQ 与 Wakeup 均模拟了 32 次逐沿唤醒与重使能，另测同类等待循环、首次和再次使能期间到沿、截止边沿和失败清理。另有 [网络与代理模拟](../../tools/tests/proxy_host.rs)，覆盖 UDP 同步超时、异步取消恢复、槽位用尽、两版同步和异步字节流以及 11 轮代理场景。

[核] 另用同步模板在仓外构建只读诊断探针，调用 `net::init()`、`Pm::power_key_pressed()` 和 `Modem::signal_strength()`，从返回值取 `lte_rssi_dbm()`。在 Windows Rust 1.97.1 下，Release ELF 同时保留 #98 和 #188，最大静态单帧 104 B。镜像、ZIP、原包回环分别通过 28、23、22 项。[未] 按键延迟与 RSSI 实网比对。

[核] [FOTA 模拟](../../tools/tests/fota_host.rs)覆盖 10 项。`python -B tools/tests/test_fota_ab.py` 另跑 8 项协议模拟及 3 项[主机音频参考测试](../../tools/tests/fota_ab_probe/audio.rs)，再构建两份探针并逐项对比 ZIP。`--host-only` 仅跑这 11 项，无需厂商输入。

[核] `test_hal.py` 逐行对照 [475 项 OSLO 清单](../abi/oslo_inventory.md)与导出 CSV，核对四类合计。另读取 `cargo metadata --no-deps`，断言 HAL 和运行时都仅有空 `default` 与 `embassy`。[公开 CI](../../.github/workflows/ci.yml) 直接用 Cargo 对默认同步与全功能异步两种模式运行 Clippy 和单路 Rustdoc，均拒绝警告。

[核] Windows Rust 1.97.1 下两种模式均通过。MinGW GNU ld 2.39 曾在部分主机脚本链接时报告 `corrupt .drectve at end of def file`，本次在隔离目录用 LLVM LLD 检查根工作区及两种模式。下表使用常规工具链按[构建规范](../../AGENTS.md)重建，比较 LZMA 压缩后的 `app.bin`。根工作区和 CLI 锁文件均未变。五个示例都通过入口路径检查 S4。每套镜像均通过 IRQ1，`periph_demo` 另通过 IRQ2。每包 ZIP 检查 23 项、原包回环 22 项均通过。

| 示例 | `c24870b` (B) | 当前 (B) | 增量 (B) | 镜像检查通过数 | 当前 `app.bin` 的 SHA-256 |
|---|---:|---:|---:|---:|---|
| bringup | 1,738 | 1,738 | 0 | 34 | `8dfc5fa4dc739b5e2048a3e147325346ab1daa37d2a0bbbce20a31132a8da8a2` |
| embassy_demo | 8,355 | 8,355 | 0 | 43 | `da18f783ad29b318cf04993dd2398effa5d871dd6119dec9320023f0989ea715` |
| os_demo | 6,221 | 6,221 | 0 | 37 | `49c6780cfd4aa1b07c61de1143c9b35ef07507e4b4d3ac78f6e782a0d7dba4ec` |
| net_demo | 55,163 | 55,163 | 0 | 46 | `5fd1915f2020ba5b5bd2da94c1ef5b66135fb483c67ded73aa4415d023ead31e` |
| periph_demo | 30,298 | 30,298 | 0 | 42 | `78d36a613f623b3f07d4e2cda4fef3543e5ef58d3418194e77d03f128e2da5c4` |

[核] `net_demo` 与 `periph_demo` 的串口行构造器均在同一 256 B 缓冲上追加。`net_demo` 的 `net_bg_worker` 独占 3,576 B 静态工作区（含锁），复用 TLS、蜂窝快照和短信文本空间。结果直接写入 `JOB_BUSY` 独占的槽，清空短信暂存后再发布。NETSTAT 和 PROXY 复用 shell 任务快照。短信十六进制读取、PDU 解码与 NV 二次校验分帧，N15 逐边检查后台命令归属，N16 核对原地采样的指纹、地址和遍历边界。

[核] 对照 `4d002f8` 的 Release ELF，`run_https` 从 3,576 降至 952 B，`cell` 从 3,480 降至 296 B，`net_bg_worker` 从 3,032 降至 528 B。`periph_demo` 的 `print_crash_record` 从 1,992 降至 864 B。`crash::record` 在原临界区和访问保护下逐字复制 105 个 `u32`，随后校验私有快照，单帧从 1,616 降至 448 B，保留区仍为 420 B。两个示例的最大单帧分别为 976 和 888 B。[未] 这些变化只做了离线验证。任务栈配置保持原值，不能由[静态调用链](../tooling/dev_debug_toolchain.md#diagnostics)直接推算可缩减的栈空间。用同一构建的 ELF 和故障转储运行 [`stacks`](../tooling/dev_debug_toolchain.md#stacks)，核对各线程观察到的水位。单次样本无法覆盖所有负载。

[核] Windows 复现时保留 [`demo-roots.pem`](../../examples/net_demo/src/demo-roots.pem) 的 Git 原始 LF。`net_demo` 通过 `include_str!` 嵌入它，转换成 CRLF 会在 `.rodata` 中增加 448 B。[根目录属性](../../.gitattributes) 将 `*.pem` 固定为 `text eol=lf`。在 `core.autocrlf=true` 下实测 `git archive` 中证书为 27,100 B、448 个 LF、零个 CR，与 Git 原始对象逐字节相同。切换输入时使用独立 `CARGO_TARGET_DIR`，避免旧文件时间戳让 Cargo 沿用缓存。

[核] 五应用不会保留所有可选导出。另用 Rust 1.97.1 的 `armv7r-none-eabi` 全 feature release 库，以 `opt-level=z`、fat LTO、单 codegen unit 生成可重定位目标文件，引用三个标识查询和初始化后的同步 UDP 接收。反汇编确认三个 Thumb 跳板分别跳往 `0x06AC9EEB`、`0x06AC9F0D` 和 `0x06AC9F35`。该探针中 `discard` 压栈 8 个寄存器并另留 136 B，共 168 B，含 128 B 清理暂存。[未] 这是该函数自身栈帧，任务栈峰值还取决于调用链、OSLO 和优化配置。

[核] 同样设置下，引用 `Fs::nv_v2::<1024>` 与 `load/save` 的 ARM 探针由调用者传入工作区。合并入口保存 9 个寄存器并另留 196 B，共 232 B。`scan/read/fetch/decode` 各自栈帧为 88/64/32/40 B，不含下层调用。[未] OSLO 调用栈和任务实际峰值需在实板测量。

[核] 收敛前额外链接的外部 ARM 镜像启用了整机控制和 Panic 记录，含 NV 转存和两个整机控制入口。28 项检查通过。X1 限定复位入口，P1 保留 BKPT，IRQ1 无违规调用，SDK1 无分配器。外部 D3 同时核对 LTO 提取出的切片子函数、33 B 原文和 UART 参数。分别篡改提示串、长度、端口、指针、减法与偏移递增，六例均被拒绝。另在同步校准镜像中覆盖省去边界位置参数的 13 指令写串路径，八处单独篡改均被拒绝。

[核] [镜像检查](../../tools/build/check_image.py) 的 P8 从启动、心跳、同伴任务及命令接收路径检查直接调用和尾跳，分别跟踪显式投票、PWM、WDT 入口及取消清理，拒绝链接 RTC 写入入口。P13 核对 ADC 时钟调用顺序、日历和 #111、两次任务登记及命令标志。串口命令的实际分行和确认有效期由主机测试校验，静态调用图不能覆盖任意间接调用。

[核] [EVB 环回接线及实测](pinout_periph.md#55-汇总接线表)覆盖 GPIO28 → GPIO29、高低电平、取消后再等待和 PWM0 的独立轮询及双沿计数。每次边沿等待均重新使能，GPIO27 用普通 IRQ，其余脚用 Wakeup。计数窗口内 HISR 只递增计数并唤醒，任务调用使能函数。屏蔽期间仍会漏沿，不适合高频精密计数。UART1 两版同步和异步 Trait、先丢弃 TX 后读完 RX 及重开均通过。SPI0 不等长、原地交换、首次 Pending 后超时取消、`flush` 和再传输均通过。

[未] 总线验收应另测 SPI 分片间 CS、I²C 重复 START 和末尾 STOP。串口需复核负载下的短写与 RX 取消，网络需复核 LAN 和代理收尾时的源端口与 FIN。主机模拟无法测量这些物理时序。
