#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Prng {
    pub seed: u16,
}

impl Prng {
    #[inline]
    pub const fn new(seed: u16) -> Self {
        Self { seed }
    }

    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u16 {
        let next = ((self.seed as u32 * 0x24a1 + 0x24df) & 0x7fff) as u16;
        self.seed = next;
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prng_matches_bullfrog_lcg() {
        let mut p = Prng::new(0);
        assert_eq!(p.next(), 0x24df);
        assert_eq!(p.next(), ((0x24dfu32 * 0x24a1 + 0x24df) & 0x7fff) as u16);
    }

    #[test]
    fn prng_stays_in_15_bit_range() {
        let mut p = Prng::new(0xffff);
        for _ in 0..1024 {
            assert!(p.next() <= 0x7fff);
        }
    }
}
