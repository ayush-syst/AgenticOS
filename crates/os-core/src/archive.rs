//! The first files, which our loader gives us in one piece ("newc" of cpio, as Linux wants it).

fn field(head: &[u8], n: usize) -> Option<usize> {
    let text = head.get(6 + 8 * n..14 + 8 * n)?;
    text.iter().try_fold(0, |all, c| Some(all << 4 | (*c as char).to_digit(16)? as usize))
}

/// The bytes of a file. `None`: it is not there, or the archive is damaged.
pub fn file<'a>(archive: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let mut at = 0;
    loop {
        let head = archive.get(at..at + 110)?;
        if !head.starts_with(b"070701") {
            return None;
        }
        let (size, letters) = (field(head, 6)?, field(head, 11)?);
        let found = archive.get(at + 110..at + 110 + letters.checked_sub(1)?)?;
        let from = (at + 110 + letters).next_multiple_of(4);
        let data = archive.get(from..from.checked_add(size)?)?;
        if found == name.as_bytes() {
            return Some(data);
        }
        if found == b"TRAILER!!!" {
            return None;
        }
        at = (from + size).next_multiple_of(4);
    }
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
