# What the original does, and what this one does

The Task Manager of Windows 10 (22H2) is the one to match. A few things come from Windows 11; they are marked.

**Needs**: `-` nothing special, `admin` needs administrator rights, `admin*` works without for your own programs and needs
admin for those of others, `undoc` uses something Microsoft does not document (it may change with an update).

**Status**: `built`, `differs` (built, on purpose not the same), `no` (not there, with the reason).

## Window

| Feature | Windows API | Needs | Status |
| --- | --- | --- | --- |
| Tabs, Ctrl+Tab, remembers the last tab | Win32 | - | built |
| Fewer details view with running apps, End task | `EnumWindows` | - | built |
| Run new task, with "as administrator" | `ShellExecuteExW` | - | built |
| Always on top | `SetWindowPos` | - | built |
| Minimize on use, hide when minimized | `ShowWindow` | - | built |
| Tray icon with processor use | `Shell_NotifyIconW` | - | built |
| Update speed high, normal, low, paused; refresh now (F5) | a timer | - | built |
| Remembers size, place, columns, sorting | a settings file in `%LOCALAPPDATA%` | - | built |
| One window: a second start shows the first | `CreateMutexW` | - | built |
| Default tab | settings | - | built |
| Opens with Ctrl+Shift+Esc and from the taskbar | `Image File Execution Options` in the registry | admin | built |
| Search (Windows 11) | - | - | built |
| Dark and light (Windows 11) | `DwmSetWindowAttribute`, `uxtheme` ordinals 133, 135, 136 for menus | undoc | built |
| Asks before ending a critical process | `NtQueryInformationProcess` (ProcessBreakOnTermination) | admin* undoc | built |
| Restart as administrator when an action needs it | `ShellExecuteExW` with `runas` | - | built |
| Screen readers | UI Automation | - | no: the window draws its rows itself, and telling them to screen readers was not built. Use the original if you need one |

## Processes

| Feature | Windows API | Needs | Status |
| --- | --- | --- | --- |
| List of processes | `NtQuerySystemInformation` (5) | undoc | built |
| Groups: apps, background, Windows; group by type | `EnumWindows`, the path of the program | - | built |
| One row per app with its processes and windows below | parent, program and package of the process | - | built |
| Service hosts named after their services | `EnumServicesStatusExW` | - | built |
| Names, publishers, icons | `GetFileVersionInfoW`, `SHDefExtractIconW`, `IShellItem` | - | built |
| Status: suspended, not responding, efficiency mode | thread states, `IsHungAppWindow`, `GetProcessInformation` | admin* | built |
| CPU | `NtQuerySystemInformation` (5, 8) | undoc | differs: processor time on every page. The original counts work done at a higher clock as more on some pages |
| Memory | the same, private working set | undoc | built |
| Disk | the same, disk counters at the end of each process | undoc | built |
| Network | event tracing, `Microsoft-Windows-Kernel-Network` | admin | differs: needs admin, as Windows tells the speed per process only to administrators |
| GPU, GPU engine | performance counters "GPU Engine" | - | built |
| Power usage, power usage trend | none | | no: Windows has no interface for it, and the original only shows a guess in words |
| Totals in the headers, colored cells | - | - | built |
| Columns Type, Status, Publisher, PID, Process name, Command line | `NtQueryInformationProcess` (60) | admin* undoc | built |
| Values as percent or as amounts | - | - | differs: for memory and network. Not for disk, as Microsoft does not say of what the percentage is |
| Expand and collapse, all at once too | - | - | built |
| End task, restart Windows Explorer | `WM_CLOSE`, then `TerminateProcess` | admin* | differs: an app that does not close within 2 seconds is ended |
| Efficiency mode (Windows 11) | `SetProcessInformation` (ProcessPowerThrottling) | admin* | built |
| Create dump file | `MiniDumpWriteDump` | admin* | built |
| Go to details, open file location, search online, properties | `SHOpenFolderAndSelectItems`, `ShellExecuteExW` | - | built |
| Switch to, bring to front, minimize, maximize a window | `SetForegroundWindow`, `ShowWindowAsync` | - | built |
| Provide feedback | Feedback Hub | | no: it reports about the original to Microsoft |

## Performance

| Feature | Windows API | Needs | Status |
| --- | --- | --- | --- |
| List with small graphs, hide graphs, summary view | - | - | built |
| CPU: whole, per logical processor, per NUMA node | `NtQuerySystemInformationEx` (8) | undoc | built |
| CPU: kernel times | the same | undoc | built |
| CPU: utilization, speed | the same; performance counter "% Processor Performance" | - | differs: utilization is processor time, so it stays at 100% or below |
| CPU: processes, threads, handles, up time | `GetPerformanceInfo`, `GetTickCount64` | - | built |
| CPU: base speed, sockets, cores, virtualization, caches | `GetLogicalProcessorInformationEx`, registry | - | built |
| Memory: usage graph, in use, available, committed, cached, pools | `GetPerformanceInfo`, `GlobalMemoryStatusEx` | - | built |
| Memory: composition | performance counters of the object "Memory" | - | built |
| Memory: compressed | working set of "Memory Compression" | undoc | built |
| Memory: speed, slots, form factor, hardware reserved | `GetSystemFirmwareTable` | - | built |
| Disk: active time, transfer, response time | `IOCTL_DISK_PERFORMANCE` | - | built |
| Disk: model, capacity, formatted, system disk, page file, type | `IOCTL_STORAGE_QUERY_PROPERTY` and others | - | built |
| Ethernet, Wi-Fi: throughput, addresses, link speed | `GetIfEntry2`, `GetAdaptersAddresses` | - | built |
| Wi-Fi: network name, signal, kind | `WlanQueryInterface` | - | built |
| Network details window | `GetIfEntry2` | - | built |
| Bluetooth connection | `GetIfEntry2` | - | built |
| GPU: engines to choose from | `D3DKMTQueryStatistics` | - | built |
| GPU: dedicated and shared memory | the same | - | built |
| GPU: temperature, driver, DirectX, location | `D3DKMTQueryAdapterInfo`, registry | - | built |
| Copy, open Resource Monitor | clipboard, `ShellExecuteExW` | - | built |

