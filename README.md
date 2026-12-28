# PC Stats

A simple Windows app that shows your PC's temperatures, usage, fan speeds and more.

Download `PCStats.exe` and double-click it. It checks this page for updates when it opens and asks before installing one.

Sensor reading by [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) (MPL 2.0).

Two bundled libraries, DiskInfoToolkit and RAMSPDToolkit (both MPL 2.0), are lightly changed so an error in the background can't close the app. The change is in `source/PatchLibraries.cs`.
