//! The memory a fetch works in: one block, handed out from the front and never taken
//! back, because a fetch keeps a few kilobytes and exits. A file is read into the free
//! memory, and only what the read brought is then taken, so few pages are ever touched.

pub struct Arena {
    free: &'static mut [u8],
}

impl Arena {
    pub fn new(memory: &'static mut [u8]) -> Self {
        Self { free: memory }
    }

    /// The first `len` free bytes, or all of them if there are fewer, to work in for a
    /// while. They stay free, and hold whatever was last written to them.
    pub fn scratch(&mut self, len: usize) -> &mut [u8] {
        let len = len.min(self.free.len());
        &mut self.free[..len]
    }

    /// Hands out the first `len` free bytes, as `scratch` left them, if there are as many.
    #[inline(never)]
    pub fn take(&mut self, len: usize) -> Option<&'static mut [u8]> {
        self.free.split_off_mut(..len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_stays_free_until_it_is_taken() {
        let mut arena = Arena::new(vec![0; 10].leak());
        arena.scratch(4).copy_from_slice(b"abcd");
        assert_eq!(arena.take(3).unwrap(), b"abc");
        assert_eq!(arena.scratch(1), b"d");
        assert_eq!(arena.scratch(100).len(), 7);
        assert!(arena.take(8).is_none());
        assert_eq!(arena.take(7).unwrap().len(), 7);
        assert_eq!(arena.take(0).unwrap(), b"");
    }
}
