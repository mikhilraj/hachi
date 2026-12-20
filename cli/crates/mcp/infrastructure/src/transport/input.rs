//! Read at most one frame while keeping the next line available after overflow.
use std::io::{self, BufRead};

pub(super) enum BoundedLine {
    Eof,
    Line(String),
    TooLarge,
    InvalidUtf8,
}

pub(super) fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> io::Result<BoundedLine> {
    let mut acc: Vec<u8> = Vec::new();
    let mut too_large = false;
    let mut saw_any = false;

    loop {
        let buf = loop {
            match reader.fill_buf() {
                Ok(b) => break b,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        };
        if buf.is_empty() {
            if !saw_any {
                return Ok(BoundedLine::Eof);
            }
            if too_large {
                return Ok(BoundedLine::TooLarge);
            }
            return Ok(match String::from_utf8(acc) {
                Ok(s) => BoundedLine::Line(s),
                Err(_) => BoundedLine::InvalidUtf8,
            });
        }
        saw_any = true;

        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let chunk = &buf[..=pos];
            if !too_large {
                if acc.len() + chunk.len() > max_bytes {
                    too_large = true;
                    acc.clear();
                    acc.shrink_to_fit();
                } else {
                    acc.extend_from_slice(chunk);
                }
            }
            reader.consume(pos + 1);
            if too_large {
                return Ok(BoundedLine::TooLarge);
            }
            return Ok(match String::from_utf8(acc) {
                Ok(s) => BoundedLine::Line(s),
                Err(_) => BoundedLine::InvalidUtf8,
            });
        } else {
            let len = buf.len();
            if !too_large {
                if acc.len() + len > max_bytes {
                    too_large = true;
                    acc.clear();
                    acc.shrink_to_fit();
                } else {
                    acc.extend_from_slice(buf);
                }
            }
            reader.consume(len);
        }
    }
}
