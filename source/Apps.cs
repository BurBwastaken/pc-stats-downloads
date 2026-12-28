using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;

class AppUse
{
    public string Name, Text;
    public float Value;
}

// Finds which apps use the most processor, memory or graphics. Nothing here runs unless its list is on screen.
static class Apps
{
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr OpenProcess(int access, bool inherit, int id);
    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll")]
    static extern bool GetProcessTimes(IntPtr process, out long created, out long exited, out long kernel, out long user);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    static extern bool QueryFullProcessImageName(IntPtr process, int flags, StringBuilder path, ref int size);

    const int LimitedInformation = 0x1000;
    static readonly bool windows = Environment.OSVersion.Platform == PlatformID.Win32NT;
    static readonly Dictionary<string, string> titles = new Dictionary<string, string>();
    static readonly object turn = new object();
    static Dictionary<int, long> lastTimes;
    static Stopwatch lastTimesAt;
    static InstanceDataCollection lastEngines;
    static Stopwatch lastEnginesAt;

    // Returns null when it needs a second look a moment later, because processor and graphics use are measured over time.
    public static List<AppUse> Read(string kind)
    {
        lock (turn)
        {
            var all = Process.GetProcesses();
            try
            {
                var use = kind == "memory" ? Memory(all) : kind == "gpu" ? Graphics(all) : Processor(all);
                if (use == null) return null;
                return all.Where(p => use.ContainsKey(p.Id)).GroupBy(p => p.ProcessName)
                    .Select(g => new { Group = g, Value = g.Sum(p => use[p.Id]) })
                    .Where(a => a.Value >= (kind == "memory" ? 1 : 0.05f))
                    .OrderByDescending(a => a.Value).Take(8)
                    .Select(a => new AppUse
                    {
                        Name = Title(a.Group.First()) + (a.Group.Count() > 1 ? " (" + a.Group.Count() + ")" : ""),
                        Value = a.Value,
                        Text = kind != "memory" ? a.Value.ToString("0.0") + " %" : a.Value >= 1024 ? (a.Value / 1024).ToString("0.0") + " GB" : a.Value.ToString("0") + " MB"
                    }).ToList();
            }
            finally { foreach (var p in all) p.Dispose(); }
        }
    }

    static Dictionary<int, float> Memory(Process[] all)
    {
        // The smaller of the two leaves out most memory that is shared between apps.
        return all.Where(p => p.Id != 0).ToDictionary(p => p.Id, p => Math.Min(p.WorkingSet64, p.PrivateMemorySize64) / 1048576f);
    }

    static Dictionary<int, float> Processor(Process[] all)
    {
        var times = new Dictionary<int, long>();
        foreach (var p in all)
        {
            long time = p.Id == 0 ? -1 : Time(p);
            if (time >= 0) times[p.Id] = time;
        }
        var before = lastTimes;
        var since = lastTimesAt;
        lastTimes = times;
        lastTimesAt = Stopwatch.StartNew();
        if (before == null || since.Elapsed.TotalSeconds > 10) return null;
        double available = since.Elapsed.TotalSeconds * 1e7 * Environment.ProcessorCount;
        return times.Where(t => before.ContainsKey(t.Key) && t.Value >= before[t.Key])
            .ToDictionary(t => t.Key, t => (float)Math.Min(100, (t.Value - before[t.Key]) / available * 100));
    }

    static long Time(Process p)
    {
        if (!windows)
        {
            try { return p.TotalProcessorTime.Ticks; }
            catch (Exception) { return -1; }
        }
        var handle = OpenProcess(LimitedInformation, false, p.Id);
        if (handle == IntPtr.Zero) return -1;
        try
        {
            long created, exited, kernel, user;
            return GetProcessTimes(handle, out created, out exited, out kernel, out user) ? kernel + user : -1;
        }
        finally { CloseHandle(handle); }
    }

    // Windows reports each app's use of each part of the graphics card. Like Task Manager, this takes the busiest part.
    static Dictionary<int, float> Graphics(Process[] all)
    {
        var engines = new PerformanceCounterCategory("GPU Engine").ReadCategory()["Utilization Percentage"];
        var before = lastEngines;
        var since = lastEnginesAt;
        lastEngines = engines;
        lastEnginesAt = Stopwatch.StartNew();
        if (before == null || since.Elapsed.TotalSeconds > 10) return null;
        var parts = new Dictionary<string, float>();
        foreach (InstanceData now in engines.Values)
        {
            // Names look like pid_1234_luid_0x0_0x1_phys_0_eng_0_engtype_3D
            var words = now.InstanceName.Split('_');
            int type = now.InstanceName.IndexOf("engtype_", StringComparison.OrdinalIgnoreCase);
            if (words.Length < 2 || type < 0 || !before.Contains(now.InstanceName)) continue;
            string key = words[1] + " " + now.InstanceName.Substring(type);
            float value;
            parts.TryGetValue(key, out value);
            parts[key] = value + CounterSample.Calculate(before[now.InstanceName].Sample, now.Sample);
        }
        var use = new Dictionary<int, float>();
        foreach (var part in parts)
        {
            int id;
            float value;
            if (!int.TryParse(part.Key.Split(' ')[0], out id)) continue;
            use.TryGetValue(id, out value);
            use[id] = Math.Min(100, Math.Max(value, part.Value));
        }
        return use;
    }

    // "Google Chrome" instead of "chrome", where the app says what it is called.
    static string Title(Process p)
    {
        string title;
        if (titles.TryGetValue(p.ProcessName, out title)) return title;
        title = p.ProcessName;
        try
        {
            var path = Location(p.Id);
            var described = path == null ? null : FileVersionInfo.GetVersionInfo(path).FileDescription;
            if (!string.IsNullOrWhiteSpace(described)) title = described.Trim();
        }
        catch (Exception) { }
        return titles[p.ProcessName] = title;
    }

    static string Location(int id)
    {
        if (!windows) return null;
        var handle = OpenProcess(LimitedInformation, false, id);
        if (handle == IntPtr.Zero) return null;
        try
        {
            var path = new StringBuilder(1024);
            int size = path.Capacity;
            return QueryFullProcessImageName(handle, 0, path, ref size) ? path.ToString() : null;
        }
        finally { CloseHandle(handle); }
    }
}
