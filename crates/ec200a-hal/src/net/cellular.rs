//! Cellular management over OSLO's `ql_*` network / SIM / data-call exports.
//!
//! Verified facts (`docs/net/net_abi.md` §1/§2/§3):
//! * Network attach (registration) is managed by OSLO itself; the APP only
//!   queries [`Modem::network_status`] / [`Modem::sim_status`].
//! * PDP activation is **not** guaranteed automatically: OSLO's auto-connect
//!   flag is only set by `ql_set_auto_connect`, which the original C startup
//!   never called.  A pure-Rust APP must explicitly activate with
//!   [`Modem::start_data_call`] (default synchronous: waits for registration +
//!   PDP activation and returns `0` on success / `-1` on failure).
//! * `ql_get_data_call_info(sim, 2, &info84)` fills the 84-byte structure
//!   (v4 state `== 1` → active PDP, IPv4 + primary/secondary DNS in network
//!   byte order).  `Ipv4Addr` conversions below read the 4 bytes directly as
//!   address octets (no extra byte swap).
//!
//! Identity, CSQ and signal diagnostics use OSLO's active modem/SIM, independent
//! of the data-call slot selected by `sim_id`. See `docs/net/cellular_abi.md`.
//! All storage is fixed capacity. Call from task context with IRQs enabled.

use core::net::Ipv4Addr;

use ec200a_sys::ffi::{
    ql_dev_get_imei, ql_get_data_call_info, ql_nw_get_apn, ql_nw_get_csq, ql_nw_get_reg_status,
    ql_nw_get_signal_strength, ql_sim_get_card_status, ql_sim_get_iccid, ql_sim_get_imsi,
    ql_start_data_call, ql_stop_data_call,
};

use super::error::Error;

mod diagnostics;
pub use diagnostics::{CellInfo, LteCell, NitzTime, OperatorName};

/// Maximum APN content returned by #201, excluding the internal NUL sentinel.
pub const APN_CAPACITY: usize = 99;

/// Valid SIM ids (`1..=8`; `docs/net/net_abi.md` §1.1/§2.2 — first argument of the
/// data-call APIs, 1-based).
pub const MAX_SIM_ID: u8 = 8;
/// `ip_version` argument of `ql_start_data_call` / `ql_get_data_call_info`.
pub const IP_VERSION_IPV4: u8 = 0;
/// IPv6 only.
pub const IP_VERSION_IPV6: u8 = 1;
/// Both address families (used when querying info; the APP passes `2`).
pub const IP_VERSION_BOTH: u8 = 2;

/// A checked ASCII identifier. No implicit `Debug` or `Display` to avoid
/// logging subscriber data as part of routine modem diagnostics.
#[derive(PartialEq, Eq)]
pub struct Identifier {
    buf: [u8; 32],
    len: u8,
}

/// Three independent reads of the active modem and SIM. Each result can fail
/// separately, for example when the IMEI is available before SIM insertion.
/// No `Debug` or `Display` implementation. Only expose individual identifiers
/// to a trusted caller with an explicit reason to read them.
pub struct Identifiers {
    pub imei: Result<Identifier, Error>,
    pub iccid: Result<Identifier, Error>,
    pub imsi: Result<Identifier, Error>,
}

const _: () = assert!(size_of::<Identifiers>() <= 120);

enum IdKind {
    Imei,
    Iccid,
    Imsi,
}

impl Identifier {
    /// Full text, excluding any C terminator. ICCID retains a final BCD filler F.
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len as usize]
    }

    fn read(kind: IdKind) -> Result<Self, Error> {
        let mut buf = [0u8; 32];
        let out = buf.as_mut_ptr();
        let len = buf.len() as u32;
        // SAFETY: all three getters copy at most the supplied capacity during
        // the call. Pre-zeroed space supplies any missing terminator. Reject
        // a full buffer, because the SIM getters can silently truncate.
        let rc = unsafe {
            match kind {
                IdKind::Imei => ql_dev_get_imei(out, len),
                IdKind::Iccid => ql_sim_get_iccid(out, len),
                IdKind::Imsi => ql_sim_get_imsi(out, len),
            }
        };
        if rc != 0 {
            return Err(Error::Os(rc));
        }
        let n = buf.iter().position(|&b| b == 0).ok_or(Error::InvalidArg)?;
        // The vendor returns all 20 hexadecimal nibbles (including filler).
        let valid = match kind {
            IdKind::Iccid => n == 20 && buf[..n].iter().all(u8::is_ascii_hexdigit),
            _ => n > 0 && buf[..n].iter().all(u8::is_ascii_digit),
        };
        if !valid {
            return Err(Error::InvalidArg);
        }
        Ok(Self { buf, len: n as u8 })
    }
}