## Network (new)

| Feature | Windows API | Needs | Status |
| --- | --- | --- | --- |
| Adapter graph and details | as above | - | built |
| Every TCP and UDP connection, IPv4 and IPv6 | `GetExtendedTcpTable`, `GetExtendedUdpTable` | - | built |
| Icon, name, PID, protocol, addresses, ports, state | the same | - | built |
| Send and receive speed | event tracing, `Microsoft-Windows-Kernel-Network` | admin | built |
| Sort, search, group by process, filter by state and protocol | - | - | built |
| New and closed connections marked | - | - | built |
| Copy an address, with port, rows; Ctrl+C; "Copied" | clipboard | - | built |
| Go to process, end process, open file location | - | admin* | built |
| Host names, off by default | `GetNameInfoW` | - | built |

## App history

| Feature | Windows API | Needs | Status |
| --- | --- | --- | --- |
| Network, metered network, per app, 30 days | `GetAttributedNetworkUsageAsync` | - | differs: without metered network. The numbers are those Windows keeps, about an hour late |
| CPU time | `esentutl` and `esent.dll` on `SRUDB.dat` | admin undoc | differs: only for administrators, after a click. Windows keeps it in a database of the system, which is copied and read |
| Tile updates | none | | no: live tiles are gone in Windows 11, and there is no interface to count them |
| Delete usage history | none | | no: Windows has no interface for it. Deleting its database by hand could damage it |

## Startup

| Feature | Windows API | Needs | Status |
| --- | --- | --- | --- |
| Programs from the registry and the Startup folders | `RegEnumValueW`, `SHGetKnownFolderPath` | - | built |
| Startup tasks of Store apps | registry, `AppModel\SystemAppData` | undoc | built |
| Enabled and disabled | registry, `StartupApproved` | undoc, admin for those of all users | built |
| Startup impact, disk and CPU at startup | `StartupInfo` files that Windows writes at sign-in | admin undoc | built |
| Last BIOS time | registry, `FwPOSTTime` | undoc | built |
| Columns Startup type, Running now, Disabled time, Command line | the same | - | differs: without "Disabled time" |

## Users

| Feature | Windows API | Needs | Status |
| --- | --- | --- | --- |
| Users with their processes and totals | `WTSEnumerateSessionsW` | - | built |
| Columns ID, Session, Client name, Status | `WTSQuerySessionInformationW` | - | built |
| Disconnect, sign off, connect, send message | `WTSDisconnectSession` and others | admin for others | built |
| Show full account name, manage user accounts | - | - | built |

## Details

| Feature | Windows API | Needs | Status |
| --- | --- | --- | --- |
| All processes, one row each, column picker | - | - | differs: 45 columns. "Operating system context" and "Enterprise context" are missing: Windows documents neither |
| End task, end process tree | `TerminateProcess` | admin* | built |
| Set priority | `SetPriorityClass` | admin* | built |
| Set affinity | `SetProcessAffinityMask` | admin* | built |
| Analyze wait chain | `GetThreadWaitChain` | admin* | built |
| UAC virtualization | `SetTokenInformation` | admin* | built |
| Create dump file, open file location, search online, properties | as above | admin* | built |
| Go to services | - | - | built |

## Services

| Feature | Windows API | Needs | Status |
| --- | --- | --- | --- |
| Name, PID, description, status, group | `EnumServicesStatusExW`, registry | - | built |
| Start, stop, restart | `StartServiceW`, `ControlService` | admin | built |
| Open Services, search online, go to details | `ShellExecuteExW` | - | built |

## Settings and shortcuts

| Feature | Windows API | Needs | Status |
| --- | --- | --- | --- |
| Settings in one page (Windows 11) | - | - | built |
| Ctrl+Tab, Ctrl+1 to 9, Ctrl+F, Ctrl+N, F5, Del, Ctrl+C, arrows, typing a name | - | - | built |
| Holding Ctrl holds the lists | `GetKeyState` | - | built |
| Mica (Windows 11) | `DwmSetWindowAttribute` | - | differs: title bar only |

## What was tested where

On real Windows 10 (22H2), the benchmark has run three times. The third time all targets were met: the window after 44 ms
and the list after 62 ms, 33.6 MB of memory, 0.11% of the processor while open and 0.06% while minimized. The original
needed 46 ms for its window, 24.0 MB, 0.07% and 0.01%. Both ran as administrator.

- **In Wine 11**: the window, all pages in both themes, keyboard and mouse, the list of processes, services and
  connections, end task, run new task, priority, affinity, dump file, settings, single instance, closing.
- **Only with pretend data** (the `demo` build), because Wine does not have it: disks, GPU, Wi-Fi, memory composition,
  users, App history, startup impact, memory and disk of each process, network speeds, efficiency mode, UAC
  virtualization. For these, the looks are tested, but not that Windows answers as documented.
- **Not at all**: rights (restart as administrator, services, sessions of others), the wait chain, Store apps, dark
  menus and title bar, Mica, several screens with different scaling, the replacement of the original, and reading the CPU
  times for App history.
