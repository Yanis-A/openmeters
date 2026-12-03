// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! Monitors for bar mode on Windows, by friendly name, rescanned when Windows
//! reports a display change.
#![allow(unsafe_code)]

use super::message::Message;
use crate::ui::config::MonitorWidth;
use crate::ui::outputs::BarOutputEvent;
use std::collections::BTreeMap;
use std::time::Duration;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_TYPE, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HWND, LPARAM, LRESULT, LUID, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW,
    HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer,
    MONITORINFOF_PRIMARY, MSG, PostMessageW, RegisterClassW, SetTimer, WM_APP, WM_DISPLAYCHANGE,
    WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, w};

// Used only if the display-change listener cannot start.
const FALLBACK_RESCAN: Duration = Duration::from_secs(2);
const WM_RESCAN: u32 = WM_APP + 1;
const SETTLE_TIMER: usize = 1;
const SETTLE_MS: u32 = 500;
const SAFETY_TIMER: usize = 2;
const SAFETY_RESCAN_MS: u32 = 30_000;
const BUILT_IN_NAME: &str = "Built-in display";
const QUERY_ATTEMPTS: usize = 4;
const BASE_DPI: u32 = 96;

#[derive(Debug, Clone)]
pub(super) struct Monitor {
    pub id: u32,
    /// Unique among the connected monitors; what the settings store.
    pub name: String,
    pub primary: bool,
    pub handle: HMONITOR,
    /// The whole monitor, in physical pixels.
    pub rect: RECT,
}

/// The connected monitors, ordered by their GDI device name.
pub(super) fn scan() -> Vec<Monitor> {
    let friendly = friendly_names();
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: `collect` only runs during this call, while `handles` is borrowed for it.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut handles as isize));
    }
    let mut found: Vec<(String, Monitor)> = handles
        .into_iter()
        .filter_map(|handle| {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            // SAFETY: `info` is a MONITORINFOEXW whose cbSize says so.
            unsafe { GetMonitorInfoW(handle, &raw mut info.monitorInfo) }
                .as_bool()
                .then_some(())?;
            let device = wide(&info.szDevice);
            let name = friendly
                .get(&device)
                .cloned()
                .unwrap_or_else(|| fallback_name(&device));
            let monitor = Monitor {
                id: monitor_id(&device),
                name,
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                handle,
                rect: info.monitorInfo.rcMonitor,
            };
            Some((device, monitor))
        })
        .collect();
    found.sort_by(|(a, _), (b, _)| a.cmp(b));
    let names = unique_names(found.iter().map(|(_, m)| m.name.clone()).collect());
    found
        .into_iter()
        .zip(names)
        .map(|((_, monitor), name)| Monitor { name, ..monitor })
        .collect()
}

/// The names of the connected monitors, as `bar.monitor` stores them.
pub(crate) fn connected_names() -> Vec<String> {
    scan().into_iter().map(|monitor| monitor.name).collect()
}

/// The connected monitors' names and widths, in logical pixels (as `bar.height` is), for
/// the Layouts page's sketches.
pub(crate) fn widths() -> Vec<MonitorWidth> {
    scan()
        .into_iter()
        .map(|monitor| {
            let (mut dpi_x, mut dpi_y) = (BASE_DPI, BASE_DPI);
            // SAFETY: plain out-parameters; on failure the base DPI stays.
            let _ = unsafe {
                GetDpiForMonitor(monitor.handle, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y)
            };
            let physical = (monitor.rect.right - monitor.rect.left).max(0) as u32;
            MonitorWidth {
                width: logical_width(physical, dpi_x),
                name: monitor.name,
                primary: monitor.primary,
            }
        })
        .collect()
}

/// `physical` pixels at `dpi`, in logical pixels: the inverse of the bar height's scaling.
fn logical_width(physical: u32, dpi: u32) -> u32 {
    let dpi = u64::from(dpi.max(1));
    ((u64::from(physical) * u64::from(BASE_DPI) + dpi / 2) / dpi) as u32
}

unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: `scan` passes a live `Vec<HMONITOR>` for the duration of the enumeration.
    let handles = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
    handles.push(monitor);
    true.into()
}

fn header(
    kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
    size: usize,
    adapter: LUID,
    id: u32,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size as u32,
        adapterId: adapter,
        id,
    }
}

