<div align="center">

<img src="assets/logo.png" alt="A rust-colored tile with a pulse line" width="96">

# Task Manager

The Task Manager of Windows 10, written again in Rust, with a list of every network connection.

[Download](../../releases/latest) · [Keys](#keys) · [Limits](#limits) · [Build](#build) · [How it works](#how-it-works)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/processes-dark.png">
  <img src="docs/processes-light.png" alt="The page Processes: apps and background processes with their CPU, memory, disk, network and GPU use">
</picture>

It has the pages and actions of the original, and:

- **Network**: every TCP and UDP connection with its process, addresses, state and speed. Click an address to copy it.
- **Search** on every page with a list, dark and light, and efficiency mode, as in Windows 11.
- **One file** of about 1.4 MB. Nothing to install, and it works without administrator rights.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/network-dark.png">
  <img src="docs/network-light.png" alt="The page Network: a graph of the adapter, and below it a list of connections">
</picture>

The pictures show pretend data, from the `demo` build.

This is an independent project. It is not made by Microsoft and has no connection with it.

## Download

[task-manager.exe](../../releases/latest/download/task-manager.exe), for 64-bit Windows 10 and 11. Put it where you want
to keep it and start it. Every release is built from this source by [a GitHub workflow](.github/workflows/release.yml),
with the SHA-256 in `SHA256SUMS`.

It is not signed, so Windows may warn you. Microsoft Defender has also called one build `Trojan:Win32/Bearfoos.B!ml`.
Names that end in `!ml` are guesses by machine learning, and a program that ends others and can take the place of the
Task Manager looks suspicious to it. If you are in doubt, read the source and build it yourself.

### Open it with Ctrl+Shift+Esc

Turn on "Open this instead of the Windows Task Manager" in the settings. That needs administrator rights and is for all
users of the computer. Turn it off before you move or delete the file. If you moved it already, turn it on again in the
new place.

If the file is gone while that is on, no Task Manager opens any more. This puts it right, as administrator:

    reg delete "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe" /v Debugger /f

## Limits

- Network speeds per process and connection need administrator rights, as Windows tells them only to administrators. The
  original gets those rights without asking; other programs can't. The program offers to restart with them.
- It does not work with screen readers. Use the original if you need one.
- Power usage is missing, because Windows has no interface for it.
- On the one computer where both were measured (Windows 10, Ryzen 7 5700X3D), it opened as fast as the original: 44 ms
  and 46 ms. It used a little more memory (34 MB and 24 MB) and processor time (0.11% and 0.07%).
- Parts of it were only tested in Wine or with pretend data so far.

[docs/parity.md](docs/parity.md) lists every feature of the original, what is different or missing here, and what was
tested where.

## Privacy

It sends nothing about you or your computer anywhere, and does not look for updates. Host names of connections are only
looked up if you turn that on, because it asks your DNS server about every address. "Search online" opens your browser.
Settings are in `%LOCALAPPDATA%\TaskManager\settings.ini`.

## Keys

| | |
| --- | --- |
| Ctrl+1 to 9, Ctrl+Tab | The pages |
| Ctrl+F, Esc | Search, and end it |
| Ctrl+N | Run new task |
| Del | End task |
| Ctrl+C | Copy the selected rows |
| F5 | Refresh now |
| Ctrl, held | Holds the lists still |
| Right click on a header | Choose columns |

An address on the pages Network and Performance is copied by clicking it.

## Build

    ./windows.sh      # makes dist/task-manager.exe, needs the MinGW-w64 compiler
    cargo test        # the parts that need no Windows

On Windows, `cargo test` also tests the collection of data. `cargo run --features demo` shows pretend data; with the
variable `DEMO_MANY=1`, hundreds of processes and connections more.

`benchmark.ps1` compares it with the original. Run it on Windows, next to `task-manager.exe` or the folder `dist`.

## How it works

| File | What it does |
| --- | --- |
| `src/model.rs` | What is known about processes, connections, disks and so on |
| `src/ntproc.rs`, `smbios.rs`, `startup.rs` | Read what Windows answers |
| `src/rates.rs`, `connections.rs`, `graph.rs` | Speeds, new and closed connections, the past minute |
| `src/groups.rs`, `pages.rs`, `table.rs` | Rows and columns of every page, sorting, selecting |
| `src/sys/collector.rs` | A thread that looks at the computer, only for what the open page needs |
| `src/sys/*.rs` | One part of Windows each: processes, disks, network, services... |
| `src/sys/actions.rs` | What changes something: end, priority, dump file, run |
| `src/ui/mod.rs`, `app.rs` | The window and what is in it |
| `src/ui/draw.rs`, `theme.rs`, `grid.rs`, `performance.rs` | Drawing with Direct2D and DirectWrite |
| `src/ui/menus.rs`, `dialogs.rs`, `options.rs`, `tray.rs` | Menus and what they do, questions, settings, the icon |

Everything in `src/` outside `sys/` and `ui/` runs anywhere.

## License

[MIT](LICENSE). The licenses of the libraries in it are in `LICENSES.txt`, next to every release.
