//! How a program asks our kernel for something. The number of the call is in `rax`, and what it
//! needs is in `rdi`, `rsi`, `rdx`, `r10`, `r8` and `r9`. The answer is in `rax`: below zero, it is
//! an error. Everything that a program may use, it has as a handle: a number that only means
//! something in this one program.

macro_rules! numbers {
    ($(#[$doc:meta])* $name:ident: $kind:ty { $($(#[$what:meta])* $one:ident = $n:expr,)* }) => {
        $(#[$doc])*
        pub mod $name { $($(#[$what])* pub const $one: $kind = $n;)* }
    };
}

numbers! {
    /// `self` is handle 0 wherever a program is asked for.
    call: u64 {
        /// (code): this program is done.
        END = 0,
        /// (address or 0): this thread is done. The kernel writes a zero (4 bytes) there and wakes
        /// who sleeps on it. So others learn when its stack is free.
        END_THREAD = 1,
        /// (handle)
        CLOSE = 2,
        /// (handle, rights) -> handle. Never more rights than before.
        COPY = 3,
        /// (bytes) -> handle. All zero. It takes memory only where it is used.
        MEMORY = 4,
        /// (program, memory, offset, address or 0, bytes, rights) -> address
        MAP = 5,
        /// (program, address, bytes)
        UNMAP = 6,
        /// (program, address, bytes, rights)
        PROTECT = 7,
        /// (place for two handles)
        CHANNEL = 8,
        /// (channel, bytes, count, handles, count). The handles go away from the sender.
        SEND = 9,
        /// (channel, place, size, place for handles, size, place for the two real counts)
        RECEIVE = 10,
        /// (list of `Wait`, count, time) -> how many are true. Sleeps until one is.
        WAIT = 11,
        /// (name, bytes, limit of memory in bytes) -> handle. It ends at the latest when the program ends
        /// that made it.
        PROGRAM = 12,
        /// (program, first command, stack, handle): the handle goes over. Its number there is in `rdi`.
        START = 13,
        /// (first command, stack, value for `rdi`, thread's own data) -> number
        THREAD = 14,
        /// (address, value, time): sleeps if this value is there.
        SLEEP_ON = 15,
        /// (address, count) -> how many woke up
        WAKE = 16,
        /// -> billionths of a second since the start
        NOW = 17,
        /// (log, bytes, count)
        SAY = 18,
        EVENT = 19,
        /// (event, 0 or 1)
        SET = 20,
        /// (program, place for `Ended`)
        ENDED = 21,
        /// (program)
        STOP = 22,
        /// (log) -> free pages
        FREE = 23,
        /// (memory) -> bytes
        SIZE = 24,
        /// (address): where the thread has its own data
        OWN_DATA = 25,
        /// (machine, first, count) -> handle for these ports
        PORTS = 26,
        /// (ports, which of them, bytes: 1, 2 or 4) -> value
        IN = 27,
        /// (ports, which of them, bytes, value)
        OUT = 28,
        /// (machine, place, bytes) -> handle for the memory of a device
        DEVICE = 29,
        /// (machine, bytes, place for the place) -> handle for memory in one piece, for a device
        SHARED = 30,
        /// (machine, line, `MESSAGE_LINE` or `BUTTON`, place for address and value) -> handle for an event.
        /// The kernel sets it at each interrupt. A device that sends messages gets address and value.
        INTERRUPT = 31,
        /// (program) -> so many billionths of a second it had the processor
        RAN = 32,
        /// (address, bytes, first command): a call from outside of these addresses is not for us. The
        /// thread goes on at this command instead, on its helper's stack, with the address to go
        /// back to in `rcx`, the old stack in `r11`, and all other registers as they were.
        HELPER = 33,
        /// (end of the stack): the helper's stack for this thread. 0: its calls are for us.
        HELPER_STACK = 34,
        /// (program, 1 or 0): from now on it does not run, or it goes on. Not for the one who asks.
        HOLD = 35,
        /// (machine) -> handle for a copy of all lists of the firmware that have code
        LISTS = 36,
        /// -> so many processors run programs now
        PROCESSORS = 37,
    }
}

numbers! {
    error: i64 {
        /// There is no such handle, or it is for another kind of thing.
        HANDLE = -1,
        /// The handle does not allow this.
        RIGHT = -2,
        /// This address is not the program's own.
        ADDRESS = -3,
        VALUE = -4,
        MEMORY = -5,
        /// There is nothing to receive.
        EMPTY = -6,
        FULL = -7,
        /// The other side is gone.
        CLOSED = -8,
        TIME = -9,
        /// The place for the answer is too small.
        SMALL = -10,
        /// It has changed in the meantime.
        CHANGED = -11,
        CALL = -12,
    }
}

/// What an address may be. None can be written and run at the same time. The same memory can still lie at
/// two addresses.
pub fn may_be(rights: u32) -> Result<(), i64> {
    if rights & !(right::READ | right::WRITE | right::RUN) != 0 {
        Err(error::VALUE)
    } else if rights & right::WRITE != 0 && rights & right::RUN != 0 {
        Err(error::RIGHT)
    } else {
        Ok(())
    }
}

numbers! {
    right: u32 {
        READ = 1,
        WRITE = 2,
        RUN = 4,
        /// To copy the handle.
        COPY = 8,
        /// To send the handle to somebody else.
        GIVE = 16,
        ALL = 31,
    }
}

numbers! {
    /// What one can wait for.
    news: u32 {
        /// A message is there.
        MESSAGE = 1,
        /// There is room for a message.
        ROOM = 2,
        CLOSED = 4,
        ENDED = 8,
        SET = 16,
    }
}

/// The largest message, and the most handles in one.
pub const MESSAGE: usize = 64 << 10;
pub const GIFTS: usize = 8;
/// No old line: the device sends a message for an interrupt.
pub const MESSAGE_LINE: u64 = 256;
/// The power button. While nobody has this event, or if it is still set from the time before, the
/// kernel turns the computer off itself.
pub const BUTTON: u64 = 257;
/// So many things one `WAIT` can take.
pub const MOST_WAITS: u64 = 256;
/// Wait for ever.
pub const NEVER: u64 = u64::MAX;
/// In billionths.
pub const SECOND: u64 = 1_000_000_000;
/// Addresses of programs end here.
pub const END: u64 = 0x7FFF_FFFF_0000;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Wait {
    pub handle: u32,
    /// Any of these `news`. "Gone" and "ended" always count.
    pub want: u32,
    pub got: u32,
}

/// How a program ended.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Ended {
    /// See `why`.
    pub why: u64,
    /// The code, or the number of the fault.
    pub code: u64,
    /// Where it was, and which address it wanted.
    pub at: u64,
    pub wanted: u64,
}

numbers! {
    why: u64 {
        /// It still runs.
        NOT = 0,
        DONE = 1,
        FAULT = 2,
        STOPPED = 3,
        /// It used more memory than it may.
        MEMORY = 4,
    }
}

/// The first program ends with this code to start the computer again. 0 turns it off.
pub const AGAIN: u64 = 2;
