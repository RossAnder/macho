//! Text on its way to a file descriptor, gathered so that it goes out in one `write`.

use crate::sys;

pub struct Output<'a> {
    fd: usize,
    buf: &'a mut [u8],
    len: usize,
}

impl<'a> Output<'a> {
    /// An output that writes to `fd` when it is flushed, or when `buf` is full.
    pub fn new(fd: usize, buf: &'a mut [u8]) -> Self {
        Self { fd, buf, len: 0 }
    }

    pub fn push(&mut self, text: &[u8]) {
        match self.buf.get_mut(self.len..self.len + text.len()) {
            Some(room) => {
                room.copy_from_slice(text);
                self.len += text.len();
            }
            None => {
                self.flush();
                sys::write_all(self.fd, text);
            }
        }
    }

    /// Pushes the text in `piece`, whose last byte is its length. The whole piece is
    /// copied, which takes one load and one store where the text alone would take a call.
    pub fn push_piece(&mut self, piece: &[u8; 16]) {
        let len = usize::from(piece[15]);
        match self.buf[self.len..].first_chunk_mut() {
            Some(room) => {
                *room = *piece;
                self.len += len;
            }
            None => self.push(&piece[..len]),
        }
    }

    pub fn flush(&mut self) {
        sys::write_all(self.fd, self.text());
        self.len = 0;
    }

    /// What has been pushed since the last flush.
    pub fn text(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Seek};
    use std::os::fd::AsRawFd;

    #[test]
    fn text_arrives_whole_through_a_buffer_of_any_size() {
        let path = std::env::temp_dir().join(format!("macho-output-{}", std::process::id()));
        let mut file = std::fs::File::options().read(true).write(true).create_new(true).open(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let mut piece = *b"piece...........";
        piece[15] = 5;
        for size in 0..40 {
            file.set_len(0).unwrap();
            file.rewind().unwrap();
            let mut buf = vec![0; size];
            let mut out = Output::new(file.as_raw_fd() as usize, &mut buf);
            for text in ["one", "", "a longer run of text", "four"] {
                out.push(text.as_bytes());
                out.push_piece(&piece);
            }
            out.flush();
            let mut written = String::new();
            file.rewind().unwrap();
            file.read_to_string(&mut written).unwrap();
            assert_eq!(written, "onepiecepiecea longer run of textpiecefourpiece", "{size} bytes");
        }
    }
}
