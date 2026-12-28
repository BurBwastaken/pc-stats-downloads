using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Text;
using System.IO;
using System.Linq;
using System.Net;
using System.Reflection;
using System.Threading.Tasks;
using System.Windows.Forms;
using LibreHardwareMonitor.Hardware;
using Microsoft.Win32;

static class Program
{
    [STAThread]
    static void Main()
    {
        var loaded = new Dictionary<string, Assembly>();
        AppDomain.CurrentDomain.AssemblyResolve += (s, e) =>
        {
            var name = new AssemblyName(e.Name).Name + ".dll";
            lock (loaded)
            {
                Assembly found;
                if (loaded.TryGetValue(name, out found)) return found;
                using (var res = Assembly.GetExecutingAssembly().GetManifestResourceStream(name))
                {
                    if (res == null) return null;
                    var copy = new MemoryStream();
                    res.CopyTo(copy);
                    return loaded[name] = Assembly.Load(copy.ToArray());
                }
            }
        };
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        Run();
    }

    [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
    static void Run() { Application.Run(new MainForm()); }
}

class Reading
{
    public string Key, Hardware, Name, Now, Max;
    public HardwareType Type;
    public SensorType Sensor;
    public float Value;
}

class Dashboard : Panel
{
    static readonly Color Back = Color.FromArgb(13, 15, 23), Card = Color.FromArgb(24, 28, 40), Track = Color.FromArgb(42, 48, 66),
        Ink = Color.FromArgb(241, 243, 250), Soft = Color.FromArgb(139, 147, 170),
        Blue = Color.FromArgb(96, 165, 250), Violet = Color.FromArgb(167, 139, 250),
        Teal = Color.FromArgb(45, 212, 191), Amber = Color.FromArgb(251, 191, 36), Red = Color.FromArgb(248, 113, 113);

    readonly Font title = new Font("Segoe UI", 20f, FontStyle.Bold), big = new Font("Segoe UI", 18f, FontStyle.Bold),
        bold = new Font("Segoe UI", 11f, FontStyle.Bold), normal = new Font("Segoe UI", 9.5f);
    readonly HashSet<string> open = new HashSet<string>();
    readonly List<KeyValuePair<Rectangle, string>> links = new List<KeyValuePair<Rectangle, string>>();
    List<Reading> data = new List<Reading>();

    public Dashboard()
    {
        DoubleBuffered = true;
        ResizeRedraw = true;
        AutoScroll = true;
        BackColor = Back;
    }

    public void SetData(List<Reading> list) { data = list; Invalidate(); }

    protected override void OnScroll(ScrollEventArgs e) { base.OnScroll(e); Invalidate(); }
    protected override void OnMouseWheel(MouseEventArgs e) { base.OnMouseWheel(e); Invalidate(); }

    protected override void OnMouseClick(MouseEventArgs e)
    {
        base.OnMouseClick(e);
        Focus();
        var at = new Point(e.X - AutoScrollPosition.X, e.Y - AutoScrollPosition.Y);
        foreach (var link in links.ToList())
            if (link.Key.Contains(at))
            {
                if (!open.Remove(link.Value)) open.Add(link.Value);
                Invalidate();
            }
    }

    static Color Heat(float c) { return c < 60 ? Teal : c < 80 ? Amber : Red; }

    static void Round(Graphics g, Color color, float x, float y, float w, float h, float r)
    {
        using (var path = new GraphicsPath())
        using (var brush = new SolidBrush(color))
        {
            float d = Math.Min(r * 2, Math.Min(w, h));
            path.AddArc(x, y, d, d, 180, 90);
            path.AddArc(x + w - d, y, d, d, 270, 90);
            path.AddArc(x + w - d, y + h - d, d, d, 0, 90);
            path.AddArc(x, y + h - d, d, d, 90, 90);
            path.CloseFigure();
            g.FillPath(brush, path);
        }
    }

