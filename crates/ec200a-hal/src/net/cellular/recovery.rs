//! Blocking control operations for a single application-owned network manager.
//! Keep IRQs enabled. Quiesce clients (including USB tethering) first. Legacy
//! dial/stop callers must not race these operations. No retry task is spawned.
use super::{DataCall, Error, IP_VERSION_BOTH, IP_VERSION_IPV4, IP_VERSION_IPV6, Modem};
use crate::net::at_transaction;
use crate::os::{self, Task};
use ec200a_sys::ffi;

/// One stop, bounded backoff and one IPv4 activation per attempt. All times
/// are in ms. These budgets cannot preempt synchronous OSLO calls.
#[derive(Clone, Copy, Debug)]
pub struct RecoveryPolicy {
    /// Total attempts including the first, 1..=8.
    pub attempts: u8,
    /// Confirmation deadline after #124 returns, 5..=60_000.
    pub stop_timeout_ms: u32,
    /// First backoff, at least 5 ms, doubled on each unsuccessful activation.
    pub initial_backoff_ms: u32,
    /// Must be at least the initial backoff, at most 60_000 ms.
    pub max_backoff_ms: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryError {
    /// Validation, serialization, sleep or stop failed. Never dial on an
    /// unconfirmed stop. Timeout means that the PDP state is uncertain.
    Control(Error),
    /// No confirmed IPv4 activation within the requested attempt count.
    Exhausted { attempts: u8, last: Error },
}

/// Only non-resetting CFUN modes. No SIM power-off or modem reset mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RadioMode {
    Full = 1,
    Flight = 4,
}

fn sleep(ms: u32) -> Result<(), Error> {
    Task::sleep_ms(ms.div_ceil(5) * 5).map_err(|e| Error::Os(e.code()))
}

impl Modem {
    /// Blocking #141 query. Returns the raw value, including unfamiliar modes.
    pub fn radio_state(&self) -> Result<u32, Error> {
        at_transaction(|| {
            let mut value = 0u32;
            let rc = unsafe { ffi::ql_dev_get_modem_fun(&mut value) };
            if rc == 0 {
                Ok(value)
            } else {
                Err(Error::Os(rc))
            }
        })
    }

    /// Explicit whole-modem RF change (#143, rst=0). This can disconnect
    /// every PDP and RNDIS user. Arrange independent local recovery before
    /// flight mode. Persistence is unverified. No APN write (#200), reset,
    /// automatic registration wait or implicit retry. Control task only.
    pub fn set_cfun(&self, mode: RadioMode) -> Result<(), Error> {
        at_transaction(|| {
            let rc = unsafe { ffi::ql_dev_set_modem_fun(mode as u32, 0) };
            if rc == 0 { Ok(()) } else { Err(Error::Os(rc)) }
        })
    }

    /// Stop once, then require #126 to report zero for each requested state.
    /// The timeout bounds polling after #124 returns, not the OSLO call itself.
    /// A timeout is not permission to redial. May disconnect other PDP users.
    pub fn stop_data_call_confirmed(&self, ip_version: u8, timeout_ms: u32) -> Result<(), Error> {
        at_transaction(|| self.stop_checked(ip_version, timeout_ms))
    }

    fn stop_checked(&self, ip_version: u8, timeout_ms: u32) -> Result<(), Error> {
        if ip_version > IP_VERSION_BOTH || !(5..=60_000).contains(&timeout_ms) {
            return Err(Error::InvalidArg);
        }
        self.stop_data_call(ip_version)?;
        let start = os::systicks();
        let budget = timeout_ms.div_ceil(5);
        // Bound both elapsed ticks and poll count, even if ticks stall.
        for poll in 0..=budget.div_ceil(10) {
            if os::systicks().wrapping_sub(start) > budget {
                break;
            }
            let status = self.query_data_call(ip_version)?;
            let elapsed = os::systicks().wrapping_sub(start);
            if elapsed > budget {
                break;
            }
            if status.sim_id() != u32::from(self.sim_id) {
                return Err(Error::InvalidArg);
            }
            if (ip_version == IP_VERSION_IPV6 || status.v4_state() == 0)
                && (ip_version == IP_VERSION_IPV4 || status.v6_state() == 0)
            {
                return Ok(());
            }
            if elapsed == budget || poll == budget.div_ceil(10) {
                break;
            }
            sleep((budget - elapsed).min(10) * 5)?;
        }
        Err(Error::Timeout)
    }

    /// Explicit recovery of a previously approved IPv4 profile, no credentials.
    /// #123 can change QICSGP and cycle RF even though #200 is never used.
    /// Treat as disruptive and potentially persistent. No wall-clock guarantee
    /// for the vendor calls. A successful PDP does not prove Internet reachability.
    pub fn recover_ipv4(
        &self,
        apn: &str,
        policy: RecoveryPolicy,
    ) -> Result<DataCall, RecoveryError> {
        if !(1..=8).contains(&policy.attempts)
            || !(5..=60_000).contains(&policy.max_backoff_ms)
            || !(5..=policy.max_backoff_ms).contains(&policy.initial_backoff_ms)
            || !(1..=63).contains(&apn.len())
            || apn.split('.').any(|label| {
                label.is_empty()
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            || apn
                .split('.')
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case("ims"))
        {
            return Err(RecoveryError::Control(Error::InvalidArg));
        }
        at_transaction(|| {
            let mut backoff = policy.initial_backoff_ms;
            let mut last = Error::Timeout;
            for _ in 0..policy.attempts {
                self.stop_checked(IP_VERSION_IPV4, policy.stop_timeout_ms)?;
                sleep(backoff)?;
                // The existing dial checks #126 immediately and then up to
                // 20 times at 50 ms intervals. Also check CID and address.
                match self.start_data_call(apn, IP_VERSION_IPV4) {
                    Ok(call)
                        if call.info().sim_id() == u32::from(self.sim_id)
                            && !call.ipv4().is_unspecified() =>
                    {
                        return Ok(Ok(call));
                    }
                    Ok(_) => last = Error::InvalidArg,
                    Err(e) => last = e,
                }
                backoff = (backoff * 2).min(policy.max_backoff_ms);
            }
            Ok(Err(RecoveryError::Exhausted {
                attempts: policy.attempts,
                last,
            }))
        })
        .map_err(RecoveryError::Control)?
    }
}