/// The active display paths. Asked again when the configuration changed
/// between sizing the buffers and filling them, as happens while a monitor is
/// being plugged in; giving up then would name every monitor "Display N".
fn active_paths() -> Option<Vec<DISPLAYCONFIG_PATH_INFO>> {
    for _ in 0..QUERY_ATTEMPTS {
        let (mut path_count, mut mode_count) = (0u32, 0u32);
        // SAFETY: plain out-parameters.
        let sized = unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        };
        if sized != ERROR_SUCCESS {
            return None;
        }
        let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> =
            (0..path_count).map(|_| Default::default()).collect();
        let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> =
            (0..mode_count).map(|_| Default::default()).collect();
        // SAFETY: the buffers hold the element counts passed with them.
        let queried = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        match queried {
            ERROR_SUCCESS => {
                paths.truncate(path_count as usize);
                return Some(paths);
            }
            ERROR_INSUFFICIENT_BUFFER => continue,
            _ => return None,
        }
    }
    None
}

/// GDI device name ("\\.\DISPLAY1") -> monitor name from its EDID.
fn friendly_names() -> BTreeMap<String, String> {
    let mut names = BTreeMap::new();
    let Some(paths) = active_paths() else {
        return names;
    };
    for path in &paths {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: header(
                DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(),
                path.sourceInfo.adapterId,
                path.sourceInfo.id,
            ),
            ..Default::default()
        };
        let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: header(
                DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(),
                path.targetInfo.adapterId,
                path.targetInfo.id,
            ),
            ..Default::default()
        };
        // SAFETY: each header leads a packet of the size it states.
        let read = unsafe {
            DisplayConfigGetDeviceInfo(&mut source.header) == 0
                && DisplayConfigGetDeviceInfo(&mut target.header) == 0
        };
        if !read {
            continue;
        }
        let built_in = [
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
        ]
        .contains(&target.outputTechnology);
        let name = match wide(&target.monitorFriendlyDeviceName) {
            _ if built_in => BUILT_IN_NAME.to_owned(),
            name if name.is_empty() => continue,
            name => name,
        };
        names.entry(wide(&source.viewGdiDeviceName)).or_insert(name);
    }
    names
}

fn wide(text: &[u16]) -> String {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

/// "\\.\DISPLAY2" -> "Display 2".
fn fallback_name(device: &str) -> String {
    match device.rsplit_once("DISPLAY") {
        Some((_, number)) if !number.is_empty() => format!("Display {number}"),
        _ => device.trim_start_matches(['\\', '.']).to_owned(),
    }
}

/// A stable id for a GDI device name (FNV-1a).
fn monitor_id(device: &str) -> u32 {
    device.bytes().fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

/// Numbers repeated names from the second one on: "SAMSUNG", "SAMSUNG (2)".
fn unique_names(names: Vec<String>) -> Vec<String> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    names
        .into_iter()
        .map(|name| {
            let count = seen.entry(name.clone()).or_default();
            *count += 1;
            match *count {
                1 => name,
                n => format!("{name} ({n})"),
            }
        })
        .collect()
}

/// How often the monitor showing `hwnd` refreshes.
pub(super) fn refresh_interval(hwnd: isize) -> Option<Duration> {
    // SAFETY: plain queries on a live window and its monitor; the structs carry their sizes.
    unsafe {
        let monitor = MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(monitor, &raw mut info.monitorInfo).as_bool() {
            return None;
        }
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let device = PCWSTR(info.szDevice.as_ptr());
        if !EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut mode).as_bool() {
            return None;
        }
        // 0 and 1 mean "the hardware default".
        let hertz = mode.dmDisplayFrequency;
        (hertz > 1).then(|| Duration::from_secs_f64(1.0 / f64::from(hertz)))
    }
}

/// Sends what changed between the monitors `known` and the connected ones.
/// False once nobody listens.
fn announce(sender: &async_channel::Sender<Message>, known: &mut BTreeMap<u32, String>) -> bool {
    let now: BTreeMap<u32, String> = scan().into_iter().map(|m| (m.id, m.name)).collect();
    let added = now.iter().filter_map(|(id, name)| match known.get(id) {
        None => Some((*id, name.clone(), BarOutputEvent::Added)),
        Some(old) if old != name => Some((*id, name.clone(), BarOutputEvent::Updated)),
        Some(_) => None,
    });
    let removed = known
        .iter()
        .filter(|(id, _)| !now.contains_key(id))
        .map(|(id, name)| (*id, name.clone(), BarOutputEvent::Removed));
    for (id, name, event) in removed.chain(added).collect::<Vec<_>>() {
        if sender
            .send_blocking(Message::BarOutput(id, Some(name), event))
            .is_err()
        {
            return false;
        }
    }
    *known = now;
    true
}

