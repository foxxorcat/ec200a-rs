//! Exercise the actual bring-up template without any SDK inputs or hardware.
use core::{cell::Cell, net::Ipv4Addr};

#[path = "../template/bringup-eth/commands.rs"]
mod commands;
#[path = "../template/bringup-eth/sleep.rs"]
mod sleep;
use commands::{Change, Command, Input};

fn send(input: &mut Input, cmd: &str, now: u32) -> Command {
    for b in cmd.bytes() {
        assert_eq!(input.feed(b, now), None);
    }
    let action = input.feed(b'\r', now).unwrap();
    assert_eq!(input.feed(b'\n', now), None);
    action
}

#[test]
fn guarded_commands_bind_arguments_and_expire_across_tick_wrap() {
    let mut input = Input::new();
    for (cmd, change) in [
        ("ETH ENABLE", Change::BootEnabled(true)),
        ("ETH DISABLE", Change::BootEnabled(false)),
        ("PM SLEEP_PREP", Change::Sleep),
        (
            "ETH DEFAULT 192.0.2.1",
            Change::Default(Ipv4Addr::new(192, 0, 2, 1)),
        ),
        (
            "ETH REGISTER 02:00:00:00:00:aB 192.0.2.2 255.255.255.0 192.0.2.1",
            Change::Register(
                [2, 0, 0, 0, 0, 0xab],
                [[192, 0, 2, 2], [255, 255, 255, 0], [192, 0, 2, 1]].map(Ipv4Addr::from),
            ),
        ),
    ] {
        let t = u32::MAX - 499;
        let yes = change.confirmation();
        assert_eq!(send(&mut input, cmd, t), Command::Ask(change));
        assert!(!input.waiting()); // Only arm after prompt delivery.
        input.arm(change, t);
        assert_eq!(send(&mut input, yes, 5499), Command::Confirmed(change));
        assert_eq!(send(&mut input, yes, 5499), Command::Invalid);
        input.arm(change, t);
        assert_eq!(send(&mut input, yes, 5500), Command::Invalid);
        input.arm(change, t);
        assert_eq!(send(&mut input, "PING", t), Command::Ping);
        assert_eq!(send(&mut input, yes, t), Command::Invalid);
    }
}

#[test]
fn invalid_or_truncated_lines_disarm_and_never_execute_a_suffix() {
    let mut input = Input::new();
    for bad in [
        "ETH DISABLE CONFIRM",
        "ETH ENABLE CONFIRM...",
        "ETH ENABLE CONFIRM ",
        "ETH REGISTER 01:00:00:00:00:00 192.0.2.2 255.255.255.0 192.0.2.1",
        "ETH REGISTER 02:00:00:00:00:0 192.0.2.2 255.255.255.0 192.0.2.1",
        "ETH STATIC 192.0.2.2 255.255.255.0",
        "ETH STATIC 192.0.2.2 255.255.255.0 192.0.2.1 extra",
        "ETH DEFAULT",
        "PM SLEEP_PREP CONFI",
        &format!("{}BOOT", "a".repeat(128)),
    ] {
        input.arm(Change::BootEnabled(true), 0);
        assert_eq!(send(&mut input, bad, 1), Command::Invalid);
        assert!(!input.waiting());
    }
    input.arm(Change::Sleep, 0);
    assert_eq!(input.feed(b'P', 0), None);
    input.corrupt();
    assert_eq!(
        send(&mut input, "M SLEEP_PREP CONFIRM", 2),
        Command::Invalid
    );
    assert_eq!(send(&mut input, "PING", 2), Command::Ping);
}

#[derive(Default)]
struct Pm<'a> {
    fault: &'a str,
    usb: Cell<bool>,
    votes: Cell<u32>,
    autosleep: Cell<bool>,
    d2: Cell<u32>,
}
struct Snapshot {
    pm_enable_sleep: bool,
    autosleep: bool,
    sleep_lock_count: u32,
    usb_busy: bool,
    blockers: u8,
    d2_returns: u32,
}
impl Pm<'_> {
    fn snapshot(&self) -> Result<Snapshot, ()> {
        let sleeping = self.autosleep.get() && self.votes.get() == 0;
        Ok(Snapshot {
            pm_enable_sleep: true,
            autosleep: self.autosleep.get(),
            sleep_lock_count: self.votes.get(),
            usb_busy: self.usb.get(),
            blockers: u8::from(self.usb.get()) << 6 | u8::from(!sleeping) << 3,
            d2_returns: self.d2.get(),
        })
    }
    fn sleep_lock(&self, _: u32) -> Result<&Self, ()> {
        self.votes.set(self.votes.get() + 1);
        Ok(self)
    }
    fn release(&self) -> Result<(), ()> {
        assert_eq!(self.votes.replace(0), 1);
        (self.fault != "release").then_some(()).ok_or(())
    }
    fn usb_connect_state(&self) -> i32 {
        self.usb.get().into()
    }
    fn autosleep_enable(&self, on: bool) -> Result<(), ()> {
        self.autosleep.set(on); // #96 can change the setting even on error.
        let bad = if on { "enable" } else { "restore" };
        (self.fault != bad).then_some(()).ok_or(())
    }
}

#[test]
fn sleep_requires_unplug_and_restores_policy_on_all_exits() {
    for fault in [
        "",
        "notice",
        "countdown",
        "USB",
        "enable",
        "release",
        "wait",
        "restore",
    ] {
        let pm = Pm {
            fault,
            usb: Cell::new(true),
            d2: Cell::new(u32::MAX),
            ..Pm::default()
        };
        let warned = Cell::new(false);
        let result = sleep::measure(
            &pm,
            || {
                warned.set(true);
                fault != "notice"
            },
            |ms| {
                assert!(warned.get());
                match ms {
                    10_000 => {
                        assert_eq!(pm.votes.get(), 1);
                        assert!(!pm.autosleep.get());
                        pm.usb.set(fault == "USB");
                        fault != "countdown"
                    }
                    60_000 => {
                        assert!(matches!(fault, "" | "wait" | "restore"));
                        assert!(pm.autosleep.get() && !pm.usb.get());
                        assert_eq!(pm.votes.get(), 0);
                        pm.d2.set(1);
                        fault != "wait"
                    }
                    _ => panic!("unexpected wait {ms}"),
                }
            },
        );
        if fault.is_empty() {
            assert_eq!(result, Ok(2));
        } else {
            assert!(result.is_err(), "{fault}");
        }
        assert_eq!(pm.votes.get(), 0);
        assert!(!pm.autosleep.get());
    }
    let pm = Pm {
        usb: Cell::new(true),
        votes: Cell::new(1),
        ..Pm::default()
    };
    assert!(sleep::measure(&pm, || panic!(), |_| panic!()).is_err());
    assert_eq!(pm.votes.get(), 1);
}