/// BETA0905 signal cache snapshot. All nine words have already been converted
/// by OSLO. An all-zero snapshot is possible before the first radio event.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignalStrength([i32; 9]);

const _: () = assert!(core::mem::size_of::<SignalStrength>() == 36);
const _: () = assert!(core::mem::align_of::<SignalStrength>() == 4);

impl SignalStrength {
    /// BETA0905 word order: RSSI, BER, RSCP, Ec/No, LTE RSSI, RSRP, RSRQ,
    /// reserved (255 on the observed path), signed SINR. Includes sentinels.
    pub fn raw(&self) -> &[i32; 9] {
        &self.0
    }

    /// LTE RSRP in dBm. The firmware already subtracted 141 from CESQ.
    pub fn rsrp_dbm(&self) -> Option<i32> {
        let v = self.0[5];
        (-141..=-44).contains(&v).then_some(v)
    }

    /// LTE RSRQ in whole dB, rounded towards zero by the firmware.
    pub fn rsrq_db(&self) -> Option<i32> {
        let v = self.0[6];
        (-20..=-3).contains(&v).then_some(v)
    }

    /// Signed SINR as printed by OSLO's extended CESQ query. A zero or −1
    /// can be valid. Require in-range LTE RSRP and RSRQ before interpreting it.
    pub fn sinr_raw(&self) -> Option<i32> {
        self.rsrp_dbm()?;
        self.rsrq_db()?;
        let v = self.0[8];
        (-23..=40).contains(&v).then_some(v)
    }

    /// LTE RSSI in dBm from the same cached sample as RSRP and RSRQ.
    /// BETA0905 subtracts 111 for CESQ levels 0..=96 and may replace the
    /// result with 99 for a different radio technology. Require both LTE
    /// fields to be valid. This does not imply a fresh or atomic snapshot.
    #[inline]
    pub fn lte_rssi_dbm(&self) -> Option<i32> {
        self.rsrp_dbm()?;
        self.rsrq_db()?;
        let v = self.0[4];
        (-111..=-15).contains(&v).then_some(v)
    }
}

// ---------------------------------------------------------------------------
// SIM card status
// ---------------------------------------------------------------------------

/// `ql_sim_get_card_status` status code (`0..=20`; OSLO maps its internal
/// modem state to this code, `docs/net/net_abi.md` §3.2).
///
/// The "SIM ready" code is **not** statically confirmed (the mapping table is
/// in `docs/net/net_abi.md` §3.2); use the code for diagnostics and rely on
/// [`Modem::wait_registered`] / registration status for network readiness.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SimCardStatus(pub u32);

impl SimCardStatus {
    /// Raw status code (0..=20).
    #[inline]
    pub const fn code(self) -> u32 {
        self.0
    }
}

// ---------------------------------------------------------------------------
// Network registration status (48-byte `ql_nw_get_reg_status` output)
// ---------------------------------------------------------------------------

/// Raw 48-byte `ql_nw_get_reg_status` output plus the registration predicate.
///
/// The buffer is two 24-byte blocks.  Verified by the disassembly of OSLO's
/// own wait helper `ql_nw_wait_register` (`docs/net/net_abi.md` §3.2):
/// * `out[0]` (low byte of the first field, block A) and `out[24]` (first
///   byte of block B) are the two domains' 3GPP `stat` values;
/// * `stat == 1` = registered (home), `5` = registered (roaming);
/// * registration is successful when **both** domains are registered
///   (`ql_nw_wait_register(.., domain=2)` checks exactly this).
///
/// Which domain is LTE/EPS vs PS and the remaining fields are still being
/// mapped (`docs/net/net_abi.md` §3.2); do not rely on them for registration.
#[derive(Copy, Clone, Debug)]
pub struct NetworkStatus {
    raw: [u8; 48],
}

impl NetworkStatus {
    /// Raw 48-byte OSLO output.
    #[inline]
    pub fn raw(&self) -> &[u8; 48] {
        &self.raw
    }

