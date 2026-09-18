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
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }
    pub fn state(&self) -> u64 {
        self.0
    }
    fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    fn index(&mut self, len: usize) -> usize {
        if len == 0 {
            0
        } else {
            (self.draw() % len as u64) as usize
        }
    }
    pub fn mutate(
        &mut self,
        seed: &[u8],
        other: &[u8],
        max: usize,
        dictionary: &[Vec<u8>],
    ) -> Mutation {
        let state = self.state();
        let mut bytes = seed[..seed.len().min(max)].to_vec();
        let family = match self.index(9) {
            0 if !bytes.is_empty() => {
                let i = self.index(bytes.len());
                bytes[i] ^= 1 << self.index(8);
                "bit_flip"
            }
            1 if !bytes.is_empty() => {
                let i = self.index(bytes.len());
                bytes[i] = self.draw() as u8;
                "replace"
            }
            2 if bytes.len() < max => {
                let i = self.index(bytes.len() + 1);
                bytes.insert(i, self.draw() as u8);
                "insert"
            }
            3 if !bytes.is_empty() => {
                let i = self.index(bytes.len());
                let n = 1 + self.index(bytes.len() - i);
                bytes.drain(i..i + n);
                "delete"
            }
            4 if !bytes.is_empty() => {
                let width = [1, 2, 4, 8][self.index(4)].min(bytes.len());
                let i = self.index(bytes.len() - width + 1);
                let mut raw = [0u8; 8];
                raw[..width].copy_from_slice(&bytes[i..i + width]);
                let delta = 1 + self.index(35) as u64;
                let value = if self.index(2) == 0 {
                    u64::from_le_bytes(raw).wrapping_add(delta)
                } else {
                    u64::from_le_bytes(raw).wrapping_sub(delta)
                };
                bytes[i..i + width].copy_from_slice(&value.to_le_bytes()[..width]);
                "arithmetic"
            }
            5 if bytes.len() < max && !bytes.is_empty() => {
                let i = self.index(bytes.len());
                let n = (1 + self.index(bytes.len() - i)).min(max - bytes.len());
                let part = bytes[i..i + n].to_vec();
                let at = self.index(bytes.len() + 1);
                bytes.splice(at..at, part);
                "duplicate"
            }
            6 if !other.is_empty() => {
                bytes.truncate(self.index(bytes.len() + 1));
                let at = self.index(other.len());
                bytes.extend(other[at..].iter().take(max - bytes.len()));
                "crossover"
            }
            7 if !dictionary.is_empty() && bytes.len() < max => {
                let word = &dictionary[self.index(dictionary.len())];
                let at = self.index(bytes.len() + 1);
                let n = word.len().min(max - bytes.len());
                bytes.splice(at..at, word[..n].iter().copied());
                "dictionary"
            }
            _ => {
                if bytes.is_empty() && max > 0 {
                    bytes.push(self.draw() as u8);
                } else if !bytes.is_empty() {
                    let i = self.index(bytes.len());
                    bytes[i] = [0, 1, 127, 128, 255][self.index(5)];
                }
                "interesting_byte"
            }
        };
        Mutation {
            bytes,
            family: family.into(),
            rng_state: state,
        }
    }
}