unsafe extern "system" fn listener(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_DISPLAYCHANGE {
        // SAFETY: posts to this live window, handled by the loop in `listen`.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_RESCAN, WPARAM(0), LPARAM(0)) };
    }
    // SAFETY: forwards the message this procedure received.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// A hidden top-level window: Windows tells only those of display changes.
fn listener_window() -> Option<HWND> {
    // SAFETY: registers a class whose procedure is `listener`, then creates an
    // invisible window of it; registering twice just fails harmlessly.
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = w!("OpenMetersDisplayListener");
        let window_class = WNDCLASSW {
            lpfnWndProc: Some(listener),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&window_class);
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()
    }
}

/// Rescans when Windows says the displays changed, a moment later so the
/// change settles, and every `SAFETY_RESCAN_MS` in case a notice is missed.
/// False if the listener could not start.
fn listen(sender: &async_channel::Sender<Message>, known: &mut BTreeMap<u32, String>) -> bool {
    let Some(window) = listener_window() else {
        return false;
    };
    // SAFETY: timers and messages of this thread's own window, destroyed at the end.
    unsafe {
        SetTimer(Some(window), SAFETY_TIMER, SAFETY_RESCAN_MS, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let still_listened = match (msg.message, msg.wParam.0) {
                (WM_RESCAN, _) => {
                    SetTimer(Some(window), SETTLE_TIMER, SETTLE_MS, None);
                    true
                }
                (WM_TIMER, SETTLE_TIMER) => {
                    let _ = KillTimer(Some(window), SETTLE_TIMER);
                    tracing::debug!("[ui] displays changed, rescanning monitors");
                    announce(sender, known)
                        && sender.send_blocking(Message::DisplaysChanged).is_ok()
                }
                (WM_TIMER, SAFETY_TIMER) => announce(sender, known),
                _ => {
                    DispatchMessageW(&msg);
                    true
                }
            };
            if !still_listened {
                break;
            }
        }
        let _ = DestroyWindow(window);
    }
    true
}

/// Announces monitors as bar outputs, then their changes, from a background thread.
pub(super) fn events(_: &()) -> async_channel::Receiver<Message> {
    let (sender, receiver) = async_channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name("openmeters-monitors".into())
        .spawn(move || {
            let mut known: BTreeMap<u32, String> = BTreeMap::new();
            if !announce(&sender, &mut known) || listen(&sender, &mut known) {
                return;
            }
            tracing::warn!("[ui] no display-change notices; rescanning monitors on a timer");
            while announce(&sender, &mut known) {
                std::thread::sleep(FALLBACK_RESCAN);
            }
        });
    if let Err(err) = spawned {
        tracing::error!("[ui] failed to start monitor scanner: {err}");
    }
    receiver
}

#[cfg(test)]
mod tests {
    use super::{fallback_name, logical_width, monitor_id, unique_names};

    #[test]
    fn repeated_monitor_names_are_numbered() {
        let names = ["SAMSUNG", "SAMSUNG", "Built-in display"].map(String::from);
        assert_eq!(
            unique_names(names.to_vec()),
            ["SAMSUNG", "SAMSUNG (2)", "Built-in display"]
        );
    }

    #[test]
    fn monitor_ids_are_stable_per_device() {
        assert_eq!(monitor_id(r"\\.\DISPLAY1"), monitor_id(r"\\.\DISPLAY1"));
        assert_ne!(monitor_id(r"\\.\DISPLAY1"), monitor_id(r"\\.\DISPLAY2"));
        assert_eq!(fallback_name(r"\\.\DISPLAY2"), "Display 2");
    }

    #[test]
    fn widths_are_logical_pixels() {
        assert_eq!(logical_width(2560, 96), 2560);
        // 150 % scale: 2560 physical pixels are 1707 logical ones.
        assert_eq!(logical_width(2560, 144), 1707);
        assert_eq!(logical_width(3840, 192), 1920);
        assert_eq!(logical_width(0, 96), 0);
        assert_eq!(logical_width(1920, 0), 1920 * 96);
    }
}
