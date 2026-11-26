# Ancora

**The missing PowerToy feature for keeping windows where they belong.**

Press **Win+Alt+A** to save a window’s position, size, monitor, and virtual desktop on Windows 11. Ancora applies the rule when it recognizes the window again. Press the shortcut again to remove the rule.

Ancora is an independent project. Microsoft PowerToys is a separate project.

## Run it on Windows

1. Download the portable Windows x64 ZIP from [Releases](https://github.com/fonsecajr/ancora/releases).
2. Extract the ZIP and run **ancora.exe**. Windows asks for administrator approval.
3. Position the window and press **Win+Alt+A**. A brief white flash confirms the action. Voice feedback is optional.
4. Right-click the tray icon to manage rules, change the shortcut, or enable **Start with Windows**. That option uses Windows Task Scheduler to launch Ancora at sign-in.

Ancora is available at no charge. The portable build runs directly from the extracted folder. Settings are stored locally under `%APPDATA%\Ancora`.

## Screenshots

![Ancora Rules and settings with window values redacted](assets/rules-and-settings.png)

![Ancora tray menu](assets/tray-menu.png)

## How anchoring behaves

- **Browser windows.** Tabs stay together when you switch between them. Detach a tab to give it its own window and anchor it separately.
- **Reopening a window.** Ancora uses the executable and title to match saved window rules. A persistent browser window name makes recognition more reliable when the active tab changes.
- **Maximized windows.** They stay where they are by default. Turn on **Organize maximized windows** in the tray menu to include them.

## How it works

Ancora is written in Rust and talks directly to Win32. It registers the shortcut with `RegisterHotKey` and subscribes to window events through `SetWinEventHook`. The hook runs out of context, so callbacks are delivered to Ancora without injecting a DLL into other apps. The message loop sleeps while it waits for Windows events. A background worker handles queued virtual desktop operations.

In one 10-second idle sample on the development machine, the process showed **4.36 MiB of private memory** and **no measurable increase in CPU time**. Actual usage depends on window activity and the Windows build.

## Build from source

Install the Rust MSVC toolchain and Windows build tools. Run `cargo test` and `cargo build --release`.

## Preview notes

The executable is unsigned and runs with administrator privileges. The local command channel has known security limitations. Use this preview in a trusted test environment. Virtual desktop support depends on Windows build compatibility.
