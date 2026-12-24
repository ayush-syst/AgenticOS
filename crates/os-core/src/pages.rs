//! Who has which page of the memory. One bit for each page: 1 means that somebody has it.
pub const PAGE: usize = 4096;

pub struct Pages<'a> {
    used: &'a mut [u64],
    free: usize,
    /// No page before this word is free.
    from: usize,
}

impl<'a> Pages<'a> {
    /// At first, nothing is free. `used` needs one bit for each page.
    pub fn new(used: &'a mut [u64]) -> Pages<'a> {
        used.fill(!0);
        let from = used.len();
        Pages { used, free: 0, from }
    }

    /// Goes on with a list that somebody has filled in before.
    pub fn again(used: &'a mut [u64]) -> Pages<'a> {
        let free = used.iter().map(|w| w.count_zeros() as usize).sum();
        Pages { used, free, from: 0 }
    }

    pub fn free(&self) -> usize {
        self.free
    }

    /// The number of a page that nobody has. From now on, somebody has it.
    pub fn take(&mut self) -> Option<usize> {
        while let Some(word) = self.used.get_mut(self.from) {
            if *word != !0 {
                let bit = word.trailing_ones() as usize;
                *word |= 1 << bit;
                self.free -= 1;
                return Some(self.from * 64 + bit);
            }
            self.from += 1;
        }
        None
    }

    /// So many pages that nobody has, one after the other. Gives the first number.
    pub fn take_row(&mut self, count: usize) -> Option<usize> {
        let mut row = 0;
        for page in self.from * 64..self.used.len() * 64 {
            row = if self.used[page / 64] >> (page % 64) & 1 == 0 { row + 1 } else { 0 };
            if row == count {
                let first = page + 1 - count;
                (first..=page).for_each(|p| self.used[p / 64] |= 1 << (p % 64));
                self.free -= count;
                return Some(first);
            }
        }
        None
    }

    pub fn give(&mut self, page: usize) {
        let (word, bit) = (page / 64, 1 << (page % 64));
        assert!(self.used[word] & bit != 0, "page {page} is free already");
        self.used[word] &= !bit;
        self.free += 1;
        self.from = self.from.min(word);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_is_given_once() {
        let mut bits = [0; 4];
        let mut p = Pages::new(&mut bits);
        assert_eq!((p.take(), p.free()), (None, 0));
        let ours: Vec<usize> = [3, 5, 63, 64, 130, 255].into();
        ours.iter().for_each(|n| p.give(*n));
        for _ in 0..2 {
            assert_eq!(p.free(), 6);
            let got: Vec<_> = std::iter::from_fn(|| p.take()).collect();
            assert_eq!((got, p.free()), (ours.clone(), 0));
            ours.iter().rev().for_each(|n| p.give(*n));
        }
        let mut p = Pages::again(&mut bits);
        assert_eq!((p.free(), p.take()), (6, Some(3)));
    }

    #[test]
    #[should_panic = "page 7 is free already"]
    fn a_page_can_not_be_given_back_twice() {
        let mut bits = [0; 1];
        let mut p = Pages::new(&mut bits);
        p.give(7);
        p.give(7);
    }

    #[test]
    fn a_row_has_no_holes() {
        let mut bits = [0; 4];
        let mut pages = Pages::new(&mut bits);
        (3..200).filter(|p| *p != 70).for_each(|p| pages.give(p));
        assert_eq!(pages.take_row(67), Some(3));
        assert_eq!(pages.take_row(67), Some(71), "70 is a hole");
        assert_eq!((pages.take_row(63), pages.free()), (None, 62));
        assert_eq!((pages.take_row(62), pages.free(), pages.take()), (Some(138), 0, None));
        assert_eq!(pages.take_row(1), None);
    }
}
