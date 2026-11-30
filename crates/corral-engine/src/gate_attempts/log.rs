use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

use anyhow::{Context, Result, ensure};
use jiff::Timestamp;

const LOG_WINDOW: u64 = 8 * 1024;
const LOG_LINES: usize = 200;

pub(super) fn last_output(file: &File) -> Option<Timestamp> {
    let metadata = file.metadata().ok()?;
    if metadata.len() == 0 {
        return None;
    }
    Timestamp::try_from(metadata.modified().ok()?).ok()
}

pub(super) fn read_window(
    mut log: File,
    before: Option<u64>,
    limit: Option<u64>,
) -> Result<(u64, u64, u64, String)> {
    let metadata = log.metadata().context("stat gate log")?;
    ensure!(metadata.is_file(), "gate log is not a regular file");
    let total = metadata.len().min(limit.unwrap_or(u64::MAX));
    let end = before.unwrap_or(total).min(total);
    let start = end.saturating_sub(LOG_WINDOW);
    log.seek(SeekFrom::Start(start))
        .context("seek gate log window")?;
    let mut bytes = Vec::with_capacity((end - start) as usize);
    log.take(end - start)
        .read_to_end(&mut bytes)
        .context("read gate log window")?;
    // Limit rendered rows as well as bytes. Keep an exact byte cursor for what was omitted.
    let content_end = bytes.len() - usize::from(bytes.last() == Some(&b'\n'));
    let first = bytes[..content_end]
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, byte)| **byte == b'\n')
        .nth(LOG_LINES - 1)
        .map_or_else(
            || {
                // If the byte cap split a UTF-8 scalar, leave it whole in the earlier
                // window. Align forward to stay within the byte cap.
                if start == 0 {
                    0
                } else {
                    bytes
                        .iter()
                        .take(3)
                        .take_while(|b| **b & 0xc0 == 0x80)
                        .count()
                }
            },
            |(at, _)| at + 1,
        );
    Ok((
        start + first as u64,
        start + bytes.len() as u64,
        total,
        String::from_utf8_lossy(&bytes[first..]).into_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    #[test]
    fn earlier_cursor_keeps_a_utf8_scalar_at_the_window_boundary() {
        let mut file = tempfile::tempfile().unwrap();
        // The default tail byte offset is two bytes into the four-byte scalar.
        let text = format!("prefix🧪{}", "x".repeat(LOG_WINDOW as usize - 2));
        file.write_all(text.as_bytes()).unwrap();
        let (start, end, total, tail) = read_window(file.try_clone().unwrap(), None, None).unwrap();
        let (head_start, head_end, _, head) = read_window(file, Some(start), None).unwrap();
        assert_eq!((head_start, head_end, end), (0, start, total));
        assert!(end - start <= LOG_WINDOW);
        assert!(head + &tail == text, "paging lost the multibyte marker");
    }
}
