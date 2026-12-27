//! Reproducible **non-cryptographic** pseudo-random numbers for backoff,
//! jitter and tests. No verified BETA0905 TRNG is exposed. Never use these
//! bytes for keys, security tokens or cryptographic nonces. No `CryptoRng`.
//!
//! Generation touches only the instance, with no FFI, allocator, global
//! state or critical section. See `docs/hal/hal_api.md` for the OSLO evidence.

use core::convert::Infallible;
use rand_core::{Rng as _, SeedableRng as _};
use rand_pcg::Pcg32;

/// Private PCG32 state. Identical seeds and calls repeat the sequence.
/// This is **not** an entropy source and never implements `CryptoRng`.
pub struct Rng(Pcg32);

impl Rng {
    /// Choose a deterministic seed explicitly, including for simulations.
    pub fn seed_from_u64(seed: u64) -> Self {
        Self(Pcg32::seed_from_u64(seed))
    }

    /// Use the same PCG32 seed layout with every supported rand_core version.
    pub fn from_seed(seed: [u8; 16]) -> Self {
        Self(Pcg32::from_seed(seed))
    }

    /// Sample the 5 ms OS tick once after hand-off. Supply a separate stream
    /// number for each consumer. This can repeat across boots or tick wrap.
    /// PCG32 uses the low 63 bits of `stream`. No hardware entropy is added.
    pub fn from_ticks(stream: u64) -> Self {
        Self(Pcg32::new(u64::from(crate::os::systicks()), stream))
    }

    pub fn next_u32(&mut self) -> u32 {
        self.0.next_u32()
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0.next_u64()
    }
    pub fn fill_bytes(&mut self, dst: &mut [u8]) {
        self.0.fill_bytes(dst);
    }
    /// Generation from local software state cannot fail.
    pub fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Infallible> {
        self.fill_bytes(dst);
        Ok(())
    }
}

// 0.10 supplies Rng automatically for TryRng<Error = Infallible>.
impl rand_core::TryRng for Rng {
    type Error = Infallible;
    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        Ok(self.next_u32())
    }
    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        Ok(self.next_u64())
    }
    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Infallible> {
        Rng::try_fill_bytes(self, dst)
    }
}

macro_rules! seedable {
    ($rc:ident) => {
        impl $rc::SeedableRng for Rng {
            type Seed = [u8; 16];
            fn from_seed(seed: Self::Seed) -> Self {
                Rng::from_seed(seed)
            }
            fn seed_from_u64(seed: u64) -> Self {
                Rng::seed_from_u64(seed)
            }
        }
    };
}
seedable!(rand_core);

#[cfg(any(feature = "rand-core-06", feature = "rand-core-09"))]
macro_rules! legacy {
    ($rc:ident $(, $extra:item)?) => {
        seedable!($rc);
        impl $rc::RngCore for Rng {
            fn next_u32(&mut self) -> u32 { Rng::next_u32(self) }
            fn next_u64(&mut self) -> u64 { Rng::next_u64(self) }
            fn fill_bytes(&mut self, dst: &mut [u8]) { Rng::fill_bytes(self, dst) }
            $($extra)?
        }
    };
}
#[cfg(feature = "rand-core-09")]
legacy!(rand_core_09);
#[cfg(feature = "rand-core-06")]
legacy!(
    rand_core_06,
    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), rand_core_06::Error> {
        self.fill_bytes(dst);
        Ok(())
    }
);
