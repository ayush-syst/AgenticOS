//! The first files, which our loader gives us in one piece ("newc" of cpio, as Linux wants it).

fn field(head: &[u8], n: usize) -> Option<usize> {
    let text = head.get(6 + 8 * n..14 + 8 * n)?;
    text.iter().try_fold(0, |all, c| Some(all << 4 | (*c as char).to_digit(16)? as usize))
}

/// All files with their names. It ends where the archive ends or is damaged.
pub fn files(archive: &[u8]) -> impl Iterator<Item = (&str, &[u8])> {
    let mut at = 0;
    core::iter::from_fn(move || {
        let head = archive.get(at..at + 110)?;
        if !head.starts_with(b"070701") {
            return None;
        }
        let (size, letters) = (field(head, 6)?, field(head, 11)?);
        let name = core::str::from_utf8(archive.get(at + 110..at + 110 + letters.checked_sub(1)?)?).ok()?;
        let from = (at + 110 + letters).next_multiple_of(4);
        let data = archive.get(from..from.checked_add(size)?)?;
        at = (from + size).next_multiple_of(4);
        (name != "TRAILER!!!").then_some((name, data))
    })
}

/// The bytes of a file. `None`: it is not there, or the archive is damaged.
pub fn file<'a>(archive: &'a [u8], name: &str) -> Option<&'a [u8]> {
    files(archive).find(|f| f.0 == name).map(|f| f.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_found_by_its_name() {
        let mut all = vec![];
        for (name, data) in [("init", &b"hello"[..]), ("empty", b""), ("TRAILER!!!", b"")] {
            all.extend(b"070701");
            (0..13).for_each(|n| all.extend(format!("{:08x}", [0, data.len(), name.len() + 1][usize::from(n == 6) + 2 * usize::from(n == 11)]).bytes()));
            all.extend(name.bytes());
            all.resize((all.len() + 1).next_multiple_of(4), 0);
            all.extend(data);
            all.resize(all.len().next_multiple_of(4), 0);
        }
        assert_eq!(file(&all, "init"), Some(&b"hello"[..]));
        assert_eq!(file(&all, "empty"), Some(&b""[..]));
        assert_eq!(file(&all, "other"), None);
        for end in 0..all.len() {
            assert!(file(&all[..end], "other").is_none()); // and it never breaks
        }
    }
}
