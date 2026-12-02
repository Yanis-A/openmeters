// SPDX-License-Identifier: GPL-3.0-or-later

//! A diagnostic log of the bar's exchanges with the Windows shell.
//!
//! Every AppBar message the bar sends, every notification it gets, every
//! placement and every system change it hears of (DPI, display, settings) goes
//! to `appbar.log` beside the settings, one timestamped line each, in local
//! time. It is there to match a glitch of the taskbar against what the bar did
//! at that moment. The file stays small: past its cap it starts over, keeping
//! the previous one as `appbar.old.log`.
#![allow(unsafe_code)]

use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use windows::Win32::Foundation::RECT;
use windows::Win32::System::SystemInformation::GetLocalTime;

const FILE: &str = "appbar.log";
const OLD_FILE: &str = "appbar.old.log";
/// Past this size the log starts over.
const CAP_BYTES: u64 = 2 * 1024 * 1024;

static PATH: LazyLock<Mutex<Option<PathBuf>>> =
    LazyLock::new(|| Mutex::new(Some(crate::persistence::config_dir().join(FILE))));

/// Appends one event to the log. A log that cannot be written is given up
/// quietly: the bar must work whatever happens to its log.
pub(super) fn event(text: impl AsRef<str>) {
    let Ok(mut path) = PATH.lock() else { return };
    let Some(file) = path.as_ref() else { return };
    if write_line(file, &stamped(now(), text.as_ref())).is_err() {
        tracing::warn!("[ui] the bar's log cannot be written; it stops");
        *path = None;
    }
}

/// `rect` as `left,top..right,bottom (width×height)`.
pub(super) fn rect(rect: RECT) -> String {
    format!(
        "{},{}..{},{} ({}x{})",
        rect.left,
        rect.top,
        rect.right,
        rect.bottom,
        rect.right - rect.left,
        rect.bottom - rect.top
    )
}

/// Local time as (year, month, day, hour, minute, second, millisecond).
type Stamp = (u16, u16, u16, u16, u16, u16, u16);

fn now() -> Stamp {
    // SAFETY: fills a plain struct.
    let t = unsafe { GetLocalTime() };
    (
        t.wYear,
        t.wMonth,
        t.wDay,
        t.wHour,
        t.wMinute,
        t.wSecond,
        t.wMilliseconds,
    )
}

fn stamped((y, mo, d, h, mi, s, ms): Stamp, text: &str) -> String {
    let mut line = String::with_capacity(text.len() + 26);
    let _ = write!(
        line,
        "{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}.{ms:03} {text}"
    );
    line.push('\n');
    line
}

fn write_line(path: &Path, line: &str) -> std::io::Result<()> {
    if std::fs::metadata(path).is_ok_and(|meta| needs_rotation(meta.len())) {
        let _ = std::fs::rename(path, path.with_file_name(OLD_FILE));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())
}

fn needs_rotation(len: u64) -> bool {
    len >= CAP_BYTES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_carry_a_local_timestamp() {
        assert_eq!(
            stamped((2026, 12, 2, 0, 7, 5, 42), "ABM_NEW accepted"),
            "2026-12-02 00:07:05.042 ABM_NEW accepted\n"
        );
    }

    #[test]
    fn rects_show_their_size() {
        let r = RECT {
            left: 0,
            top: -1080,
            right: 1920,
            bottom: -980,
        };
        assert_eq!(rect(r), "0,-1080..1920,-980 (1920x100)");
    }

    #[test]
    fn the_log_starts_over_past_its_cap() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE);
        std::fs::write(&path, vec![b'x'; CAP_BYTES as usize]).expect("fill");
        write_line(&path, "fresh\n").expect("write");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "fresh\n");
        let old = std::fs::metadata(dir.path().join(OLD_FILE)).expect("old kept");
        assert_eq!(old.len(), CAP_BYTES);
        assert!(!needs_rotation(CAP_BYTES - 1));
    }
}
