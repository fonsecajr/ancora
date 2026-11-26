# Ancora

Ancora remembers where your windows belong on Windows 11. Use a keyboard shortcut to keep a window at a specific position and size, on a specific monitor and virtual desktop.

## Get started

1. Download the portable Windows x64 ZIP from [Releases](https://github.com/fonsecajr/ancora/releases).
2. Extract it and run **ancora.exe**. Windows asks for administrator approval.
3. Put a window where you want it and press **Win+Alt+A** to anchor it. Press the shortcut again to remove that rule.
4. Right-click the tray icon to manage rules, change feedback options, or enable **Start with Windows**.

## Window behavior

- Browser tabs stay together when you switch tabs. Detach a tab into its own window to anchor it separately.
- Ancora uses window titles to recognize saved rules after reopening a window. A persistent browser window name makes this more reliable.
- Maximized windows keep their layout by default. Enable **Organize maximized windows** in the tray menu to apply rules to them.
- A brief white flash confirms anchor and release actions. Voice feedback is optional.

Ancora keeps its settings under `%APPDATA%\Ancora`. The executable is unsigned. Virtual desktop support depends on Windows build compatibility. This preview runs elevated and its local command channel has known security limitations. Use it in a trusted test environment.

## Build from source

Install the Rust MSVC toolchain and Windows build tools, then run `cargo test` and `cargo build --release`.