//! Small and large pieces of memory for programs that need many. Every piece has the size of the
//! next power of two. A piece that comes back waits for the next one who wants the same size.
use crate::pages::PAGE;
use core::alloc::Layout;
use core::ptr::null_mut;

pub struct Heap {
    /// The first free piece of each size. In a free piece is the address of the next one.
    free: [usize; 48],
    next: usize,
    end: usize,
}

impl Heap {
    /// It may use the addresses from `start` to `end`.
    pub const fn new(start: usize, end: usize) -> Heap {
        Heap { free: [0; 48], next: start, end }
    }

    /// So many bytes it has taken so far. It never gives any back.
    pub const fn size(&self, start: usize) -> usize {
        self.next - start
    }

    fn kind(layout: Layout) -> usize {
        layout.size().max(layout.align()).max(16).next_power_of_two().trailing_zeros() as usize
    }

    /// `more` puts memory at these addresses, in full pages, and says if that worked. Null: there is
    /// no memory.
    ///
    /// # Safety
    /// `more` has to tell the truth.
    pub unsafe fn take(&mut self, layout: Layout, more: impl FnOnce(usize, usize) -> bool) -> *mut u8 {
        let kind = Heap::kind(layout);
        let size = 1usize << kind;
        let Some(&first) = self.free.get(kind) else { return null_mut() };
        if first != 0 {
            // SAFETY: a free piece holds the address of the next one.
            self.free[kind] = unsafe { *(first as *const usize) };
            return first as *mut u8;
        }
        let (at, room) = (self.next.next_multiple_of(size.clamp(PAGE, 1 << 21)), size.max(PAGE));
        if at.checked_add(room).is_none_or(|end| end > self.end) || !more(at, room) {
            return null_mut();
        }
        self.next = at + room;
        for piece in (at + size..at + room).step_by(size) {
            // SAFETY: `more` put memory there, and nobody else has it.
            unsafe { *(piece as *mut usize) = self.free[kind] };
            self.free[kind] = piece;
        }
        at as *mut u8
    }

    /// # Safety
    /// The piece comes from `take` with the same `layout`, and nobody uses it any more.
    pub unsafe fn give(&mut self, piece: *mut u8, layout: Layout) {
        let kind = Heap::kind(layout);
        // SAFETY: each piece has room for one address.
        unsafe { *piece.cast::<usize>() = self.free[kind] };
        self.free[kind] = piece as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_do_not_overlap_and_come_again() {
        let room = vec![0u8; 1 << 20];
        let start = (room.as_ptr() as usize).next_multiple_of(PAGE);
        let mut h = Heap::new(start, start + (900 << 10));
        let mut all: Vec<(usize, Layout)> = vec![];
        for round in 0..3 {
            for (size, align) in [(1, 1), (24, 8), (100, 64), (4096, 4096), (5000, 8), (70_000, 16), (3000, 1024)] {
                let layout = Layout::from_size_align(size, align).unwrap();
                let at = unsafe { h.take(layout, |_, _| true) } as usize;
                assert!(at != 0 && at.is_multiple_of(align.min(PAGE)), "round {round}: {size}");
                assert!(all.iter().all(|(a, l)| at + size <= *a || a + l.size() <= at), "{size} overlaps");
                all.push((at, layout));
            }
        }
        let next = h.next;
        let again: Vec<Layout> = all.drain(..).map(|(at, l)| { unsafe { h.give(at as *mut u8, l) }; l }).collect();
        for l in again {
            assert!(!unsafe { h.take(l, |_, _| panic!("it had enough")) }.is_null());
        }
        assert_eq!(h.next, next);
        let much = Layout::from_size_align(800 << 10, 8).unwrap();
        assert!(unsafe { h.take(much, |_, _| true) }.is_null(), "it is full");
        assert!(unsafe { h.take(Layout::new::<[u8; 40_000]>(), |_, _| false) }.is_null(), "no memory");
    }
}