    /// 3GPP `stat` of domain A (`out[0]`, block 1: 0 not registered, 1 home,
    /// 2 searching, 3 denied, 4 unknown, 5 roaming).
    #[inline]
    pub fn reg_a(&self) -> u8 {
        self.raw[REG_STAT_A_OFF]
    }

    /// 3GPP `stat` of domain B (`out[24]`, block 2: same enum as [`reg_a`](Self::reg_a)).
    #[inline]
    pub fn reg_b(&self) -> u8 {
        self.raw[REG_STAT_B_OFF]
    }

    /// True when **both** domains report registered (home `1` or roaming `5`)
    /// — the exact predicate of `ql_nw_wait_register(.., domain=2)`.
    #[inline]
    pub fn is_registered(&self) -> bool {
        is_reg_stat(self.reg_a()) && is_reg_stat(self.reg_b())
    }
}

/// Offset of domain A's 3GPP `stat` byte inside the 48-byte buffer.
const REG_STAT_A_OFF: usize = 0;
/// Offset of domain B's 3GPP `stat` byte inside the 48-byte buffer.
const REG_STAT_B_OFF: usize = 24;

#[inline]
fn is_reg_stat(v: u8) -> bool {
    v == 1 || v == 5
}

// ---------------------------------------------------------------------------
// Data call info (84-byte `ql_data_call_info_s`)
// ---------------------------------------------------------------------------

/// 84-byte `ql_data_call_info_s` captured from `ql_get_data_call_info`.
#[derive(Copy, Clone, Debug)]
pub struct DataCallInfo {
    raw: [u8; 84],
}

impl DataCallInfo {
    /// Raw 84-byte structure.
    #[inline]
    pub fn raw(&self) -> &[u8; 84] {
        &self.raw
    }

    #[inline]
    fn u32_at(&self, off: usize) -> u32 {
        u32::from_le_bytes([
            self.raw[off],
            self.raw[off + 1],
            self.raw[off + 2],
            self.raw[off + 3],
        ])
    }

    /// `+0`: SIM id echoed back by the OS.
    #[inline]
    pub fn sim_id(&self) -> u32 {
        self.u32_at(0)
    }

    /// `+4`: common data-call state.
    #[inline]
    pub fn state(&self) -> u32 {
        self.u32_at(4)
    }

    /// `+8`: IPv4 PDP state; **`== 1` means an active PDP** (`docs/net/net_abi.md` §3.3).
    #[inline]
    pub fn v4_state(&self) -> u32 {
        self.u32_at(8)
    }

    /// True when the IPv4 PDP is active.
    #[inline]
    pub fn is_active(&self) -> bool {
        self.v4_state() == 1
    }

    /// `+28`: IPv6 PDP state.
    #[inline]
    pub fn v6_state(&self) -> u32 {
        self.u32_at(28)
    }

    /// `+16`: assigned IPv4 address (network byte order bytes = octets).
    #[inline]
    pub fn ipv4(&self) -> Ipv4Addr {
        Ipv4Addr::new(self.raw[16], self.raw[17], self.raw[18], self.raw[19])
    }

    /// `+20`: primary IPv4 DNS.
    #[inline]
    pub fn dns1(&self) -> Ipv4Addr {
        Ipv4Addr::new(self.raw[20], self.raw[21], self.raw[22], self.raw[23])
    }

    /// `+24`: secondary IPv4 DNS.
    #[inline]
    pub fn dns2(&self) -> Ipv4Addr {
        Ipv4Addr::new(self.raw[24], self.raw[25], self.raw[26], self.raw[27])
    }
}

// ---------------------------------------------------------------------------
// Modem
// ---------------------------------------------------------------------------

/// Cellular modem handle for one SIM (`sim_id` 1..=8).
#[derive(Copy, Clone, Debug)]
pub struct Modem {
    sim_id: u8,
}

impl Modem {
    /// Create a handle for `sim_id` (`1..=8`).
    pub fn new(sim_id: u8) -> Result<Self, Error> {
        if sim_id == 0 || sim_id > MAX_SIM_ID {
            Err(Error::InvalidArg)
        } else {
            Ok(Self { sim_id })
        }
    }

    /// SIM id (1-based).
    #[inline]
    pub fn sim_id(&self) -> u8 {
        self.sim_id
    }

    /// Read IMEI, ICCID and IMSI in order without deriving SIM readiness from
    /// any single result. The reads do not lock the SIM against removal.
    /// Use the individual getters if only one field is needed.
    #[inline]
    pub fn identifiers(&self) -> Identifiers {
        Identifiers {
            imei: self.imei(),
            iccid: self.iccid(),
            imsi: self.imsi(),
        }
    }

