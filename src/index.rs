// Fixed input dictionary only. All candidates are verified with byte equality.
pub const SLOTS: usize = 1 << 19;

#[inline]
pub fn hash(bytes: &[u8]) -> usize {
    let mut x = bytes.len() as u64;
    for &b in bytes {
        x = x.wrapping_mul(0x100000001b3) ^ u64::from(b);
    }
    (x.wrapping_mul(0x9e3779b97f4a7c15) >> (64 - 19)) as usize
}