    static void Write(Graphics g, string text, Font font, Color color, RectangleF box, StringAlignment align)
    {
        using (var brush = new SolidBrush(color))
        using (var format = new StringFormat { Alignment = align, LineAlignment = StringAlignment.Center,
            Trimming = StringTrimming.EllipsisCharacter, FormatFlags = StringFormatFlags.NoWrap })
            g.DrawString(text, font, brush, box, format);
    }

    Reading Pick(Func<HardwareType, bool> type, SensorType sensor, params string[] preferred)
    {
        var found = data.Where(r => type(r.Type) && r.Sensor == sensor && !r.Name.Contains("Virtual") && !r.Hardware.Contains("Virtual")).ToList();
        foreach (var word in preferred)
        {
            var hit = found.FirstOrDefault(r => r.Name.Contains(word));
            if (hit != null) return hit;
        }
        return found.FirstOrDefault();
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        var g = e.Graphics;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.TextRenderingHint = TextRenderingHint.ClearTypeGridFit;
        float s = g.DpiX / 96f;
        g.TranslateTransform(AutoScrollPosition.X, AutoScrollPosition.Y);
        links.Clear();

        float pad = 20 * s, gap = 14 * s, width = ClientSize.Width - pad * 2;
        Write(g, "PC Stats", title, Ink, new RectangleF(pad, 8 * s, width, 44 * s), StringAlignment.Near);
        Write(g, data.Count == 0 ? "Looking for your hardware..." : "Live", normal, data.Count == 0 ? Soft : Teal,
            new RectangleF(pad, 8 * s, width, 44 * s), StringAlignment.Far);

        Func<HardwareType, bool> cpu = t => t == HardwareType.Cpu;
        Func<HardwareType, bool> gpu = t => t.ToString().StartsWith("Gpu");
        var dials = new[] {
            Tuple.Create("CPU temperature", Pick(cpu, SensorType.Temperature, "Package", "Tctl", "Average")),
            Tuple.Create("GPU temperature", Pick(gpu, SensorType.Temperature, "Core")),
            Tuple.Create("CPU usage", Pick(cpu, SensorType.Load, "Total")),
            Tuple.Create("Memory usage", Pick(t => t == HardwareType.Memory, SensorType.Load, "Memory")) };
        float y = 62 * s, dw = (width - gap * 3) / 4, dh = 168 * s;
        for (int i = 0; i < 4; i++)
        {
            float x = pad + i * (dw + gap);
            var r = dials[i].Item2;
            Round(g, Card, x, y, dw, dh, 16 * s);
            float size = Math.Min(dw - 30 * s, 112 * s), cx = x + (dw - size) / 2, cy = y + 16 * s;
            using (var pen = new Pen(Track, 10 * s) { StartCap = LineCap.Round, EndCap = LineCap.Round })
            {
                g.DrawArc(pen, cx, cy, size, size, 135, 270);
                if (r != null && r.Value > 0)
                {
                    pen.Color = i < 2 ? Heat(r.Value) : i == 2 ? Blue : Violet;
                    g.DrawArc(pen, cx, cy, size, size, 135, 270 * Math.Min(r.Value, 100) / 100);
                }
            }
            Write(g, r == null ? "--" : r.Now, big, Ink, new RectangleF(x, cy, dw, size), StringAlignment.Center);
            Write(g, dials[i].Item1, normal, Soft, new RectangleF(x, y + dh - 34 * s, dw, 24 * s), StringAlignment.Center);
        }
        y += dh + gap;

        int columns = width > 620 * s ? 2 : 1;
        float cw = (width - gap * (columns - 1)) / columns, row = 30 * s;
        var bottoms = Enumerable.Repeat(y, columns).ToArray();
        foreach (var group in data.GroupBy(r => r.Hardware))
        {
            var all = group.OrderBy(r => r.Sensor == SensorType.Temperature ? 0 : r.Sensor == SensorType.Load ? 1 : 2).ToList();
            bool expanded = open.Contains(group.Key);
            var shown = expanded ? all : all.Take(6).ToList();
            int col = Array.IndexOf(bottoms, bottoms.Min());
            float x = pad + col * (cw + gap), top = bottoms[col];
            float h = 52 * s + shown.Count * row + (all.Count > 6 ? row : 8 * s);
            Round(g, Card, x, top, cw, h, 16 * s);
            float inner = x + 16 * s, iw = cw - 32 * s, ry = top + 44 * s;
            Write(g, group.Key, bold, Ink, new RectangleF(inner, top + 10 * s, iw, 28 * s), StringAlignment.Near);
            foreach (var r in shown)
            {
                string label = r.Name + (r.Sensor == SensorType.Temperature || r.Sensor == SensorType.Load || r.Name.ToLower().Contains(r.Sensor.ToString().ToLower()) ? "" : " " + r.Sensor.ToString().ToLower());
                Write(g, label, normal, Soft, new RectangleF(inner, ry, iw - 90 * s, 22 * s), StringAlignment.Near);
                Write(g, r.Now, normal, Ink, new RectangleF(inner + iw - 90 * s, ry, 90 * s, 22 * s), StringAlignment.Far);
                if (r.Sensor == SensorType.Temperature || r.Sensor == SensorType.Load)
                {
                    float part = Math.Max(0, Math.Min(r.Value, 100)) / 100;
                    Round(g, Track, inner, ry + 23 * s, iw, 3 * s, 2 * s);
                    if (part > 0.01f) Round(g, r.Sensor == SensorType.Load ? Blue : Heat(r.Value), inner, ry + 23 * s, iw * part, 3 * s, 2 * s);
                }
                ry += row;
            }
            if (all.Count > 6)
            {
                var box = new RectangleF(inner, ry, iw, 24 * s);
                Write(g, expanded ? "Show less" : "Show " + (all.Count - 6) + " more", normal, Blue, box, StringAlignment.Near);
                links.Add(new KeyValuePair<Rectangle, string>(Rectangle.Round(box), group.Key));
            }
            bottoms[col] += h + gap;
        }
        var needed = new Size(0, (int)bottoms.Max() + (int)pad);
        if (AutoScrollMinSize != needed) BeginInvoke((Action)(() => AutoScrollMinSize = needed));
    }
}

class MainForm : Form
{
    readonly Dashboard view = new Dashboard { Dock = DockStyle.Fill };
    readonly Label status = new Label();
    readonly Button enable = new Button();
    readonly Button update = new Button();
    const int Version = 1;
    const string DownloadSite = "https://raw.githubusercontent.com/BurBwastaken/pc-stats-downloads/main/";
    readonly Timer timer = new Timer { Interval = 100 };
    readonly Queue<string> waiting = new Queue<string>(new[] { "Cpu", "Memory", "Gpu", "Motherboard", "Controller", "Storage" });
    readonly List<string> problems = new List<string>();
    readonly Dictionary<IHardware, List<Reading>> cache = new Dictionary<IHardware, List<Reading>>();
    Computer computer;
    Task pending;
    int ticks;

