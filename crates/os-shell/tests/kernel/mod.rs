//! The acceptance tests of Phase 2, milestones 1 to 4 (SPEC.md): our own kernel, without Linux.
//! `MASCOT_CORE` is the real image. `MASCOT_TRIES` has the same kernel, but it also does things that
//! no kernel should do. The option "opt/try" of QEMU says which one.
use super::*;

/// The usual machine, but with this image, so much memory, and with these options.
fn machine(image: &str, name: &str, memory: &str, more: &[&str], change: impl Fn(&str) -> Option<String>) -> Vm {
    let (usual, ours) = (std::env::var("MASCOT_IMAGE").unwrap(), std::env::var(image).unwrap_or(image.into()));
    let line: Vec<String> = qemu().replace(&usual, &ours).lines().filter_map(change).collect();
    Vm::start_line(&line.join("\n"), &format!("kernel-{name}"), None, &[&["-m", memory], more].concat())
}

fn as_usual(option: &str) -> Option<String> {
    Some(option.into())
}

fn try_it(what: &str) -> Vm {
    machine("MASCOT_TRIES", what, "256", &["-fw_cfg", &format!("name=opt/try,string={what}")], as_usual)
}

/// The number before this word on the serial line.
fn number(vm: &Vm, after: &str) -> u64 {
    let all = vm.serial();
    let (_, rest) = all.split_once(after).unwrap_or_else(|| panic!("no {after} in {all}"));
    rest.split_whitespace().next().unwrap().parse().unwrap()
}

#[test]
#[ignore = "needs QEMU"]
fn our_own_kernel_starts_shows_itself_and_turns_off() {
    let mut vm = machine("MASCOT_CORE", "start", "1024", &[], as_usual);
    vm.says("ready");
    let all = vm.serial();
    assert!(all.contains("MascotOS core ") && all.contains("screen: ready") && !all.contains("Linux"), "{all}");
    vm.says("first: the first program runs");
    assert!((1000..=1024).contains(&number(&vm, "memory: ")), "{all}");
    vm.until("the mascot", |vm| vm.screen().count([43, 94, 140]) > 2000);
    vm.picture("start");
    vm.says("desk: the desk is on the screen");
    // Its clock on the screen goes on.
    let before = vm.screen().dots;
    vm.until("the clock on the screen", |vm| vm.screen().dots != before);
    // Somebody types and clicks.
    vm.write("hello 42");
    vm.says("desk: typed: hello 42");
    let s = vm.screen();
    let (x, y) = (s.width / 4, s.dots.len() / s.width / 2);
    vm.click(x, y);
    vm.says("desk: click: ");
    let click = number(&vm, "desk: click: ");
    assert!((23..=26).contains(&click), "{click}");
    vm.picture("desk");
    let all = vm.off();
    assert!(all.contains("the power button: I turn off") && !all.contains("FAULT"), "{all}");
}

#[test]
#[ignore = "needs QEMU"]
fn every_page_is_given_once() {
    let mut vm = try_it("pages");
    vm.says("done: pages");
    let free = number(&vm, " MB, ");
    // 256 MB have 65,536 pages. Most of them have to be free.
    assert!((60_000..65_536).contains(&free), "{free}");
    let rounds = [number(&vm, "round 1: "), number(&vm, "round 2: ")];
    // The kernel itself took a few before the try.
    assert!(rounds[0] == rounds[1] && (free - 20..=free).contains(&rounds[0]), "{free} {rounds:?}");
}

#[test]
#[ignore = "needs QEMU"]
fn the_clock_goes_on_while_the_processor_sleeps() {
    let mut vm = try_it("clock");
    vm.says("done: clock");
    let (ours, slow) = (number(&vm, "clock: ") as i64, number(&vm, "firmware's clock: ") as i64);
    // Both clocks measure the same time inside the machine, so a busy computer changes nothing.
    assert!(ours >= 2000 && (ours - slow).abs() * 50 < ours, "{}", vm.serial());
    // The timer wakes it ten times in a second. Without sleep, this would be millions.
    let woke = number(&vm, "woke up ") as i64;
    assert!((1..=ours / 50).contains(&woke), "{}", vm.serial());
}

#[test]
#[ignore = "needs QEMU"]
fn a_mistake_in_the_kernel_is_shown_and_it_starts_again() {
    let all = [
        ("write to code", "writing where it is not allowed (number 14"),
        ("write to code elsewhere", "writing where it is not allowed (number 14"),
        ("write to a constant", "writing where it is not allowed (number 14"),
        ("run data", "running what is not a program (number 14"),
        ("run memory", "running what is not a program (number 14"),
        ("read nothing", "an address without memory (number 14"),
        ("endless stack", "an address without memory (number 14"),
        ("panic", "somebody wanted it"),
    ];
    // A few at the same time, because each one waits for 10 seconds at the end.
    for some in all.chunks(3) {
        let mut machines: Vec<_> = some.iter().map(|(what, says)| (try_it(what), what, says)).collect();
        for (vm, what, says) in &mut machines {
            vm.says("FAULT: ");
            vm.until("the reason", |vm| vm.serial().contains(**says));
            assert!(!vm.serial().contains(&format!("done: {what}")), "{}", vm.serial());
            vm.until("the red screen", |vm| vm.screen().count([110, 20, 30]) > 100_000);
            vm.picture("fault");
        }
        for (vm, ..) in machines {
            vm.ends(); // "-no-reboot": QEMU ends when the machine starts again
        }
    }
}

