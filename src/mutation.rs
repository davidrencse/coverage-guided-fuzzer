use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mutation {
    pub bytes: Vec<u8>,
    pub family: String,
    pub rng_state: u64,
}

/// SplitMix64: explicit algorithm for portable deterministic checkpoints.
pub struct Mutator(u64);
impl Mutator {
    pub fn new(seed: u64) -> Self { Self(seed) }
    pub fn state(&self) -> u64 { self.0 }
    fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    pub fn bitflip(&mut self, bytes: &[u8]) -> Mutation {
        Mutation { bytes: bytes.to_vec(), family: "bitflip".into(), rng_state: self.0 }
    }
}