    public MainForm()
    {
        Text = "PC Stats";
        BackColor = Color.FromArgb(13, 15, 23);
        Font = new Font("Segoe UI", 9.5f);
        float scale;
        using (var g = CreateGraphics()) scale = g.DpiX / 96f;
        var area = Screen.PrimaryScreen.WorkingArea;
        Size = new Size(Math.Min((int)(860 * scale), area.Width), Math.Min((int)(780 * scale), area.Height));
        StartPosition = FormStartPosition.CenterScreen;

        status.Dock = DockStyle.Bottom;
        status.Height = (int)(40 * scale);
        status.ForeColor = Color.FromArgb(139, 147, 170);
        status.TextAlign = ContentAlignment.MiddleLeft;
        status.Padding = new Padding((int)(16 * scale), 0, 0, 0);

        enable.Dock = DockStyle.Bottom;
        enable.Height = (int)(44 * scale);
        enable.FlatStyle = FlatStyle.Flat;
        enable.FlatAppearance.BorderSize = 0;
        enable.BackColor = Color.FromArgb(96, 165, 250);
        enable.ForeColor = Color.FromArgb(13, 15, 23);
        enable.Text = "Missing temperatures? Click to install the free PawnIO sensor driver";
        enable.Visible = Environment.OSVersion.Platform == PlatformID.Win32NT && !DriverInstalled();
        enable.Click += InstallDriver;

        update.Dock = DockStyle.Bottom;
        update.Height = (int)(44 * scale);
        update.FlatStyle = FlatStyle.Flat;
        update.FlatAppearance.BorderSize = 0;
        update.BackColor = Color.FromArgb(45, 212, 191);
        update.ForeColor = Color.FromArgb(13, 15, 23);
        update.Visible = false;
        update.Click += DoUpdate;

        Controls.Add(view);
        Controls.Add(update);
        Controls.Add(enable);
        Controls.Add(status);

        timer.Tick += (s, e) => Poll();
        Shown += (s, e) => { Poll(); timer.Start(); CheckForUpdate(); };
        FormClosed += (s, e) =>
        {
            timer.Stop();
            if (pending != null) pending.Wait(3000);
            if (computer != null) computer.Close();
        };
    }

