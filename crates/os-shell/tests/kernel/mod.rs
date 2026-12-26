//! The acceptance tests of Phase 2, milestones 1 to 9 (SPEC.md): our own kernel, without Linux.
//! `MASCOT_CORE` is the real image, and `MASCOT_SMALL` the same without the
//! files for the voice. `MASCOT_TRIES` has the same kernel, but it also does things that
//! no kernel should do. The option "opt/try" of QEMU says which one.
use super::*;

#[path = "../../../os-program/tests/far/mod.rs"]
mod far;
mod cable;

/// A sound card that nobody can hear.
const SOUND: [&str; 4] = ["-audiodev", "none,id=sound", "-device", "virtio-sound-pci,audiodev=sound"];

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

/// The image with our own programs and their tests. They have somebody outside to talk with.
fn with_our_programs(name: &str, memory: &str, more: &[&str]) -> Vm {
    // For the virtual machine, this computer has the address 10.0.2.2.
    let outside = format!("name=opt/far,string=10.0.2.2:{}", far::start().port());
    machine("MASCOT_OURS", name, memory, &[&CABLE[..], &SOUND, &["-fw_cfg", &outside], more].concat(), as_usual)
}

/// The number before this word on the serial line.
fn number(vm: &Vm, after: &str) -> u64 {
    let all = vm.serial();
    let (_, rest) = all.split_once(after).unwrap_or_else(|| panic!("no {after} in {all}"));
    rest.split_whitespace().next().unwrap().parse().unwrap()
}

/// Milestones 1 and 6 to 9. The same tests as for Linux.
mod as_with_linux {
    #[test]
    #[ignore = "needs QEMU"]
    fn it_does_what_the_spec_says() {
        super::OURS.set(true);
        super::the_image_starts_and_does_what_the_spec_says();
    }

    #[test]
    #[ignore = "needs QEMU"]
    fn it_hears_and_speaks() {
        super::OURS.set(true);
        super::it_hears_what_somebody_says_and_answers_aloud();
    }

    #[test]
    #[ignore = "needs QEMU and the internet"]
    fn it_goes_online() {
        super::OURS.set(true);
        super::goes_online();
    }

    #[test]
    #[ignore = "needs QEMU"]
    fn it_remembers() {
        super::OURS.set(true);
        super::it_remembers_on_an_encrypted_disk();
    }

    #[test]
    #[ignore = "needs QEMU"]
    fn it_sleeps() {
        super::OURS.set(true);
        super::it_sleeps_and_asks_for_the_password();
    }

    #[test]
    #[ignore = "needs QEMU"]
    fn an_empty_battery() {
        super::OURS.set(true);
        super::an_empty_battery_turns_it_off_cleanly();
    }

    #[test]
    #[ignore = "needs QEMU and the planning model"]
    fn it_plans() {
        super::OURS.set(true);
        super::it_plans_inside_the_virtual_machine();
    }

    #[test]
    #[ignore = "needs QEMU and the planning model"]
    fn a_bad_model() {
        super::OURS.set(true);
        super::a_model_that_can_not_be_used_is_no_harm();
    }

    #[test]
    #[ignore = "needs QEMU"]
    fn a_forgotten_password() {
        super::OURS.set(true);
        super::a_forgotten_password_is_not_the_end();
    }

    #[test]
    #[ignore = "needs QEMU"]
    fn a_power_cut() {
        super::OURS.set(true);
        super::a_power_cut_loses_nothing();
    }

    #[test]
    #[ignore = "needs QEMU"]
    fn a_damaged_disk() {
        super::OURS.set(true);
        super::a_damaged_disk_is_not_set_up_anew();
    }

    #[test]
    #[ignore = "needs QEMU"]
    fn a_foreign_disk() {
        super::OURS.set(true);
        super::a_disk_that_is_not_ours_is_never_changed();
    }

    #[test]
    #[ignore = "needs QEMU"]
    fn a_newer_version() {
        super::OURS.set(true);
        super::a_newer_version_comes_in_after_a_yes();
    }

