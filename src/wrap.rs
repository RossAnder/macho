//! Finds where to break a line of text that is too long for its column.

/// More than any real value needs. What follows the last of them is not broken.
const MAX: usize = 16;

/// The breaks in a line that arrives in parts, whose words may span several of them.
/// Every character counts as one cell.
pub struct Breaks {
    /// The cells a row has.
    room: usize,
    /// How many characters have been added.
    at: usize,
    /// Where the current row starts, and the last space in it.
    row: usize,
    space: Option<usize>,
    found: [usize; MAX],
    count: usize,
}

impl Breaks {
    pub fn new(room: usize) -> Self {
        Self { room, at: 0, row: 0, space: None, found: [0; MAX], count: 0 }
    }

    pub fn add(&mut self, text: &[u8]) {
        for &byte in text.iter().filter(|&&b| starts_char(b)) {
            if byte == b' ' {
                self.space = Some(self.at);
            }
            if self.at - self.row >= self.room && self.count < MAX {
                // At the last space, which the break replaces, or else inside the word.
                let space = self.space.take();
                self.found[self.count] = space.unwrap_or(self.at);
                self.count += 1;
                self.row = space.map_or(self.at, |space| space + 1);
            }
            self.at += 1;
        }
    }

    /// The characters that start a new row, counted from the start of the line. One that
    /// is a space is left out.
    pub fn found(&self) -> &[usize] {
        &self.found[..self.count]
    }
}

/// Whether `byte` starts a character in UTF-8: all but the continuation bytes do.
fn starts_char(byte: u8) -> bool {
    byte & 0xc0 != 0x80
}

/// The number of characters in UTF-8 `text`.
pub fn chars(text: &[u8]) -> usize {
    text.iter().filter(|&&b| starts_char(b)).count()
}

/// The index in `text` of the character with `n` before it, if there is one.
pub fn char_index(text: &[u8], n: usize) -> Option<usize> {
    text.iter().enumerate().filter(|&(_, &b)| starts_char(b)).nth(n).map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` broken for `room`, after arriving in parts of `part` bytes.
    fn wrapped(text: &str, room: usize, part: usize) -> Vec<String> {
        let mut breaks = Breaks::new(room);
        text.as_bytes().chunks(part).for_each(|part| breaks.add(part));
        let (mut rows, mut rest, mut at) = (Vec::new(), text, 0);
        for &next in breaks.found() {
            let (row, after) = rest.split_at(char_index(rest.as_bytes(), next - at).unwrap());
            rows.push(row.to_owned());
            rest = after.strip_prefix(' ').unwrap_or(after);
            at = next + after.len() - rest.len();
        }
        rows.push(rest.to_owned());
        rows
    }

    #[test]
    fn lines_break_at_spaces_and_only_when_too_long() {
        let os = "Fedora Linux 43 (Workstation Edition) x86_64";
        for part in [1, 3, 100] {
            assert_eq!(wrapped(os, 44, part), [os]);
            assert_eq!(wrapped(os, 43, part), ["Fedora Linux 43 (Workstation Edition)", "x86_64"]);
            assert_eq!(wrapped(os, 37, part), ["Fedora Linux 43 (Workstation Edition)", "x86_64"]);
            assert_eq!(wrapped(os, 36, part), ["Fedora Linux 43 (Workstation", "Edition) x86_64"]);
            assert_eq!(wrapped(os, 15, part), ["Fedora Linux 43", "(Workstation", "Edition) x86_64"]);
            assert_eq!(wrapped("", 5, part), [""]);
        }
    }

    #[test]
    fn a_word_longer_than_a_row_breaks_inside() {
        assert_eq!(wrapped("6.17.1-cachyos", 8, 1), ["6.17.1-c", "achyos"]);
        assert_eq!(wrapped("on spïïïïïke", 4, 2), ["on", "spïï", "ïïïk", "e"]);
    }

    #[test]
    fn no_row_is_too_long_and_no_text_is_lost() {
        let text = "a bc def · ghij klmno (pqrstu) vwxyz01 23456789 ïäö·";
        for room in 8..60 {
            let rows = wrapped(text, room, 1);
            assert!(rows.iter().all(|row| chars(row.as_bytes()) <= room), "{rows:?}");
            assert_eq!(rows.join(" "), text, "{room}");
        }
    }

    #[test]
    fn an_absurdly_long_line_stops_breaking() {
        let rows = wrapped(&"x".repeat(1000), 10, 7);
        assert_eq!((rows.len(), rows[MAX].len()), (MAX + 1, 1000 - 10 * MAX));
    }
}
