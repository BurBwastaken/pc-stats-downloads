# PC Stats

A simple Windows app that shows your PC's temperatures, usage, fan speeds and more.

Download `PCStats.exe` and double-click it. It checks this page for updates when it opens and asks before installing one.

Sensor reading by [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) (MPL 2.0).

Two bundled libraries, DiskInfoToolkit and RAMSPDToolkit (both MPL 2.0), are lightly changed so an error in the background can't close the app. The change is in `source/PatchLibraries.cs`.

## Rust version (test)

`PCStats-Rust.exe` is the same app rewritten in Rust so it uses far less of your PC. It is separate from `PCStats.exe` and updates on its own.

It opens without admin rights. Processor and motherboard temperatures and fan speeds need them, so there is a button to restart the app as admin.

Its code is in `source-rust/`. The sensor code in `source-rust/src/sensors/` is ported from LibreHardwareMonitor and is under the [MPL 2.0](https://www.mozilla.org/MPL/2.0/). To build it: `cargo build --release --target x86_64-pc-windows-gnu` (needs mingw-w64).