#[test]
#[ignore = "needs QEMU"]
fn after_a_mistake_it_really_comes_back() {
    let what = "name=opt/try,string=panic";
    let mut vm = machine("MASCOT_TRIES", "again", "256", &["-fw_cfg", what], |o| (o != "-no-reboot").then(|| o.into()));
    vm.until("the second start", |vm| vm.serial().matches("MascotOS core ").count() == 2);
}

#[test]
#[ignore = "needs QEMU"]
fn it_starts_with_little_and_much_memory_and_without_a_screen() {
    let mut machines = [("128", "virtio", 100..=128), ("3072", "virtio", 3000..=3072), ("256", "none", 200..=256)].map(|(memory, screen, size)| {
        // The one without a screen has no old keyboard, too.
        let keys = if screen == "none" { "i8042=off" } else { "i8042=on" };
        (machine("MASCOT_CORE", &format!("{memory}-{screen}"), memory, &["-vga", screen, "-machine", keys], as_usual), screen, size)
    });
    for (vm, screen, size) in &mut machines {
        vm.says("ready\n");
        assert!(size.contains(&number(vm, "memory: ")), "{}", vm.serial());
        assert_eq!(vm.serial().contains("screen: none"), *screen == "none", "{}", vm.serial());
        if *screen == "none" {
            vm.says("keys0 ended 6 times, so I leave it");
        }
    }
    for (vm, ..) in machines {
        assert!(!vm.off().contains("FAULT"));
    }
}

#[test]
#[ignore = "needs QEMU"]
fn a_changed_kernel_is_not_started() {
    let image = std::env::var("MASCOT_CORE").unwrap();
    let mut bytes = std::fs::read(&image).unwrap();
    let place = os_update::places(bytes.first_chunk().unwrap()).unwrap()[0];
    bytes[place.start as usize * 512 + os_update::PAYLOAD + 5000] ^= 1;
    let changed = image.replace(".img", "-changed.img");
    std::fs::write(&changed, bytes).unwrap();
    let mut vm = machine(&changed, "changed", "256", &[], as_usual);
    vm.says("I can't start the system");
    assert!(!vm.serial().contains("MascotOS core"), "{}", vm.serial());
    drop(vm);
    std::fs::remove_file(changed).unwrap();
}

/// Milestone 2. The tests themselves are in `os-program/src/bin/tries.rs` and run inside.
#[test]
#[ignore = "needs QEMU"]
fn programs_are_apart() {
    let mut vm = machine("MASCOT_TRIES", "programs", "256", &[], as_usual);
    vm.until("the end of the tests inside", |vm| ["DRIVERS: all passed", "FAULT: "].iter().any(|end| vm.serial().contains(end)));
    let all = vm.ends();
    assert!(all.contains("DRIVERS: all passed") && all.contains("there is no second disk") && !all.contains("FAULT: "), "{all}");
    assert!(all.contains("a name FORGED made a mistake") && !all.contains("\nFORGED"), "{all}");
    let count = all.matches("first: TEST ").count();
    assert!(count >= 11, "{count}");
    println!("inside our own kernel: {count} tests passed");
}

/// Milestone 3. The program inside ends the drivers in the middle of their work.
#[test]
#[ignore = "needs QEMU"]
fn drivers_come_back() {
    let file = std::env::temp_dir().join(format!("mascot-second-{}.img", std::process::id()));
    std::fs::write(&file, vec![0; 4 << 20]).unwrap();
    let mut vm = machine("MASCOT_TRIES", "drivers", "512", &["-drive", &format!("if=virtio,format=raw,file={}", file.display())], as_usual);
    for (n, color) in [[255, 0, 0], [0, 255, 0], [0, 0, 255]].into_iter().enumerate() {
        vm.until("the next picture", |vm| vm.serial().contains(&format!("look: {n}\n")) || vm.serial().contains("FAULT: "));
        assert!(!vm.serial().contains("FAULT: "), "{}", vm.serial());
        let s = vm.screen();
        assert_eq!(s.count(color), s.dots.len(), "all of the screen has this color");
        vm.press("ab");
        let (x, y) = (s.width / 4, s.dots.len() / s.width / 4);
        vm.click(x, y);
    }
    let all = vm.ends();
    assert!(all.contains("DRIVERS: all passed") && !all.contains("FAULT: "), "{all}");
    assert!(all.contains("disk1 ended 6 times, so I leave it"), "{all}");
    assert!(all.contains("TEST a program that wants too much: ok"), "{all}");
    assert_eq!(all.matches("screen0 ended").count(), 2, "only when the test stopped it: {all}");
    // What the program wrote is really in the file.
    let disk = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    for (sector, n) in [(100, 1), (200, 2), (1000, 9)] {
        let there = &disk[sector * 512..][..64 * 512];
        assert!(there.iter().enumerate().all(|(i, b)| *b == (i / 7) as u8 ^ n), "sector {sector}");
    }
}

/// Milestone 4. The programs inside are the same files as in the test with Linux.
#[test]
#[ignore = "needs QEMU"]
fn our_own_programs_run() {
    let vm = machine("MASCOT_OURS", "ours", "512", &[], as_usual);
    let all = vm.stops();
    assert!(all.contains("INSIDE: all passed") && !all.contains("FAULT: "), "{all}");
    for name in ["linux", "policy_engine", "storage", "wallet_service"] {
        let rest = all.split_once(&format!("INSIDE: test-{name}")).unwrap_or_else(|| panic!("no {name} in {all}")).1;
        let result = rest.lines().find(|l| l.contains("test result: ")).unwrap();
        assert!(result.contains("test result: ok. ") && !result.contains(" 0 passed"), "{name}: {result}");
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let there = all.split_once("the date is ").unwrap().1.lines().next().unwrap().trim().parse::<u64>().unwrap();
    assert!(now.abs_diff(there) < 3600, "{there} is not {now}");
}
