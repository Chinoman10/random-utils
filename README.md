# Random Utils

Random Utils is a small Windows desktop utility for testing how an app or game responds to randomized keyboard input. Instead of replaying the same macro, it picks a key, hold time, and interval for every press. Input stays in the window you select.

**Windows x64 · Rust + GPUI · [MIT License](LICENSE)**

![Random Utils on Windows showing the target picker, timing controls, and About footer](docs/screenshot.png)

## Download

Download the Windows x64 ZIP from [GitHub Releases](https://github.com/Chinoman10/random-utils/releases/latest), extract it, and run the executable. Random Utils doesn't need an installer, but Windows needs the [Microsoft Visual C++ x64 Redistributable](https://aka.ms/vc14/vc_redist.x64.exe) if it isn't already installed. To build it yourself, see [Build from source](#build-from-source).

## Quick start

1. Open a test window and pick it under **Target window**. Click **Refresh** if it isn't listed.
2. Enter a key set, such as `W, A, S, D`. Separate keys with spaces or commas. Letters, digits, arrows, Space, Enter, Tab, Escape, Backspace, and F1–F12 are supported.
3. Set the interval and hold ranges in milliseconds, seconds, minutes, or hours. The interval is measured **from key-down to key-down**, so the maximum hold cannot exceed the minimum interval.
4. Choose a run length or check **Run forever**, then click **Start**. Press **Ctrl+Shift+F9** to stop from any window.

| Focus setting | When you switch away |
| --- | --- |
| **Pause when target loses focus** checked (default) | The app releases any held key and resumes input when the target regains focus. A fixed run timer keeps counting. |
| Unchecked | Input keeps going to the selected window, even in the background. It never follows the active window. |

For a quick check, use a classic Win32 test window that accepts key messages. Try a **250–500 ms** interval and **30–80 ms** hold, then switch away with the pause option both on and off.

## Compatibility

Random Utils posts Win32 key-down and key-up messages to the selected window or one of its own child controls (the current or most recently focused one). It does not inject system-wide input or change hardware keyboard state. Games that use Raw Input, DirectInput, or keyboard-state polling may ignore these messages; those games need a test input hook. Windows may block posting to elevated apps. Timing is best-effort, and the run stops if the selected window closes.

## Build from source

Install stable Rust with the MSVC toolchain and Visual Studio Build Tools with **Desktop development with C++** and a Windows SDK. In a Developer PowerShell:

```powershell
cargo test --locked --release
cargo build --locked --release
.\target\release\random-utils.exe
```

The About footer shows the package version and the UTC date of the build.

Made by [Chinoman10](https://chinoman10.com/).
