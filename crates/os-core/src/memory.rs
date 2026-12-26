//! The kernel's own memory, and the tables of the programs.
use crate::cpu::Alone;
use crate::start::{ALL, MOST, ROOM, STACK, STACK_PAGES, Tables};
use core::alloc::{GlobalAlloc, Layout};
use core::cell::RefCell;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use os_core::heap::Heap;
use os_core::maps::{self, Memory, NO_RUN, WRITE, look, map, unmap};
use os_core::pages::{PAGE, Pages};

/// The kernel's own small and large pieces lie here.
const HEAP: usize = 0xFFFF_FB00_0000_0000;
const HEAP_SIZE: usize = 64 << 30;
/// So many pages are only for the kernel: a program that wants much must not stop it.
const OURS: usize = 1024;

struct Store {
    pages: Pages<'static>,
    root: u64,
}

static STORE: Alone<RefCell<Option<Store>>> = Alone(RefCell::new(None));
/// A table that the processor knows has changed.
static CHANGED: AtomicBool = AtomicBool::new(false);
/// The kernel's own tables.
static ROOT: AtomicU64 = AtomicU64::new(0);

pub fn begin(pages: Pages<'static>, root: u64) {
    ROOT.store(root, Ordering::Relaxed);
    *STORE.0.borrow_mut() = Some(Store { pages, root });
    // Every program shares the upper half of the first table with us, so this part has to be there
    // before the first program.
    drop(alloc::boxed::Box::new(0u64));
}

fn with<T>(what: impl FnOnce(&mut Tables<'_, 'static>, u64) -> T) -> T {
    let mut store = STORE.0.borrow_mut();
    let s = store.as_mut().expect("the memory is not ready yet");
    what(&mut Tables { pages: &mut s.pages, offset: ALL }, s.root)
}

pub fn free() -> usize {
    with(|t, _| t.pages.free())
}

/// Something new may be made for a program.
pub fn enough() -> bool {
    free() > OURS
}

/// A page full of zeros for a program.
pub fn page() -> Option<u64> {
    with(|t, _| if t.pages.free() > OURS / 2 { t.empty() } else { None })
}

/// Pages full of zeros, one after the other. Gives the first place.
pub fn row(count: usize) -> Option<u64> {
    with(|t, _| {
        let at = if t.pages.free() > OURS / 2 + count { t.pages.take_row(count)? } else { return None };
        // SAFETY: these pages are ours alone.
        unsafe { ((ALL as usize + at * PAGE) as *mut u8).write_bytes(0, count * PAGE) };
        Some((at * PAGE) as u64)
    })
}

/// Normal memory, and not a device. The parts are as large as our tables make them.
pub fn is_memory(place: u64) -> bool {
    with(|t, root| place < MOST && look(t, root, ALL + place).is_some())
}

pub fn give(place: u64) {
    with(|t, _| t.pages.give(place as usize / PAGE));
}

/// Tells the processor to forget old tables.
pub fn changed() -> bool {
    CHANGED.swap(false, Ordering::Relaxed)
}

/// Also for who does not have the lock.
pub fn root() -> u64 {
    ROOT.load(Ordering::Relaxed)
}

/// The two stacks of another processor, see `cpu::start`. Below each one is a page that is not there.
pub fn stacks(processor: usize) -> bool {
    let top = STACK - processor as u64 * ROOM;
    with(|t, root| {
        (1..=STACK_PAGES).chain(STACK_PAGES + 2..STACK_PAGES + 10).all(|n| {
            let Some(page) = t.empty() else { return false };
            map(t, root, top - n * PAGE as u64, page, PAGE, WRITE | NO_RUN).is_ok()
        })
    })
}

/// The place in the memory that an address of the kernel means.
#[cfg(feature = "tries")]
pub fn place(address: u64) -> Option<u64> {
    with(|t, root| look(t, root, address)).map(|(at, _)| at)
}

/// All free pages, for a try.
#[cfg(feature = "tries")]
pub fn all_pages(what: impl FnOnce(&mut Pages)) {
    with(|t, _| what(t.pages));
}

/// The addresses of one program.
pub struct Space(u64);

impl Space {
    pub fn new() -> Option<Space> {
        with(|t, root| {
            let new = t.empty()?;
            // SAFETY: both are first tables. The upper half is the kernel's, in every program.
            unsafe { (&mut *t.table(new))[256..].copy_from_slice(&(&*t.table(root))[256..]) };
            Some(Space(new))
        })
    }

    pub fn root(&self) -> u64 {
        self.0
    }

    pub fn map(&self, address: u64, place: u64, may: u64) -> bool {
        with(|t, _| t.pages.free() > 8 && map(t, self.0, address, place, PAGE, may).is_ok())
    }

    /// So many new tables `map` needs for this address.
    pub fn missing(&self, address: u64) -> usize {
        with(|t, _| maps::missing(t, self.0, address))
    }

    pub fn unmap(&self, address: u64) {
        if with(|t, _| unmap(t, self.0, address)).is_some() {
            CHANGED.store(true, Ordering::Relaxed);
        }
    }

    pub fn look(&self, address: u64) -> Option<(u64, u64)> {
        with(|t, _| look(t, self.0, address))
    }
}

impl Drop for Space {
    fn drop(&mut self) {
        with(|t, _| maps::give_all(t, self.0));
    }
}

/// For tests: so many pieces the kernel has now, and so many pages that are free or in its store. Both stay
/// the same if nothing gets lost.
#[cfg(feature = "tries")]
pub fn kept() -> [u64; 2] {
    let store = PIECES.0.borrow().size(HEAP).div_ceil(PAGE);
    [COUNT.load(Ordering::Relaxed), (free() + store) as u64]
}

#[cfg(feature = "tries")]
static COUNT: AtomicU64 = AtomicU64::new(0);

struct Pieces;
static PIECES: Alone<RefCell<Heap>> = Alone(RefCell::new(Heap::new(HEAP, HEAP + HEAP_SIZE)));

// SAFETY: `more` maps new pages, or says that there are none.
unsafe impl GlobalAlloc for Pieces {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let more = |at: usize, size: usize| {
            with(|t, root| {
                let pages = size.div_ceil(PAGE);
                t.pages.free() > pages + 8
                    && (0..pages).all(|n| {
                        let Some(place) = t.empty() else { return false };
                        map(t, root, (at + n * PAGE) as u64, place, PAGE, WRITE | NO_RUN).is_ok()
                    })
            })
        };
        #[cfg(feature = "tries")]
        COUNT.fetch_add(1, Ordering::Relaxed);
        // SAFETY: see above.
        unsafe { PIECES.0.borrow_mut().take(layout, more) }
    }

    unsafe fn dealloc(&self, piece: *mut u8, layout: Layout) {
        #[cfg(feature = "tries")]
        COUNT.fetch_sub(1, Ordering::Relaxed);
        // SAFETY: it comes from `alloc`.
        unsafe { PIECES.0.borrow_mut().give(piece, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Pieces = Pieces;