    /// Read the modem IMEI on demand. Do not include it in routine logs.
    pub fn imei(&self) -> Result<Identifier, Error> {
        Identifier::read(IdKind::Imei)
    }

    /// Read the active SIM's ICCID. OSLO requires card status 1.
    pub fn iccid(&self) -> Result<Identifier, Error> {
        Identifier::read(IdKind::Iccid)
    }

    /// Read the active SIM's IMSI. OSLO requires card status 1.
    pub fn imsi(&self) -> Result<Identifier, Error> {
        Identifier::read(IdKind::Imsi)
    }

    /// First `AT+CSQ` field (0..=31). Code 99 means unknown. This waits on
    /// the internal AT channel and belongs on a worker, outside all locks.
    pub fn csq(&self) -> Result<Option<u8>, Error> {
        let mut value = 99u32;
        // SAFETY: #191 writes one aligned 32-bit word synchronously.
        let rc = unsafe { ql_nw_get_csq(&mut value) };
        if rc != 0 {
            return Err(Error::Os(rc));
        }
        match value {
            0..=31 => Ok(Some(value as u8)),
            99 => Ok(None),
            _ => Err(Error::InvalidArg),
        }
    }

    /// Snapshot the active radio's 36-byte signal cache. This does not
    /// request a fresh measurement or establish network registration.
    pub fn signal_strength(&self) -> Result<SignalStrength, Error> {
        let mut signal = SignalStrength([0; 9]);
        // SAFETY: #188 copies exactly nine aligned words, without retaining
        // the pointer. The Rust object contains no invalid bit patterns.
        let rc = unsafe { ql_nw_get_signal_strength(signal.0.as_mut_ptr()) };
        if rc != 0 {
            return Err(Error::Os(rc));
        }
        Ok(signal)
    }

    /// Query the SIM card status (`ql_sim_get_card_status`).
    pub fn sim_status(&self) -> Result<SimCardStatus, Error> {
        let mut st: i32 = -1;
        let rc = unsafe { ql_sim_get_card_status(&mut st) };
        if rc != 0 {
            return Err(Error::Os(rc));
        }
        Ok(SimCardStatus(st.max(0) as u32))
    }

    /// Query the network registration status (`ql_nw_get_reg_status`).
    pub fn network_status(&self) -> Result<NetworkStatus, Error> {
        let mut raw = [0u8; 48];
        let rc = unsafe { ql_nw_get_reg_status(raw.as_mut_ptr()) };
        if rc != 0 {
            return Err(Error::Os(rc));
        }
        Ok(NetworkStatus { raw })
    }

    /// True when the modem is registered on both domains (same predicate as
    /// OSLO's `ql_nw_wait_register(.., domain=2)`).
    pub fn is_registered(&self) -> Result<bool, Error> {
        Ok(self.network_status()?.is_registered())
    }

    /// Wait for network registration using OSLO's own wait helper
    /// `ql_nw_wait_register(timeout_s, domain)`.
    ///
    /// * `domain`: `0` = first domain only, `1` = second domain only,
    ///   `2` = **both** (recommended, same as the vendor stack).
    /// * `timeout_s`: `0` = check once; `0xFFFF_FFFF` = wait forever;
    ///   otherwise the helper sleeps on an OSLO event flag in ≤ 20 s slices.
    ///
    /// Returns `Ok(true)` when registered, `Ok(false)` on timeout (`1`), and
    /// `Err(Error::Os(rc))` for other return codes.  **Blocks the calling
    /// thread** (sleeps); call from task context, never from an ISR.
    pub fn wait_register(&self, timeout_s: u32, domain: u32) -> Result<bool, Error> {
        let rc = unsafe { ec200a_sys::ffi::ql_nw_wait_register(timeout_s, domain) };
        match rc {
            0 => Ok(true),
            1 => Ok(false),
            other => Err(Error::Os(other)),
        }
    }

    /// Wait for registration on both domains (`domain = 2`) up to `timeout_s`.
    #[inline]
    pub fn wait_registered(&self, timeout_s: u32) -> Result<bool, Error> {
        self.wait_register(timeout_s, 2)
    }

