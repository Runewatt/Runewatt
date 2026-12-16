//! Randomness for keys, nonces and session IDs, from the host's CSPRNG
//! (WASI `random`, through `getrandom`). Never a seeded or test generator.
use core::convert::Infallible;

pub struct HostRng;

impl rand_core::TryRng for HostRng {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        let mut b = [0; 4];
        self.try_fill_bytes(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        let mut b = [0; 8];
        self.try_fill_bytes(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Infallible> {
        // A failing system generator leaves no safe way to continue: keys
        // made from anything else would be guessable.
        getrandom::fill(dst).expect("the host's random source failed");
        Ok(())
    }
}

impl rand_core::TryCryptoRng for HostRng {}

/// Fills `dst` from the host's CSPRNG.
pub fn fill(dst: &mut [u8]) {
    getrandom::fill(dst).expect("the host's random source failed");
}
