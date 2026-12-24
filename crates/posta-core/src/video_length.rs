//! How long an MP4 or MOV video is, read from its header.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

/// Boxes looked at before giving up (a damaged file can hold millions).
const MAX_BOXES: usize = 1000;

/// The video's length, or `None` when the file doesn't say in a way Posta
/// reads (WebM, a streamed MP4, a damaged file). Reads a few bytes per box,
/// never the pictures.
pub fn video_length(path: &Path) -> Option<Duration> {
    let mut f = File::open(path).ok()?;
    let end = f.metadata().ok()?.len();
    let (start, end) = find(&mut f, b"moov", 0, end)?;
    let (start, _) = find(&mut f, b"mvhd", start, end)?;
    f.seek(SeekFrom::Start(start)).ok()?;
    let version = read::<4>(&mut f)?[0];
    // Two dates, then the units per second and the length in them.
    let (scale, units) = if version == 1 {
        read::<16>(&mut f)?;
        let scale = u32::from_be_bytes(read(&mut f)?);
        (scale, u64::from_be_bytes(read(&mut f)?))
    } else {
        read::<8>(&mut f)?;
        let scale = u32::from_be_bytes(read(&mut f)?);
        let units = u32::from_be_bytes(read(&mut f)?);
        // All ones: not known.
        (scale, if units == u32::MAX { 0 } else { units.into() })
    };
    if scale == 0 || units == 0 || units == u64::MAX {
        return None;
    }
    Some(Duration::from_millis(
        u64::try_from(u128::from(units) * 1000 / u128::from(scale)).ok()?,
    ))
}

fn read<const N: usize>(f: &mut File) -> Option<[u8; N]> {
    let mut b = [0; N];
    f.read_exact(&mut b).ok()?;
    Some(b)
}

/// Where the content of the first `kind` box between `at` and `end` is.
fn find(f: &mut File, kind: &[u8; 4], mut at: u64, end: u64) -> Option<(u64, u64)> {
    for _ in 0..MAX_BOXES {
        if at.checked_add(8)? > end {
            return None;
        }
        f.seek(SeekFrom::Start(at)).ok()?;
        let size = u32::from_be_bytes(read(f)?);
        let name: [u8; 4] = read(f)?;
        let (header, size) = match size {
            // To the end of the file.
            0 => (8, end - at),
            1 => (16, u64::from_be_bytes(read(f)?)),
            n => (8, n.into()),
        };
        let next = at.checked_add(size)?;
        if size < header || next > end {
            return None;
        }
        if &name == kind {
            return Some((at + header, next));
        }
        at = next;
    }
    None
}