    /// Read APN 0 or 1. Returns content length, clearing unused output bytes.
    /// A short buffer returns [`Error::BufferTooSmall`] without modifying it.
    /// An empty APN is a successful zero-length result. Use [`APN_CAPACITY`]
    /// to accommodate every valid response. #200 requests a persistent NVRAM
    /// update and is deliberately absent from this interface.
    pub fn read_apn(&self, index: u32, buf: &mut [u8]) -> Result<usize, Error> {
        if index > 1 {
            return Err(Error::InvalidArg);
        }
        let mut tmp = [0u8; 100];
        super::at_transaction(|| {
            // SAFETY: #201 copies at most 99 bytes without a NUL or capacity argument.
            let rc = unsafe { ql_nw_get_apn(tmp.as_mut_ptr(), index) };
            if rc == 0 { Ok(()) } else { Err(Error::Os(rc)) }
        })?;
        let n = tmp.iter().position(|&b| b == 0).ok_or(Error::InvalidArg)?;
        buf.get_mut(..n)
            .ok_or(Error::BufferTooSmall)?
            .copy_from_slice(&tmp[..n]);
        buf[n..].fill(0);
        Ok(n)
    }

    /// Read the default APN (`index == 0`) into `buf`.
    #[inline]
    pub fn read_default_apn(&self, buf: &mut [u8]) -> Result<usize, Error> {
        self.read_apn(0, buf)
    }

    /// Query the 84-byte data-call info (`ql_get_data_call_info(sim, ip_version,
    /// &info84)`); use [`IP_VERSION_BOTH`] to fill v4 and v6 blocks.
    pub fn query_data_call(&self, ip_version: u8) -> Result<DataCallInfo, Error> {
        // #126 stores IPv6 fields with STM at +36, +52 and +68. An ordinary
        // byte array alone would not guarantee ARM word alignment.
        #[repr(C, align(4))]
        struct Output([u8; 84]);
        let mut raw = Output([0; 84]);
        let rc = unsafe { ql_get_data_call_info(self.sim_id, ip_version, raw.0.as_mut_ptr()) };
        if rc != 0 {
            return Err(Error::Os(rc));
        }
        Ok(DataCallInfo { raw: raw.0 })
    }

    /// Explicitly activate a PDP context with no authentication
    /// (`ql_start_data_call(sim_id, IPv4, apn, "", "", auth_type=0)`).
    ///
    /// Synchronous mode: returns a [`DataCall`] once the OS reports the IPv4
    /// PDP active (`v4.state == 1`); `apn` may be empty (`""`) to let the
    /// network/default APN take over.  Failure → `Err(Error::Os(-1))`.
    pub fn start_data_call(&self, apn: &str, ip_version: u8) -> Result<DataCall, Error> {
        self.start_data_call_auth(apn, "", "", 0, ip_version)
    }

    /// Explicitly activate a PDP context with user/password/authentication
    /// (`auth_type` 0..=3; `ip_version` 0=IPv4, 1=IPv6, 2=both).
    ///
    /// `apn`/`user`/`pass` are copied into NUL-terminated stack buffers (max
    /// 127/63/63 bytes).  After a successful `ql_start_data_call` (0), the
    /// data-call info is queried (up to ~1 s in 50 ms steps) until
    /// `v4.state == 1`; otherwise the activation is reported as failed.
    pub fn start_data_call_auth(
        &self,
        apn: &str,
        user: &str,
        pass: &str,
        auth_type: u8,
        ip_version: u8,
    ) -> Result<DataCall, Error> {
        if auth_type > 3 || ip_version > 2 {
            return Err(Error::InvalidArg);
        }
        let mut apn_buf = [0u8; 128];
        let mut user_buf = [0u8; 64];
        let mut pass_buf = [0u8; 64];
        copy_cstr(apn, &mut apn_buf)?;
        copy_cstr(user, &mut user_buf)?;
        copy_cstr(pass, &mut pass_buf)?;
        let rc = unsafe {
            ql_start_data_call(
                self.sim_id,
                ip_version,
                apn_buf.as_ptr(),
                user_buf.as_ptr(),
                pass_buf.as_ptr(),
                auth_type,
            )
        };
        if rc != 0 {
            return Err(Error::Os(rc));
        }
        // Synchronous mode normally has the PDP active already; poll the
        // info a few times so the returned DataCall carries IPv4/DNS.
        let mut info = self.query_data_call(IP_VERSION_BOTH)?;
        let mut tries = 0u32;
        while !info.is_active() && tries < 20 {
            tries += 1;
            let _ = crate::os::Task::sleep_ms(50);
            info = self.query_data_call(IP_VERSION_BOTH)?;
        }
        if !info.is_active() {
            return Err(Error::Os(-1));
        }
        Ok(DataCall {
            sim_id: self.sim_id,
            ip_version,
            info,
        })
    }

