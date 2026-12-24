//! The first program on our own kernel. It has everything that there is, and gives each other program
//! only what this one needs. All programs of now are in this one file, each with its own name.
#![cfg_attr(target_os = "uefi", no_main, no_std)]
extern crate alloc;

use alloc::vec;
use os_core::abi::{error, NEVER, SECOND, Wait, news, right};
use os_core::draw::{Color, Screen};
use os_program::clients::{Line, Picture, events};
use os_program::input::{KEY, PLACE};
use os_program::manager::{GIVEN_UP, Manager, drive, form, name};
use os_program::{Answer, Handle, Message, channel, end, format, log_to, map, now, receive, say, send, size, start, wait};

fn begin(from: Handle) {
    let Ok(mut m) = receive(&from) else { return };
    log_to(m.handles.remove(0));
    match name(&m.bytes.clone()) {
        "" => first(m),
        "desk" => {
            let done = desk(&from);
            say!("the desk ends: {done:?}");
            end(1)
        }
        name => drive(name, &from, m),
    }
}

os_program::program!(begin);

fn first(m: Message) {
    say!("the first program runs");
    let form = form(&m.bytes);
    let mut given = m.handles.into_iter();
    let (Some(files), Some(machine)) = (given.next(), given.next()) else { return };
    let Ok(at) = size(&files).and_then(|size| Ok((map(&files, size, right::READ)?, size))) else { return };
    // SAFETY: the kernel put the files there, and nobody can change them.
    let files = unsafe { core::slice::from_raw_parts(at.0, at.1) };
    let Some(me) = os_core::archive::file(files, "init") else { return };
    let mut manager = Manager::new(machine, None, given.next().zip(form), me);
    loop {
        let desk = channel().and_then(|[here, there]| {
            send(&there, b"desk", vec![os_program::log_copy()?])?;
            let desk = start("desk", me, 64 << 20, here)?;
            manager.serve(there, &["screen0", "keys0", "mouse0"]);
            Ok(desk)
        });
        manager.run();
        drop(desk);
        os_program::sleep(SECOND);
    }
}

const BACK: Color = [14, 24, 38];
const LIGHT: Color = [235, 242, 250];
/// What the letter keys mean, by their numbers. Only until the real window comes (milestone 6).
const ROWS: [(u64, &str); 4] = [(2, "1234567890-="), (16, "qwertyuiop[]"), (30, "asdfghjkl;'"), (44, "zxcvbnm,./")];

/// The mascot, a clock, what somebody types, and where the mouse is.
fn desk(manager: &Handle) -> Answer<()> {
    let mut picture = match Picture::new(manager) {
        Err(error::EMPTY | GIVEN_UP) => {
            say!("there is no screen");
            return receive(manager).map(|_| ());
        }
        other => other?,
    };
    let [width, height, _, red] = picture.form.map(|n| n as usize);
    let mut lines = vec![];
    for name in ["keys0", "mouse0"] {
        lines.extend(Line::new(manager, name));
    }
    let (letter, mut text, mut place, mut shown) = ((width / 480).clamp(1, 6), alloc::string::String::new(), [0usize; 2], NEVER);
    macro_rules! screen {
        () => {
            Screen { dots: &mut *picture.dots, width, height, line: width, red_first: red == 1 }
        };
    }
    let mut s = screen!();
    s.fill(BACK);
    s.mascot((width / 2, height * 2 / 5), height / 5);
    s.text(((width / 2).saturating_sub(64 * letter), height * 7 / 10), 2 * letter, LIGHT, "MascotOS");
    picture.show([0, 0, width, height])?;
    say!("the desk is on the screen");
    loop {
        let second = now() / SECOND;
        if second != shown {
            shown = second;
            let area = [width / 2 - (56 * letter).min(width / 2), height * 8 / 10, 30 * 8 * letter, 8 * letter];
            let mut s = screen!();
            s.area(area, BACK);
            s.text((area[0], area[1]), letter, LIGHT, &format!("Awake for {second} s"));
            picture.show(area)?;
        }
        let mut all: vec::Vec<_> = lines.iter().map(|l: &Line| Wait { handle: l.to.0, want: news::MESSAGE, got: 0 }).collect();
        let _ = wait(&mut all, (second + 1) * SECOND);
        for [kind, code, value] in all_events(&mut lines) {
            match (kind, code, value) {
                (PLACE, across @ 0..=1, at) => place[across as usize] = at as usize * [width, height][across as usize] / 0x8000,
                (KEY, 0x110, 1) => {
                    let [x, y] = place;
                    say!("click: {} {}", x * 100 / width, y * 100 / height);
                    screen!().oval((x, y), (4 * letter, 4 * letter), [90, 220, 140]);
                    picture.show([x.saturating_sub(4 * letter), y.saturating_sub(4 * letter), 8 * letter + 1, 8 * letter + 1])?;
                }
                (KEY, 28, 1) => {
                    say!("typed: {text}");
                    text.clear();
                }
                (KEY, 57, 1) => text.push(' '),
                (KEY, code, 1) => {
                    let key = ROWS.iter().find_map(|(first, row)| row.chars().nth(code.checked_sub(*first)? as usize));
                    text.extend(key);
                }
                _ => continue,
            }
            if kind == KEY {
                let area = [width / 8, height * 9 / 10, width * 3 / 4, 10 * letter];
                let mut s = screen!();
                s.area(area, BACK);
                s.text((area[0], area[1]), letter, LIGHT, &text);
                picture.show(area)?;
            }
        }
    }
}

/// From all lines. One whose driver is gone for ever says nothing more.
fn all_events(lines: &mut vec::Vec<Line>) -> vec::Vec<[u64; 3]> {
    let mut all = vec![];
    lines.retain_mut(|l| events(l).map(|e| all.extend(e)).is_ok());
    all
}