    #[test]
    #[ignore = "needs QEMU"]
    fn a_too_large_version() {
        super::OURS.set(true);
        super::a_version_that_is_too_large_for_an_old_disk_is_refused();
    }

    #[test]
    #[ignore = "needs QEMU"]
    fn a_bad_version() {
        super::OURS.set(true);
        super::a_bad_new_version_does_no_harm();
    }
}

/// Milestone 6. There is no mouse, and the user changes their mind on the first password screen.
#[test]
#[ignore = "needs QEMU"]
fn the_power_button_works_before_the_password() {
    let disk = std::env::temp_dir().join(format!("mascot-button-{}.img", std::process::id()));
    std::fs::copy(std::env::var("MASCOT_DISK").expect("start this with scripts\\appliance.ps1 test"), &disk).unwrap();
    let before = std::fs::read(&disk).unwrap();
    let no_mouse = |option: &str| Some(option.replace("virtio-tablet-pci", "virtio-keyboard-pci").replace("q35", "q35,i8042=off"));
    let more = ["-drive", &format!("if=virtio,format=raw,file={}", disk.display())];
    let mut vm = machine("MASCOT_CORE", "button", "1024", &more, no_mouse);
    vm.until("the password screen", |vm| vm.serial().contains("the password screen is on"));
    vm.tell("system_powerdown", json!({}));
    let all = vm.stops();
    assert!(all.contains("all is saved") && !all.contains("mistake") && !all.contains("FAULT: "), "{all}");
    assert!(std::fs::read(&disk).unwrap() == before, "nobody chose a password, but the disk was changed");
    std::fs::remove_file(disk).unwrap();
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
    // A few at the same time, because each one waits for 10 seconds and starts again. There, QEMU stands
    // still ("-no-shutdown"), so the picture stays until somebody has looked at it.
    for some in all.chunks(3) {
        let mut machines: Vec<_> = some.iter().map(|(what, says)| (machine("MASCOT_TRIES", what, "256", &["-fw_cfg", &format!("name=opt/try,string={what}"), "-no-shutdown"], as_usual), what, says)).collect();
        for (vm, what, says) in &mut machines {
            vm.says("FAULT: ");
            vm.until("the reason", |vm| vm.serial().contains(**says));
            assert!(!vm.serial().contains(&format!("done: {what}")), "{}", vm.serial());
            vm.until("the red screen", |vm| vm.screen().count([110, 20, 30]) > 100_000);
            vm.picture("fault");
        }
        for (mut vm, ..) in machines {
            vm.until("the next start", |vm| vm.tell("query-status", json!({}))["status"] == "shutdown");
            vm.tell("quit", json!({}));
            vm.ends();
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
        (machine("MASCOT_SMALL", &format!("{memory}-{screen}"), memory, &["-vga", screen, "-machine", keys], as_usual), screen, size)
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
    // With one processor, with a few, with more than this image uses, with one that never comes, and with
    // one whose clock is wrong.
    let mut machines = [(1, "nothing"), (2, "nothing"), (4, "nothing"), (12, "nothing"), (4, "one never comes"), (4, "a wrong clock")].map(|(count, what)| {
        let more = ["-smp", &count.to_string(), "-fw_cfg", &format!("name=opt/try,string={what}")];
        (count, what, machine("MASCOT_TRIES", &format!("programs-{count}{what}"), "512", &more, as_usual))
    });
    for (count, what, vm) in &mut machines {
        vm.until("the end of the tests inside", |vm| ["DRIVERS: all passed", "FAULT: "].iter().any(|end| vm.serial().contains(end)));
        let all = vm.serial();
        if *count == 1 {
            assert!(all.contains("only one processor"), "{all}");
        } else {
            assert!(all.contains("two processors worked at the same time"), "{all}");
            assert_eq!(number(vm, "processors: "), (*count).min(8), "{all}");
        }
        assert_eq!(all.matches("its clock is wrong").count(), usize::from(*what == "a wrong clock"), "{all}");
    }
    for (_, _, vm) in machines {
        all_passed(vm);
    }
}

fn all_passed(vm: Vm) {
    let all = vm.ends();
    assert!(all.contains("DRIVERS: all passed") && all.contains("there is no second disk") && !all.contains("FAULT: "), "{all}");
    assert!(all.contains("a name FORGED made a mistake") && !all.contains("\nFORGED"), "{all}");
    let count = all.matches("first: TEST ").count();
    assert!(count >= 19, "{count}");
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
    vm.until("the end of the pictures", |vm| ["type now", "FAULT: "].iter().any(|end| vm.serial().contains(end)));
    vm.press(&"ab".repeat(50));
    vm.click(5, 5);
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

/// Milestones 4 and 6. The programs inside are the same files as in the test with Linux. At the end, the
/// window and the service run, and each one comes back after a mistake.
#[test]
#[ignore = "needs QEMU"]
fn our_own_programs_run() {
    OURS.set(true);
    // The system disk can be changed, but QEMU forgets it. There is a newer system on another disk.
    let outside = format!("name=opt/far,string=10.0.2.2:{}", far::start().port());
    let newer = format!("if=virtio,format=raw,readonly=on,file={}", update("newer.update").display());
    // And a disk that begins like a planning model, and is not one.
    let model = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ours-model.gguf");
    std::fs::write(&model, [&b"GGUF"[..], &[0; 1 << 20]].concat()).unwrap();
    let model = format!("if=virtio,format=raw,readonly=on,file={}", model.display());
    let more = [&CABLE[..], &SOUND, &["-fw_cfg", &outside, "-drive", &newer, "-drive", &model]].concat();
    let system = std::env::var("MASCOT_OURS").unwrap();
    let mut vm = machine("MASCOT_OURS", "ours", "1024", &more, |o| Some(if o.contains(&system) { o.replace("readonly=on", "snapshot=on") } else { o.into() }));
    vm.until("the window and the service", |vm| ["the service came back: ok", "INSIDE: FAILED", "crashes: panicked", "FAULT: "].iter().any(|end| vm.serial().contains(end)));
    vm.tell("system_powerdown", json!({}));
    let all = vm.stops();
    assert!(all.contains("INSIDE: all passed") && !all.contains("FAULT: "), "{all}");
    for name in ["linux", "policy_engine", "storage", "wallet_service"] {
        let rest = all.split_once(&format!("INSIDE: test-{name}")).unwrap_or_else(|| panic!("no {name} in {all}")).1;
        let result = rest.lines().find(|l| l.contains("test result: ")).unwrap();
        assert!(result.contains("test result: ok. ") && !result.contains(" 0 passed"), "{name}: {result}");
    }
    assert!(all.contains("model: its file is damaged"), "{all}");
    let (_, rest) = all.split_once("update0 ended, so I start it again").expect(&all);
    assert!(rest.contains("house: update: there is"), "nobody asked the new one: {all}");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let there = all.split_once("the date is ").unwrap().1.lines().next().unwrap().trim().parse::<u64>().unwrap();
    assert!(now.abs_diff(there) < 3600, "{there} is not {now}");
}

/// Milestone 7. The test plays the network: bad packets, calls from outside, and nobody who answers.
#[test]
#[ignore = "needs QEMU"]
fn a_bad_network_does_no_harm() {
    let (how, answers) = cable::start();
    let more = ["-netdev", &how, CABLE[2], CABLE[3], "-fw_cfg", "name=opt/far,string=10.0.2.2:1"];
    let mut vm = machine("MASCOT_OURS", "refused", "512", &more, as_usual);
    vm.until("the answer", |vm| vm.serial().contains("INSIDE: nobody is there: ") || vm.serial().contains("FAULT: "));
    let all = vm.serial();
    assert!(all.contains("nobody is there: ok") && !all.contains(" ended"), "{all}");
    // If it says something to somebody who calls, it is "no" (RST).
    let answers = answers.lock().unwrap();
    assert!(!answers.is_empty() && answers.iter().all(|a| a.1 & 6 == 4), "{answers:?}");
}

/// Milestone 5. The first start sets the disk up and works until we cut the power. The next one has to
/// find all that was saved.
#[test]
#[ignore = "needs QEMU"]
fn our_own_kernel_remembers() {
    let file = std::env::temp_dir().join(format!("mascot-ours-{}.img", std::process::id()));
    let start = |name: &str, more: &str| with_our_programs(name, "512", &["-drive", &format!("if=virtio,format=raw,file={}{more}", file.display()), "-global", "virtio-sound-pci.streams=1"]);
    let mut new = vec![0; 24 << 20];
    new[..16].copy_from_slice(b"MASCOT NEW DISK\n");
    std::fs::write(&file, &new).unwrap();

    let mut vm = start("remembers-1", "");
    vm.until("the counter", |vm| vm.serial().contains(": saved 30") || vm.serial().contains("INSIDE: FAILED") || vm.serial().contains("FAULT: "));
    let first = vm.serial();
    drop(vm); // the power is cut
    assert!(first.contains("this card has only a speaker"), "{first}");
    assert!(first.contains("in state 1") && first.contains("disk1 ended, and all goes on") && first.contains(": saved 30"), "{first}");
    let last = |all: &str, after: &str| all.lines().rev().find_map(|l| l.split_once(after)?.1.trim().parse::<u64>().ok()).unwrap();
    let saved = last(&first, ": saved ");

    // Nothing can be read from outside. In so many random bytes, a word of 5 letters appears by chance.
    let raw = std::fs::read(&file).unwrap();
    let used: Vec<u8> = raw.chunks(4096).filter(|b| b.iter().any(|b| *b != 0)).flatten().copied().collect();
    assert!(used.len() > 2 << 20, "{}", used.len());
    for word in ["buy milk", "shopping", "Mascot", "numbers", "count.new", "three red", "7K2MQ-7K2", "secret"] {
        assert!(!used.windows(word.len()).any(|w| w == word.as_bytes()), "\"{word}\" can be read on the disk");
    }

    let all = start("remembers-2", "").stops();
    assert!(all.contains("in state 2") && all.contains("INSIDE: all passed") && !all.contains("FAULT: "), "{all}");
    let there = last(&all, "saved before: ");
    assert!(there >= saved, "{there} was there, but {saved} was saved");

    // A disk that we can't use is never changed: a damaged one, one that is read-only, one of the Linux
    // system, and one without a mark.
    let good = std::fs::read(&file).unwrap();
    for (name, state, more, change) in [
        ("damaged", 4, "", &(|d: &mut Vec<u8>| (4096..12288).for_each(|n| d[n] ^= 1)) as &dyn Fn(&mut Vec<u8>)),
        ("read-only", 4, ",readonly=on", &|_| {}),
        ("linux", 0, "", &|d| d[12] = b'1'),
        ("foreign", 0, "", &|d| d[..16].fill(0)),
    ] {
        let mut disk = good.clone();
        change(&mut disk);
        std::fs::write(&file, &disk).unwrap();
        let mut vm = start(&format!("remembers-{name}"), more);
        vm.until("the state of the disk", |vm| vm.serial().contains("INSIDE: the disk is in state") || vm.serial().contains("FAULT: "));
        assert!(vm.serial().contains(&format!("in state {state}")), "{name}: {}", vm.serial());
        drop(vm);
        assert!(std::fs::read(&file).unwrap() == disk, "{name}: it changed");
    }
    std::fs::remove_file(&file).unwrap();
}

/// A disk and its options for QEMU.
type Given<'a> = (&'a Path, &'a str);

/// Milestone 8. The computer starts from the recovery image, and these are its other disks.
fn recover(name: &str, disks: &[Given]) -> Vm {
    let recovery = image().replace(".img", ".recovery.img");
    let more: Vec<_> = disks.iter().flat_map(|(d, how)| ["-drive".into(), format!("if=virtio,format=raw,file={}{how}", d.display())]).collect();
    let mut vm = machine(&recovery, name, "1024", &more.iter().map(String::as_str).collect::<Vec<_>>(), as_usual);
    vm.says("this is a recovery disk");
    vm
}

#[test]
#[ignore = "needs QEMU"]
fn a_recovery_image_repairs_the_system() {
    OURS.set(true);
    let (system, disk) = (Installed::new("repair"), new_disk("repair"));
    let mut vm = system.start("repair-1", Some(&disk), &[]);
    vm.says("the password screen is on");
    vm.write(PASSWORD);
    vm.write(PASSWORD);
    vm.note_the_code();
    vm.write("Remember that buy milk");
    vm.state("Done");
    let lines = log_lines(&vm.off());

    // 3. Both systems are damaged. The second one is newer, and says that it worked before.
    let mut all = std::fs::read(&system.0).unwrap();
    let places = os_update::places(all.first_chunk().unwrap()).unwrap().map(|p| p.start as usize * 512);
    let newer = std::fs::read(update("newer.update")).unwrap();
    all[places[1]..][..newer.len()].copy_from_slice(&newer);
    all[places[1] + 512..][..512].copy_from_slice(&Tries { count: 1, good: true }.sector());
    places.iter().for_each(|p| all[p + 1_000_000] ^= 1);
    std::fs::write(&system.0, &all).unwrap();
    let mut vm = system.start("repair-2", Some(&disk), &[]);
    vm.says("I can't start the system");
    drop(vm);
    // And now the loader, too.
    let mut before = std::fs::read(&system.0).unwrap();
    before[2048 * 512..places[0]].fill(0);
    std::fs::write(&system.0, &before).unwrap();

    let foreign = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ours-repair-foreign.img");
    let somebodys: Vec<u8> = (0..4u32 << 20).map(|n| (n / 3) as u8).collect();
    std::fs::write(&foreign, &somebodys).unwrap();
    let data = std::fs::read(&disk).unwrap();
    let mut vm = recover("repair-3", &[(&foreign, ""), (&system.0, ""), (&disk, "")]);
    let (x, y) = vm.button("the button");
    vm.picture("ask");
    assert!(std::fs::read(&system.0).unwrap() == before, "nobody clicked");
    vm.click(x, y);
    vm.says("recovery: done");
    vm.until("the page after it", |vm| vm.screen().count(BODY) > 2000);
    vm.picture("done");
    vm.off();
    // 4. All others are as they were.
    assert!(std::fs::read(&foreign).unwrap() == somebodys && std::fs::read(&disk).unwrap() == data);
    std::fs::remove_file(foreign).unwrap();

    let mut vm = system.start("repair-4", Some(&disk), &[]);
    vm.unlock();
    assert!(log_lines(&vm.off()) >= lines);
}

#[test]
#[ignore = "needs QEMU"]
fn a_recovery_image_changes_nothing_when_it_is_not_sure() {
    OURS.set(true);
    let (one, two, data) = (Installed::new("sure-1"), Installed::new("sure-2"), new_disk("sure"));
    let before = places(&one.0);
    let all: [(&str, &[Given], &str); 3] = [
        ("none", &[(&data, "")], "I found no system disk of mine"),
        ("two", &[(&one.0, ""), (&two.0, "")], "I found two system disks"),
        ("read-only", &[(&one.0, ",readonly=on")], "The system disk can't be changed"),
    ];
    for (name, disks, says) in all {
        let mut vm = recover(&format!("sure-{name}"), disks);
        vm.says(says);
        vm.says("the password screen is on");
        vm.lamp("the sad mascot", SAD);
        vm.picture("trouble");
        // There is no button. Whoever clicks and types changes nothing.
        let s = vm.screen();
        vm.click(s.width * 3 / 4, s.dots.len() / s.width / 2);
        vm.write("repair");
        assert!(!vm.off().contains("recovery: done"));
    }
    assert!(places(&one.0) == before && places(&two.0) == before);
}