    /// Deactivate the PDP context (`ql_stop_data_call(sim_id, ip_version)`).
    pub fn stop_data_call(&self, ip_version: u8) -> Result<(), Error> {
        let rc = unsafe { ql_stop_data_call(self.sim_id, ip_version) };
        if rc == 0 { Ok(()) } else { Err(Error::Os(rc)) }
    }

    /// Enable/disable OSLO auto-connect for this SIM (`ql_set_auto_connect`).
    ///
    /// On this firmware auto-connect is off by default (the original C startup
    /// never sets it), so a pure-Rust APP normally calls
    /// [`start_data_call`](Self::start_data_call) instead.
    pub fn set_auto_connect(&self, enable: bool) -> Result<(), Error> {
        let rc = unsafe {
            ec200a_sys::ffi::ql_set_auto_connect(self.sim_id, if enable { 1 } else { 0 })
        };
        if rc == 0 { Ok(()) } else { Err(Error::Os(rc)) }
    }

    /// Read the OSLO/lwIP DNS servers (`ql_get_lwip_dns(sim, out64)`; raw
    /// NUL-terminated text buffer, diagnostics only — the PDP info carries the
    /// numeric v4 DNS servers used by lwIP).
    pub fn read_lwip_dns(&self, buf: &mut [u8; 64]) -> Result<(), Error> {
        let rc = unsafe { ec200a_sys::ffi::ql_get_lwip_dns(self.sim_id as u32, buf.as_mut_ptr()) };
        if rc == 0 { Ok(()) } else { Err(Error::Os(rc)) }
    }
}

/// An explicitly activated PDP context with its IPv4 address and DNS servers.
///
/// Dropping a `DataCall` does **not** deactivate the PDP; call
/// [`stop`](Self::stop) explicitly if needed.
#[derive(Copy, Clone, Debug)]
pub struct DataCall {
    sim_id: u8,
    ip_version: u8,
    info: DataCallInfo,
}

impl DataCall {
    /// Latest 84-byte data-call info snapshot.
    #[inline]
    pub fn info(&self) -> &DataCallInfo {
        &self.info
    }

    /// `ip_version` requested for activation (0=IPv4, 1=IPv6, 2=both).
    #[inline]
    pub fn ip_version(&self) -> u8 {
        self.ip_version
    }

    /// SIM id used for activation.
    #[inline]
    pub fn sim_id(&self) -> u8 {
        self.sim_id
    }

    /// Assigned IPv4 address.
    #[inline]
    pub fn ipv4(&self) -> Ipv4Addr {
        self.info.ipv4()
    }

    /// Primary IPv4 DNS.
    #[inline]
    pub fn dns1(&self) -> Ipv4Addr {
        self.info.dns1()
    }

    /// Secondary IPv4 DNS.
    #[inline]
    pub fn dns2(&self) -> Ipv4Addr {
        self.info.dns2()
    }

    /// True while the IPv4 PDP state is active (`v4.state == 1`).
    #[inline]
    pub fn is_active(&self) -> bool {
        self.info.is_active()
    }

    /// Re-query `ql_get_data_call_info` and update the snapshot.
    pub fn refresh(&mut self) -> Result<(), Error> {
        let modem = Modem {
            sim_id: self.sim_id,
        };
        self.info = modem.query_data_call(IP_VERSION_BOTH)?;
        Ok(())
    }

    /// Deactivate the PDP context (`ql_stop_data_call(sim_id, 0)`).
    pub fn stop(self) -> Result<(), Error> {
        let modem = Modem {
            sim_id: self.sim_id,
        };
        modem.stop_data_call(IP_VERSION_IPV4)
    }
}

/// Copy `s` into a NUL-terminated stack buffer (at most `buf.len() - 1` bytes).
fn copy_cstr(s: &str, buf: &mut [u8]) -> Result<(), Error> {
    let b = s.as_bytes();
    if b.len() >= buf.len() {
        return Err(Error::InvalidArg);
    }
    buf[..b.len()].copy_from_slice(b);
    buf[b.len()] = 0;
    Ok(())
}

mod recovery;
pub use recovery::{RadioMode, RecoveryError, RecoveryPolicy};