    async void CheckForUpdate()
    {
        try
        {
            ServicePointManager.SecurityProtocol = (SecurityProtocolType)3072;
            var text = await Task.Run(() =>
            {
                using (var w = new WebClient()) return w.DownloadString(DownloadSite + "version.txt?t=" + DateTime.Now.Ticks);
            });
            int latest;
            if (int.TryParse(text.Trim(), out latest) && latest > Version && !IsDisposed)
            {
                update.Text = "A new version is ready. Click here to update and restart.";
                update.Visible = true;
            }
        }
        catch (Exception ex) { Log("update check", ex); }
    }

    async void DoUpdate(object sender, EventArgs e)
    {
        update.Enabled = false;
        update.Text = "Downloading the update...";
        try
        {
            string exe = Application.ExecutablePath, fresh = exe + ".new";
            await Task.Run(() =>
            {
                using (var w = new WebClient()) w.DownloadFile(DownloadSite + "PCStats.exe?t=" + DateTime.Now.Ticks, fresh);
            });
            if (new FileInfo(fresh).Length < 1000000) throw new Exception("The download looks incomplete.");
            string script = Path.Combine(Path.GetTempPath(), "pcstats-update.cmd");
            File.WriteAllText(script,
                "@echo off\r\n:retry\r\nmove /y \"" + fresh + "\" \"" + exe + "\" >nul 2>&1\r\n" +
                "if errorlevel 1 (ping 127.0.0.1 -n 2 >nul & goto retry)\r\nstart \"\" \"" + exe + "\"\r\ndel \"%~f0\"\r\n");
            Process.Start(new ProcessStartInfo("cmd.exe", "/c \"" + script + "\"") { CreateNoWindow = true, UseShellExecute = false });
            Close();
        }
        catch (Exception ex)
        {
            Log("update", ex);
            update.Enabled = true;
            update.Text = "The update didn't work. Click to try again.";
        }
    }

    static bool DriverInstalled()
    {
        using (var hklm = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64))
        using (var key = hklm.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO"))
            return key != null;
    }

    async void InstallDriver(object sender, EventArgs e)
    {
        enable.Enabled = false;
        enable.Text = "Installing PawnIO...";
        bool ok = await Task.Run(() =>
        {
            try
            {
                var p = Process.Start("winget", "install -e --id namazso.PawnIO --accept-source-agreements --accept-package-agreements");
                p.WaitForExit();
                return DriverInstalled();
            }
            catch (Exception) { return false; }
        });
        if (ok)
        {
            enable.Text = "Installed. Close PC Stats and open it again.";
            return;
        }
        enable.Enabled = true;
        enable.Text = "Couldn't install it automatically. Get it from pawnio.eu, then reopen.";
        try { Process.Start("https://pawnio.eu"); } catch (Exception) { }
    }

