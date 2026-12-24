//! The driver for the screen. A program paints into its own memory, and says which part is new.
use crate::machine::Shared;
use crate::manager::{Service, serve};
use crate::{Answer, Handle, pack, unpack};
use alloc::vec;
use alloc::vec::Vec;
use os_core::abi::{error, right};
use os_core::pages::PAGE;

/// Width, height, dots from one line to the next, and 1 if red is in the lowest byte.
pub type Form = [u64; 4];

struct Picture {
    dots: Shared,
    form: Form,
    /// The memory of each program that paints, by the number of its channel.
    from: Vec<(u32, *const u32)>,
}

/// An empty message asks for the form of the screen. A message with a memory gives the place where
/// the program paints: a dot after the other, without gaps. After that, (x, y, width, height).
pub fn run(control: &Handle, memory: &Handle, form: Form) -> Answer<()> {
    serve(control, &mut Picture { dots: Shared::new(memory)?, form, from: vec![] })
}

impl Picture {
    fn ask(&mut self, who: &Handle, bytes: &[u8], given: Vec<Handle>) -> Answer<Vec<u8>> {
        let [width, height, line, _] = self.form.map(|n| n as usize);
        if let Some(memory) = given.first() {
            if self.from.iter().any(|(n, _)| *n == who.0) {
                return Err(error::VALUE);
            }
            let size = 4 * width * height;
            let at = crate::map(memory, size, right::READ)?;
            // Its owner pays for each page at the first use. If the owner can't, the kernel would end
            // us in the middle of our work. So this uses each page now, in a way that may fail.
            if (0..size).step_by(PAGE).any(|n| ask!(WAKE, at.wrapping_add(n), 0).is_err()) {
                // SAFETY: nobody else knows this address.
                let _ = unsafe { crate::unmap(at, size) };
                return Err(error::MEMORY);
            }
            self.from.push((who.0, at.cast()));
            return Ok(vec![]);
        }
        if bytes.is_empty() {
            return Ok(pack(&self.form));
        }
        let ([x, y, wide, high], _) = unpack::<4>(bytes).ok_or(error::VALUE)?;
        let from = self.from.iter().find(|(n, _)| *n == who.0).ok_or(error::VALUE)?.1;
        let (left, top) = ((x as usize).min(width), (y as usize).min(height));
        let (right, bottom) = (left.saturating_add(wide as usize).min(width), top.saturating_add(high as usize).min(height));
        for y in top..bottom {
            // SAFETY: `map` gave us so much memory. The owner may change it, and any bytes are good.
            let row = unsafe { core::slice::from_raw_parts(from.add(y * width + left).cast::<u8>(), 4 * (right - left)) };
            self.dots.write(4 * (y * line + left), row);
        }
        Ok(vec![])
    }
}

impl Service for Picture {
    fn message(&mut self, who: &Handle, bytes: &[u8], given: Vec<Handle>) -> Option<Vec<u8>> {
        Some(match self.ask(who, bytes, given) {
            Ok(mut answer) => {
                answer.splice(0..0, [0; 8]);
                answer
            }
            Err(e) => pack(&[e as u64]),
        })
    }

    fn gone(&mut self, who: &Handle) {
        let size = 4 * (self.form[0] * self.form[1]) as usize;
        self.from.retain(|(n, at)| {
            if *n == who.0 {
                // SAFETY: nobody else knows this address.
                let _ = unsafe { crate::unmap(at.cast_mut().cast(), size) };
            }
            *n != who.0
        });
    }
}
