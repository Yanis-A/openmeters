# Sightline Meters

<img src="packaging/windows/icon-1024.png" width="96" alt="Sightline Meters icon">

Audio meters for Windows, at a glance in a bar across your screen:
spectrogram, spectrum, loudness, oscilloscope, waveform and stereometer,
fed by whatever your computer plays.

Sightline Meters is an unofficial Windows fork of
[OpenMeters](https://github.com/httpsworldview/openmeters) by Maika
Namuo, fast and professional audio metering for Linux. The meters
themselves (the DSP and the visuals) are OpenMeters' work; this fork
makes them run on Windows and adds the features listed below.

> [!NOTE]
> OpenMeters is Linux-only by design and does not support Windows.
> Please report issues with Sightline Meters
> [here](https://github.com/Yanis-A/sightline-meters/issues), not upstream.
> On Linux, use [OpenMeters](https://github.com/httpsworldview/openmeters).

![OpenMeters in action (upstream demo)](https://github.com/user-attachments/assets/36fda58f-fe6c-4617-9a7a-ce413c1e925e)

*The meters in action, from OpenMeters' own demo.*

## Install

1. Download `sightline-meters-…-windows-x86_64.zip` from the
   [latest release](https://github.com/Yanis-A/sightline-meters/releases/latest)
   and extract it anywhere.
2. Double-click `install.cmd`. It installs Sightline Meters for your user,
   with no administrator rights, and adds it to the Start menu, so
   typing *Sightline Meters* in Windows Search finds it. Run it again to
   update; it closes a running copy first.

You can also run `sightline-meters.exe` straight from the extracted
folder without installing anything.

The program is not code-signed, so Windows SmartScreen may warn on the
first launch: **More info → Run anyway**.

To uninstall, run `install.cmd -Uninstall` from a terminal in the
extracted folder. Your settings stay in `%APPDATA%\Sightline Meters`.

**Requirements:** Windows 10 or 11, 64-bit. Capturing single
applications needs Windows 10 version 2004 or newer. Any DirectX 12
graphics card works; without one, Windows' software renderer (WARP)
takes over.

**Coming from the OpenMeters-named builds?** The installer removes the
old install, and on its first start Sightline Meters copies your settings
and themes from `%APPDATA%\openmeters`, which it leaves untouched.

## What this fork adds

On top of OpenMeters:

- **Runs on Windows.** WASAPI capture of any output (by loopback) or
  input, per-application capture, DirectX 12 rendering.
- **Bar mode as a Windows AppBar** on any monitor, top or bottom: its
  strip is reserved like the taskbar's, so maximized windows stay clear
  of it. It steps behind full-screen games and videos and stops drawing
  while hidden, follows monitors being plugged or unplugged, and takes
  its strip back if Explorer restarts.
- **A right-click menu** with every action and its shortcut, opened at
  the pointer: the visual's settings, settings, bar mode, always on top,
  pause, pop out, edit layout, the Layouts page (ready-made and saved
  layouts, a random one, the previous one back, reset, save), shortcuts,
  quit.
- **Alt + drag** moves or resizes borderless windows; **Always on top**
  keeps the meters above other windows.
- **One settings window** with a sidebar (General, Audio, Bar,
  Appearance, then a page per visual), everyday settings first and the
  technical ones under Advanced, in a calm neutral look of its own that
  stays readable whatever the meters' theme. It opens on the monitor
  you are working on.
- **Themes from a few colours**: a background and one or two accents
  generate every visual's palette, in an *Audio* style (meaningful
  colours, such as loudness zones) or a *Design* style (theme colours
  only), with ready-made themes.
- **FL Studio themes**: import any installed, saved or downloaded
  `.flstheme`, or show FL Studio's active theme over yours while FL is
  open, with the background read off FL's own top bar. Your theme comes
  back once FL is closed or minimized.
- **Lighter by default**: 60 FPS instead of the display's rate (less than
  half the CPU on a 144 Hz monitor; *Match main display* stays
  available), and nothing polled in the background.
- **Different defaults**: the stereometer opens as a goniometer
  (Lissajous diamond).
- **An installer and an icon** of its own.

## Features

### General

- Audio capture (WASAPI)
  - **Devices**: any output, captured by loopback, or any input
    (microphone, audio interface), or the default output.
  - **Applications**: per-application capture, each enabled application
    captured on its own and summed. While no running application is
    disabled, the default output is captured as a whole, system sounds
    included.
  - New applications and device changes are picked up within a second;
    unplugging and replugging a device recovers on its own.
- Windows
  - A normal desktop window, or bar mode (above).
  - Pop-out windows for individual visuals.
  - 30, 60 (default) or 120 FPS, or the display's refresh rate.
  - Window decorations on or off; always on top.
- Appearance and settings
  - Colour themes, ready-made or generated from a few colours, and FL
    Studio themes.
  - Configurable background colour.
  - Settings saved as editable JSON, reloaded live when edited by hand.

### Visuals

- **Loudness**
  - BS.1770-5 K-weighted short-term, momentary, and integrated modes.
  - True Peak meter mode.
  - Fast and slow K-weighted RMS dB meter modes.
- **Oscilloscope**
  - Selectable left, right, mid/mono, side, or `none` channel traces.
  - Selectable trigger source, including channel-dependent triggering
    for independently stable traces.
  - A stable waveform trigger that uses autocorrelation period
    estimation and waveform template correlation (often called
    "pitch-following" or "phase-locking" in other applications).
  - Selectable cycle count in stable trigger mode.
  - Zero-crossing trigger for traditional scope behaviour.
- **Spectrogram**
  - Selectable source: left, right, mid/mono (default), side, or none.
  - A multitude of window types, lengths, and hop sizes.
  - Classic STFT rendering.
  - Time-frequency reassignment (similar to Wave Candy's "Enhanced
    frequency" mode, or MiniMeters' "Sharper" mode).
  - Click-and-hold crosshair with frequency, note, and time tooltip.
  - Piano-roll overlay.
  - Frequency-axis zoom and pan.
  - ERB, logarithmic, and linear frequency scales.
  - Adjustable colour map, stop positions, and stop spreads.
- **Spectrum analyzer**
  - A multitude of window types, lengths, and hop sizes.
  - Selectable primary and secondary source: left, right, mid, side,
    or none.
  - Raw or IEC 61672-1 A-weighted display.
  - Peak label with frequency, note, and level.
  - No averaging, exponential averaging, or peak hold.
  - ERB, logarithmic, and linear frequency scales.
  - Line or bar display with adjustable colour map.
- **Stereometer**
  - L/R vector display in Lissajous (goniometer) or dot-cloud modes.
  - Frequency-band dot-cloud mode with low/mid/high bands.
  - Single-band or low/mid/high phase-correlation meter.
  - Adjustable correlation window.
  - Adjustable dot-cloud scale, rotation, channel flip, unipolar fold,
    dot size, and grid.
- **Waveform**
  - Selectable left, right, mid/mono, side, or `none` channel lanes.
  - Adjustable scroll speed.
  - Optional low/mid/high band-level history overlay, clipped out at
    the history floor.
  - Colour by low/mid/high band balance, loudness, or a static colour.

## Usage

Right-click any visual for a menu of every action. Settings → General
lists every shortcut and mouse gesture.

### Everywhere

| Shortcut | Action |
| --- | --- |
| right click on a visual | Open the menu: the visual's settings, settings, bar mode, always on top, pause, pop out, edit layout, the Layouts page (layouts, random, previous, reset, save), shortcuts, quit. |
| `ctrl+shift+h` | Open or close the settings; while they are open, drag visuals to rearrange them. |
| `p` | Pause or resume the meters. |
| `ctrl+space` | Pop out the hovered visual, or dock the focused pop-out. |
| `q` twice | Quit. |

### Windows and bar

| Gesture | Action |
| --- | --- |
| `alt` + drag | Move a borderless window, or resize it from near an edge. |
| drag the bar's inner edge | Change the bar's height. |

### Spectrogram

| Gesture | Action |
| --- | --- |
| left click and hold | Show the crosshair and frequency/note/time tooltip; highlight the matching piano key. |
| `ctrl` + scroll | Zoom the frequency axis. |
| middle click + drag, or `ctrl` + left click + drag | Pan the frequency axis while zoomed in. |

### Loudness

| Gesture | Action |
| --- | --- |
| double click | Reset integrated LUFS and its loudness range. |

### Layouts

A layout is a row of visuals saved by name. A layout saved from the bar
also keeps the bar's height, edge and monitor. Ready-made layouts come
with Sightline; your own are the ones you save.

- **Layouts ›** in the right-click menu opens a page with the layout
  tools at the top (**Random layout**, **Restore previous layout**,
  **Reset layout**, **Save current layout as…**), then the layouts in
  groups, one group open at a time. It lists only the layouts that fit
  the mode in use.
- **Random layout** applies a ready-made layout that fits the mode in
  use, never the one on show. Your own layouts are never picked.
- **Restore previous layout** puts back what the last layout replaced:
  the row, and in the bar its height, edge and monitor. That last layout
  may come from the Layouts page, the menu, Random layout, Reset layout
  or a `--layout` sent to a running Sightline (the first launch records
  nothing). It keeps one level: restoring again goes back and forth,
  until Sightline closes. It never switches between bar and window.
  `ctrl+z` while editing the layout still undoes only changes to the row.
- **Settings → Layouts** lists **My layouts** first, then the ready-made
  ones by category. Each layout shows a sketch of its visuals at the
  proportions of the mode in use. Your own layouts have **Rename** and
  **Delete**.
- Ready-made layouts are read-only, and their names are reserved: you
  cannot save or rename a layout to one of them. If one of your layouts
  already holds such a name, it keeps priority, and `--layout` finds it.
- The ready-made layouts, by category:
  - **Overview**: *Default*, *Default mirrored* (the same row, reversed).
  - **Stereo**: *Stereo width* (what is wide, and where in the
    spectrum), *Phase & mono* (does the mix hold in mono).
  - **Loudness**: *Loudness* (four readouts and a waveform coloured by
    level), *Master check* (integrated, true peak, tonal balance, stereo).
  - **Frequencies**: *Resonance hunt* (peak hold with the peak's
    frequency), *Noise hunt* (down to −140 dB, for hiss and hum),
    *Notes & pitch* (a piano roll beside a fine spectrogram).
  - **Dynamics**: *Transients & punch* (a fast and a slow waveform, true
    peak beside RMS).
  - **Solo**: *Spectrogram solo*, *Spectrum solo*, *Waveform solo*.
  - **Listening**: *Listening bars*, *Listening flow*.

  A ready-made layout sets only what its question needs; every other
  setting keeps your own tuning of that visual. The focused visuals take
  most of the row, the others stay on screen, small.
- **Reset layout** applies **Default**. It shows every visual once, in
  the default order, and keeps each one's settings.

### Launching with a layout

Save a layout from **Settings → Layouts**, then start Sightline with it:

```
sightline-meters.exe --layout "Reel EDM"
sightline-meters.exe "--layout=Reel EDM"
```

`--layout "<name>"` and `--layout=<name>` are the same; quote a name
with spaces. The name is matched without regard to case. Your own
layouts live in `%APPDATA%\Sightline Meters\layouts\`, one JSON file
each; the ready-made layouts are built in.

Only one Sightline runs at a time. If one is already running, a launch
with `--layout` hands the layout over to it and exits, so there is never
a second bar. A handover never takes the focus, in window or bar mode:
a minimized window is restored without being activated. Only a launch
without `--layout` brings the running Sightline to the front.

The launch exits with one of these codes:

| Code | Meaning |
| --- | --- |
| 0 | applied and on screen |
| 1 | bad command line |
| 2 | unknown layout, with `unknown layout: "<name>"` on stderr |
| 3 | no answer from the running instance, or the layout not on screen in time |
| 4 | saved monitor not connected, applied on the settings' monitor |
| 5 | failed to start |

When the code arrives depends on whether Sightline is already running:

- **No instance running.** The launched process is the app. Only a bad
  command line (1) or an unknown name (2) returns at once, before any
  window opens. Otherwise its exit code (0, or 5 if it fails to start)
  arrives only when Sightline closes: do not wait for it.
- **An instance running.** The launch hands the layout over and returns
  0, 2, 3 or 4 within about 2.5 s. If that instance is closing, the
  launch first waits up to 5 s for it to finish, so allow about 8 s in
  all.

Also:

- Release builds use the Windows subsystem, so stderr reaches a caller
  only if it redirects it. The exit code is the contract.
- A first launch whose saved monitor is not connected starts on the
  settings' monitor and shows a note. It is the running app, so it
  cannot return 4: if you need the code, call `--layout` again once the
  window is up.
- Right after closing Sightline (for example with `WM_CLOSE`), wait for
  its process to exit before launching it again, or retry once after a
  3: until it is gone, a launch can still find the closing window and
  answer 3.
- A second handover that arrives before the first layout is on screen
  makes the first launch exit 3. This is deliberate: that layout never
  shows.
- A bar with no monitor detected never reports on screen, so its launch
  exits 3.
- A bar behind a full-screen application reports "on screen" before it
  has its strip.

#### For VertiRec

VertiRec must call `--layout "<name>"` on a running instance to change
its layout, rather than adopting the running instance silently. The call
is safe: there is only ever one instance, and the call hands the layout
over and exits with its code.

The reliable recipe:

1. If Sightline is not running, launch it with `--layout "<name>"` and
   do not wait for it to exit. Treat an exit within about 1 s with code 1
   or 2 as an error.
2. Once its window is up, or whenever Sightline is already running, call
   `--layout "<name>"` again and read 0, 2, 3 or 4.

## Settings

Everything is set in the settings window (`ctrl+shift+h`, or **Settings…**
in the right-click menu). Settings are also stored as
`%APPDATA%\Sightline Meters\settings.json`, with themes in its `themes`
folder; both can be edited by hand and reload while the app runs.

- Values outside the settings window's ranges are accepted. Unknown keys
  are logged and dropped; invalid or out-of-range values are logged and
  replaced with defaults.
- A file with invalid JSON is ignored and left as it is. Changing a
  setting in the app overwrites an invalid `settings.json`; an invalid
  theme is only overwritten by saving a theme under its name.
- Edited window sizes apply when that window next opens; bar height
  applies immediately.
- To reset everything, delete `settings.json` while the app is closed.

### Themes

Create, generate and switch themes in **Appearance**. To share a theme,
share its JSON file. With FL Studio installed, Appearance can also import
its themes, or follow the one FL is using while it is open.

## Known limitations

- A transparent background colour renders opaque: DirectX 12 swap
  chains are opaque.
- Audio that bypasses the Windows mixer (ASIO, exclusive mode) cannot be
  captured per application; capture your audio interface's loopback or
  input instead.
- An FL Studio theme picked by name (not the one FL is using) gets an
  approximate background colour.

## Frequently asked questions

**Is this OpenMeters?** It is OpenMeters' meters, made to run on Windows
under another name, with Windows-specific additions. It is not made or
supported by OpenMeters' author.

**Linux or macOS?** On Linux, use
[OpenMeters](https://github.com/httpsworldview/openmeters) itself. This
fork targets Windows only; the Linux code is kept so upstream changes can
be merged, but it is not built or tested here.

**Why is the FFT size about twice the value shown in MiniMeters or Wave
Candy?** The meters label FFT/window size by the number of input samples
used. MiniMeters and Wave Candy label the visible positive-frequency
bins instead, which represent roughly half the FFT for real-valued
audio. To match their settings, use about twice their displayed band
count (for example, 2048 in MiniMeters corresponds to 4096 here).

**How light is it?** With the default layout, about 2 % of one CPU core
and 150 MB of memory while silent, and around 7 to 17 % of one core at
60 FPS while music plays. Lower the frame rate in Settings → General to
spend even less.

## Building from source

1. Install [rustup](https://rustup.rs/) with the MSVC toolchain
   (Visual Studio Build Tools, workload "Desktop development with C++").
   The Rust version declared in `Cargo.toml`, or newer, is required.
2. Clone the `windows-port` branch and build:

   ```powershell
   git clone -b windows-port https://github.com/Yanis-A/sightline-meters.git
   cd sightline-meters
   cargo build --release
   ```

The program is `target\release\openmeters.exe`: the build keeps
OpenMeters' name, which keeps merging upstream changes simple.
`packaging\windows\install.cmd` installs it as Sightline Meters. For
capture logs in a console, run a debug build with
`$env:RUST_LOG="openmeters=debug"; cargo run`.

The icons are generated by `packaging\windows\make_icons.py` (Python,
numpy and Pillow).

## Contributing

Issues and pull requests about the Windows fork are welcome
[here](https://github.com/Yanis-A/sightline-meters/issues). Improvements to the
meters themselves (DSP, visuals) are best proposed to OpenMeters; see its
[CONTRIBUTING.md](CONTRIBUTING.md).

## Credits

Sightline Meters is built on
[OpenMeters](https://github.com/httpsworldview/openmeters) by Maika
Namuo, and on the projects, papers and libraries OpenMeters credits:

### Projects

- **MiniMeters** (<https://minimeters.app/>) inspired OpenMeters. If you
  can, please support their work.
- **Corrscope** (<https://github.com/corrscope/corrscope>) was a key
  reference for correlation-triggered oscilloscope stability.
- **EasyEffects** (<https://github.com/wwmm/easyeffects>) has been a
  valuable reference for PipeWire integration and audio processing.
- **Ardura's Scrolloscope** (<https://github.com/ardura/Scrollscope>)
- **Tim Strasser's Oszilloskop**
  (<https://github.com/timstr/oszilloskop>)
- **Audacity** (<https://www.audacityteam.org/>)
- **FFmpeg** (<https://ffmpeg.org/>)
- **libebur128** (<https://github.com/jiixyj/libebur128>), the
  original C library for EBU R 128 loudness measurement.
- **Brecht De Man's companion Python implementation** (see referenced
  paper below) (<https://github.com/BrechtDeMan/loudness.py>)
- **BBC's audiowaveform** (<https://github.com/bbc/audiowaveform>)
- **librosa** (<https://librosa.org/>)

### Papers and standards

- [ITU-R
  BS.1770-5](https://www.itu.int/dms_pubrec/itu-r/rec/bs/R-REC-BS.1770-5-202311-I!!PDF-E.pdf),
  loudness and true peak measurement.
- [EBU Tech 3341](https://tech.ebu.ch/docs/tech/tech3341.pdf), 'EBU
  Mode' loudness metering.
- [EBU Tech 3342](https://tech.ebu.ch/docs/tech/tech3342.pdf),
  loudness range measurement.
- [IEC 61672-1](https://webstore.iec.ch/en/publication/5708),
  A-weighting reference curve.
- Brecht De Man, "[Evaluation of Implementations of the EBU R128
  Loudness
  Measurement](https://aes2.org/publications/elibrary-page/?id=19790)",
  145th Audio Engineering Society Convention, paper 10064, October
  2018.
- A. de Cheveigné and H. Kawahara, "[YIN, a fundamental frequency
  estimator for speech and
  music](https://web.archive.org/web/20201112014247/http://audition.ens.fr/adc/pdf/2002_JASA_YIN.pdf)",
  Journal of the Acoustical Society of America, vol. 111, no. 4, April
  2002.
  - Historically, the algorithm within this paper was implemented by
    the oscilloscope.
- F. Auger and P. Flandrin, "[Improving the readability of
  time-frequency and time-scale representations by the reassignment
  method](https://perso.ens-lyon.fr/patrick.flandrin/IEEE_SP1995.pdf)",
  IEEE Transactions on Signal Processing, vol. 43, no. 5, May 1995.
- K. Kodera, R. Gendrin, and C. de Villedary, "[Analysis of
  time-varying signals with small BT
  values](https://doi.org/10.1109/TASSP.1978.1163047)", IEEE
  Transactions on Acoustics, Speech, and Signal Processing, vol. 26,
  no. 1, February 1978.
- S. Fulop and K. Fitz, "[Algorithms for computing the time-corrected
  instantaneous frequency (reassigned) spectrogram, with
  applications](https://doi.org/10.1121/1.2133000)", Journal of the
  Acoustical Society of America, vol. 119, no. 1, January 2006.
- K. Fitz and S. Fulop, "[A Unified Theory of Time-Frequency
  Reassignment](https://arxiv.org/pdf/0903.3080)", arXiv:0903.3080,
  March 2009.

### Libraries

- **Iced** (<https://github.com/iced-rs/iced>)
- **RustFFT** (<https://github.com/ejmahler/RustFFT>)
- **RealFFT** (<https://github.com/HEnquist/realfft>)
- **wgpu** (<https://github.com/gfx-rs/wgpu>)
- **iced_exwlshell** and related crates
  (<https://github.com/waycrate/exwlshelleventloop>), for OpenMeters'
  Linux bar mode.
- For Windows: **wasapi** (<https://github.com/HEnquist/wasapi-rs>),
  **windows-rs** (<https://github.com/microsoft/windows-rs>),
  **winreg** (<https://github.com/gentoo90/winreg-rs>) and **notify**
  (<https://github.com/notify-rs/notify>).

## License

Sightline Meters is licensed, like OpenMeters, under the GNU General
Public License v3.0 or later; see [LICENSE](LICENSE). The copyright
notices in the source stay OpenMeters' author's.

You may reuse the code, including in commercial software, under the
GPL's terms. For other licensing arrangements of OpenMeters' code,
contact its author at <httpworldview@gmail.com>.

As OpenMeters puts it, the ideas and methods behind it are free to
borrow without attribution, just as it builds on the researchers and
open-source contributors who came before it.