    async void Poll()
    {
        if (pending != null && !pending.IsCompleted) return;
        var task = Task.Run(() => Read());
        pending = task;
        try
        {
            var list = await task;
            if (IsDisposed) return;
            view.SetData(list);
            timer.Interval = waiting.Count > 0 ? 100 : 1000;
            status.Text = problems.Count > 0 ? "Problem (details in PCStats-log.txt): " + string.Join("; ", problems)
                : waiting.Count > 0 ? "Still loading more sensors..."
                : "Sensor reading by LibreHardwareMonitor (MPL 2.0)";
        }
        catch (Exception ex)
        {
            Log("start", ex);
            if (!IsDisposed) status.Text = "Problem (details in PCStats-log.txt): " + ex.GetBaseException().Message;
        }
    }

    static void Log(string where, Exception ex)
    {
        try { File.AppendAllText(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "PCStats-log.txt"), DateTime.Now + " [" + where + "] " + ex + Environment.NewLine); }
        catch (Exception) { }
    }

    // Adds one kind of hardware per pass, so the fast ones show first and a failure only loses its own part.
    List<Reading> Read()
    {
        if (computer == null)
        {
            var c = new Computer();
            c.Open();
            computer = c;
        }
        if (waiting.Count > 0)
        {
            var part = waiting.Dequeue();
            try { typeof(Computer).GetProperty("Is" + part + "Enabled").SetValue(computer, true, null); }
            catch (Exception ex) { Log(part, ex); problems.Add(part + ": " + ex.GetBaseException().Message); }
        }
        bool slowTurn = ticks++ % 10 == 0;
        var list = new List<Reading>();
        foreach (var hardware in computer.Hardware.ToList())
        {
            List<Reading> found;
            // Drives are slow to query, so they refresh less often.
            if (hardware.HardwareType != HardwareType.Storage || slowTurn || !cache.TryGetValue(hardware, out found))
            {
                found = new List<Reading>();
                try { Collect(hardware, found); }
                catch (Exception ex)
                {
                    var note = hardware.Name + ": " + ex.GetBaseException().Message;
                    if (!problems.Contains(note)) { problems.Add(note); Log(hardware.Name, ex); }
                }
                cache[hardware] = found;
            }
            list.AddRange(found);
        }
        return list;
    }

    static void Collect(IHardware hardware, List<Reading> list)
    {
        hardware.Update();
        foreach (var s in hardware.Sensors)
        {
            if (!s.Value.HasValue || float.IsNaN(s.Value.Value) || float.IsInfinity(s.Value.Value)) continue;
            string unit;
            switch (s.SensorType)
            {
                case SensorType.Temperature: unit = "{0:0} \u00b0C"; break;
                case SensorType.Load: unit = "{0:0} %"; break;
                case SensorType.Fan: unit = "{0:0} RPM"; break;
                case SensorType.Clock: unit = "{0:0} MHz"; break;
                case SensorType.Power: unit = "{0:0.0} W"; break;
                case SensorType.Data: unit = "{0:0.0} GB"; break;
                default: continue;
            }
            list.Add(new Reading
            {
                Key = s.Identifier.ToString(), Hardware = hardware.Name, Type = hardware.HardwareType,
                Sensor = s.SensorType, Name = s.Name, Value = s.Value.Value,
                Now = string.Format(unit, s.Value.Value),
                Max = s.Max.HasValue ? string.Format(unit, s.Max.Value) : ""
            });
        }
        foreach (var sub in hardware.SubHardware) Collect(sub, list);
    }
}
