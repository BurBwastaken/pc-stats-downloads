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
        int main = System.Threading.Thread.CurrentThread.ManagedThreadId;
        AppDomain.CurrentDomain.UnhandledException += (s, e) =>
        {
            var ex = e.ExceptionObject as Exception;
            if (System.Threading.Thread.CurrentThread.ManagedThreadId == main) Fail(ex);
            // A sensor library failed in the background. Windows closes the app once this returns, so
            // that one thread is put to sleep instead, and everything else keeps running.
            Log("background", ex);
            System.Threading.Thread.CurrentThread.IsBackground = true;
            System.Threading.Thread.Sleep(System.Threading.Timeout.Infinite);
        };
        Application.SetUnhandledExceptionMode(UnhandledExceptionMode.CatchException);
        Application.ThreadException += (s, e) => Log("window", e.Exception);
        try { Run(); }
        catch (Exception ex) { Fail(ex); }
    }

    static int logged;

    public static void Log(string where, Exception ex)
    {
        if (System.Threading.Interlocked.Increment(ref logged) > 200) return; // keeps the file small if something repeats
        try { File.AppendAllText(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "PCStats-log.txt"), DateTime.Now + " [" + where + "] " + ex + Environment.NewLine); }
        catch (Exception) { }
    }

    // Without this, Windows closes a broken app without saying anything.
    static void Fail(Exception ex)
    {
        Log("stopped", ex);
        MessageBox.Show("PC Stats ran into a problem and has to close.\n\n" + (ex == null ? "" : ex.GetBaseException().Message) +
            "\n\nYou can get the latest version from github.com/BurBwastaken/pc-stats-downloads", "PC Stats", MessageBoxButtons.OK, MessageBoxIcon.Error);
        Environment.Exit(1);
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
    static readonly Color Back = Color.FromArgb(13, 15, 23), Card = Color.FromArgb(23, 27, 40), Edge = Color.FromArgb(38, 44, 63),
        Track = Color.FromArgb(40, 46, 65), Ink = Color.FromArgb(241, 243, 250), Soft = Color.FromArgb(146, 154, 178),
        Blue = Color.FromArgb(96, 165, 250), Violet = Color.FromArgb(167, 139, 250),
        Teal = Color.FromArgb(45, 212, 191), Amber = Color.FromArgb(251, 191, 36), Red = Color.FromArgb(248, 113, 113);

    readonly Font title = new Font("Segoe UI", 17f, FontStyle.Bold), big = new Font("Segoe UI", 18f, FontStyle.Bold),
        bold = new Font("Segoe UI", 11f, FontStyle.Bold), normal = new Font("Segoe UI", 9.5f), tiny = new Font("Segoe UI", 8f, FontStyle.Bold);
    readonly HashSet<string> open = new HashSet<string>();
    readonly List<KeyValuePair<Rectangle, string>> links = new List<KeyValuePair<Rectangle, string>>();
    readonly List<float>[] history = Enumerable.Range(0, 4).Select(i => new List<float>()).ToArray();
    readonly Image logo;
    List<Reading> data = new List<Reading>();
    Reading[] dials = new Reading[4];
    DateTime lastPoint;
    int offset, contentHeight, grab = -1;
    bool overBar;

    public Dashboard(Icon icon)
    {
        SetStyle(ControlStyles.Selectable, true);
        DoubleBuffered = true;
        ResizeRedraw = true;
        BackColor = Back;
        if (icon != null) using (var large = new Icon(icon, 48, 48)) logo = large.ToBitmap();
    }

    public void SetData(List<Reading> list)
    {
        data = list;
        Func<HardwareType, bool> cpu = t => t == HardwareType.Cpu;
        dials = new[] {
            Pick(cpu, SensorType.Temperature, "Package", "Tctl", "Average"),
            Pick(t => t.ToString().StartsWith("Gpu"), SensorType.Temperature, "Core"),
            Pick(cpu, SensorType.Load, "Total"),
            Pick(t => t == HardwareType.Memory, SensorType.Load, "Memory") };
        if ((DateTime.Now - lastPoint).TotalMilliseconds > 900)
        {
            lastPoint = DateTime.Now;
            for (int i = 0; i < 4; i++)
            {
                if (dials[i] == null) continue;
                history[i].Add(dials[i].Value);
                if (history[i].Count > 60) history[i].RemoveAt(0);
            }
        }
        Invalidate();
    }

    // The standard Windows scrollbar is white, so this draws a slim dark one instead.
    float Dpi { get { return big.Height / 32f; } }
    int MaxOffset { get { return Math.Max(0, contentHeight - ClientSize.Height); } }

    Rectangle Thumb()
    {
        if (MaxOffset == 0) return Rectangle.Empty;
        int room = ClientSize.Height - 8, h = Math.Min(room, Math.Max(40, room * ClientSize.Height / contentHeight)), w = (int)(6 * Dpi);
        return new Rectangle(ClientSize.Width - w - 5, 4 + (int)((long)(room - h) * offset / MaxOffset), w, h);
    }

    void ScrollTo(int value)
    {
        value = Math.Max(0, Math.Min(MaxOffset, value));
        if (value == offset) return;
        offset = value;
        Invalidate();
    }

    bool OnBar(int x) { return MaxOffset > 0 && x >= ClientSize.Width - 16 * Dpi; }

    protected override void OnMouseWheel(MouseEventArgs e) { base.OnMouseWheel(e); ScrollTo(offset - e.Delta * (int)(80 * Dpi) / 120); }
    protected override void OnMouseUp(MouseEventArgs e) { base.OnMouseUp(e); grab = -1; Invalidate(); }
    protected override void OnMouseLeave(EventArgs e) { base.OnMouseLeave(e); if (overBar) { overBar = false; Invalidate(); } }
    protected override bool IsInputKey(Keys key) { return key == Keys.Up || key == Keys.Down || base.IsInputKey(key); }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        base.OnKeyDown(e);
        int page = ClientSize.Height * 9 / 10, line = (int)(40 * Dpi);
        switch (e.KeyCode)
        {
            case Keys.Down: ScrollTo(offset + line); break;
            case Keys.Up: ScrollTo(offset - line); break;
            case Keys.PageDown: ScrollTo(offset + page); break;
            case Keys.PageUp: ScrollTo(offset - page); break;
            case Keys.Home: ScrollTo(0); break;
            case Keys.End: ScrollTo(MaxOffset); break;
        }
    }

    protected override void OnMouseDown(MouseEventArgs e)
    {
        base.OnMouseDown(e);
        Focus();
        if (e.Button != MouseButtons.Left || !OnBar(e.X)) return;
        var thumb = Thumb();
        grab = e.Y >= thumb.Top && e.Y < thumb.Bottom ? e.Y - thumb.Top : thumb.Height / 2;
        Drag(e.Y);
    }

    void Drag(int y)
    {
        int room = ClientSize.Height - 8 - Thumb().Height;
        if (room > 0) ScrollTo((int)((long)(y - grab - 4) * MaxOffset / room));
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        base.OnMouseMove(e);
        if (grab >= 0) { Drag(e.Y); return; }
        bool over = OnBar(e.X);
        if (over != overBar) { overBar = over; Invalidate(); }
        Cursor = !over && links.Any(l => l.Key.Contains(e.X, e.Y + offset)) ? Cursors.Hand : Cursors.Default;
    }

    protected override void OnMouseClick(MouseEventArgs e)
    {
        base.OnMouseClick(e);
        if (e.Button != MouseButtons.Left || OnBar(e.X)) return;
        foreach (var link in links.ToList())
            if (link.Key.Contains(e.X, e.Y + offset))
            {
                if (!open.Remove(link.Value)) open.Add(link.Value);
                Invalidate();
            }
    }

    static Color Heat(float c) { return c < 60 ? Teal : c < 80 ? Amber : Red; }
    static Color Lighter(Color c) { return Color.FromArgb(c.R + (255 - c.R) / 3, c.G + (255 - c.G) / 3, c.B + (255 - c.B) / 3); }

    public static GraphicsPath Shape(float x, float y, float w, float h, float r)
    {
        var path = new GraphicsPath();
        float d = Math.Min(r * 2, Math.Min(w, h));
        path.AddArc(x, y, d, d, 180, 90);
        path.AddArc(x + w - d, y, d, d, 270, 90);
        path.AddArc(x + w - d, y + h - d, d, d, 0, 90);
        path.AddArc(x, y + h - d, d, d, 90, 90);
        path.CloseFigure();
        return path;
    }

    static void Round(Graphics g, Color color, float x, float y, float w, float h, float r)
    {
        using (var path = Shape(x, y, w, h, r))
        using (var brush = new SolidBrush(color)) g.FillPath(brush, path);
    }

    static void Tile(Graphics g, float x, float y, float w, float h, float r)
    {
        Round(g, Card, x, y, w, h, r);
        using (var path = Shape(x + 0.5f, y + 0.5f, w - 1, h - 1, r))
        using (var pen = new Pen(Edge)) g.DrawPath(pen, path);
    }

    static void Write(Graphics g, string text, Font font, Color color, RectangleF box, StringAlignment align)
    {
        using (var brush = new SolidBrush(color))
        using (var format = new StringFormat { Alignment = align, LineAlignment = StringAlignment.Center,
            Trimming = StringTrimming.EllipsisCharacter, FormatFlags = StringFormatFlags.NoWrap })
            g.DrawString(text, font, brush, box, format);
    }

    // A small coloured label. Returns its width.
    float Badge(Graphics g, string text, Color color, float right, float y, float s)
    {
        float w = g.MeasureString(text, tiny).Width + 12 * s;
        Round(g, Color.FromArgb(38, color), right - w, y, w, 20 * s, 10 * s);
        Write(g, text, tiny, color, new RectangleF(right - w, y, w, 20 * s), StringAlignment.Center);
        return w;
    }

    static string Kind(HardwareType type, out Color color)
    {
        var name = type.ToString();
        color = Teal;
        if (name.StartsWith("Gpu")) return "GPU";
        color = Blue;
        if (type == HardwareType.Cpu) return "CPU";
        color = Violet;
        if (type == HardwareType.Memory) return "MEMORY";
        color = Amber;
        if (type == HardwareType.Storage) return "DRIVE";
        color = Soft;
        return name == "Motherboard" || name == "SuperIO" ? "BOARD" : "OTHER";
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

    // The last minute of a gauge, along the bottom of its card.
    static void Trend(Graphics g, List<float> points, Color color, float x, float y, float w, float h, float s)
    {
        if (points.Count < 2) return;
        var line = points.Select((v, i) => new PointF(x + w - (points.Count - 1 - i) * w / 59f, y + h - 3 * s - Math.Max(0, Math.Min(v, 100)) / 100 * (h - 6 * s))).ToArray();
        var area = new[] { new PointF(line[0].X, y + h) }.Concat(line).Concat(new[] { new PointF(x + w, y + h) }).ToArray();
        using (var fill = new LinearGradientBrush(new RectangleF(x, y - 1, w, h + 2), Color.FromArgb(70, color), Color.FromArgb(0, color), 90f)) g.FillPolygon(fill, area);
        using (var pen = new Pen(Color.FromArgb(190, color), 1.6f * s) { LineJoin = LineJoin.Round }) g.DrawLines(pen, line);
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        if (ClientSize.Width < 200) return; // minimised
        var g = e.Graphics;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.InterpolationMode = InterpolationMode.HighQualityBicubic;
        g.TextRenderingHint = TextRenderingHint.ClearTypeGridFit;
        float s = g.DpiX / 96f;
        g.TranslateTransform(0, -offset);
        links.Clear();

        float pad = 20 * s, gap = 14 * s, width = ClientSize.Width - pad * 2, left = pad;
        if (logo != null)
        {
            g.DrawImage(logo, pad, 14 * s, 32 * s, 32 * s);
            left += 40 * s;
        }
        Write(g, "PC Stats", title, Ink, new RectangleF(left, 8 * s, width - 40 * s, 44 * s), StringAlignment.Near);
        bool live = data.Count > 0;
        Badge(g, live ? "LIVE" : "LOOKING FOR YOUR HARDWARE", live ? Teal : Soft, pad + width, 20 * s, s);

        var names = new[] { "CPU temperature", "GPU temperature", "CPU usage", "Memory usage" };
        int across = width > 560 * s ? 4 : 2;
        float y = 62 * s, dw = (width - gap * (across - 1)) / across, dh = 200 * s;
        for (int i = 0; i < 4; i++)
        {
            float x = pad + i % across * (dw + gap), top = y + i / across * (dh + gap);
            var r = dials[i];
            var color = i < 2 ? Heat(r == null ? 0 : r.Value) : i == 2 ? Blue : Violet;
            Tile(g, x, top, dw, dh, 16 * s);
            float size = Math.Min(dw - 30 * s, 112 * s), cx = x + (dw - size) / 2, cy = top + 18 * s;
            using (var pen = new Pen(Track, 9 * s) { StartCap = LineCap.Round, EndCap = LineCap.Round })
                g.DrawArc(pen, cx, cy, size, size, 135, 270);
            if (r != null && r.Value > 0)
            {
                float sweep = 270 * Math.Min(r.Value, 100) / 100;
                using (var glow = new Pen(Color.FromArgb(28, color), 17 * s) { StartCap = LineCap.Round, EndCap = LineCap.Round })
                    g.DrawArc(glow, cx, cy, size, size, 135, sweep);
                using (var brush = new LinearGradientBrush(new RectangleF(cx - 10 * s, cy - 10 * s, size + 20 * s, size + 20 * s), color, Lighter(color), 0f))
                using (var pen = new Pen(brush, 9 * s) { StartCap = LineCap.Round, EndCap = LineCap.Round })
                    g.DrawArc(pen, cx, cy, size, size, 135, sweep);
            }
            Write(g, r == null ? "--" : r.Now, big, r == null ? Soft : Ink, new RectangleF(x, cy, dw, size), StringAlignment.Center);
            Write(g, names[i], normal, Soft, new RectangleF(x, top + 126 * s, dw, 24 * s), StringAlignment.Center);
            Trend(g, history[i], color, x + 14 * s, top + dh - 46 * s, dw - 28 * s, 36 * s, s);
        }
        y += (dh + gap) * (4 / across);

        int columns = width > 620 * s ? 2 : 1;
        float cw = (width - gap * (columns - 1)) / columns, row = 32 * s;
        var bottoms = Enumerable.Repeat(y, columns).ToArray();
        foreach (var group in data.GroupBy(r => r.Hardware))
        {
            var all = group.OrderBy(r => r.Sensor == SensorType.Temperature ? 0 : r.Sensor == SensorType.Load ? 1 : 2).ToList();
            bool expanded = open.Contains(group.Key);
            var shown = expanded ? all : all.Take(6).ToList();
            int col = Array.IndexOf(bottoms, bottoms.Min());
            float x = pad + col * (cw + gap), top = bottoms[col];
            float h = 54 * s + shown.Count * row + (all.Count > 6 ? 34 * s : 8 * s);
            Tile(g, x, top, cw, h, 16 * s);
            float inner = x + 18 * s, iw = cw - 36 * s, ry = top + 48 * s;
            Color tint;
            float tag = Badge(g, Kind(all[0].Type, out tint), tint, inner + iw, top + 16 * s, s);
            Write(g, group.Key, bold, Ink, new RectangleF(inner - 2 * s, top + 12 * s, iw - tag - 6 * s, 28 * s), StringAlignment.Near);
            foreach (var r in shown)
            {
                string label = r.Name + (r.Sensor == SensorType.Temperature || r.Sensor == SensorType.Load || r.Sensor == SensorType.Data || r.Name.ToLower().Contains(r.Sensor.ToString().ToLower()) ? "" : " " + r.Sensor.ToString().ToLower());
                Write(g, label, normal, Soft, new RectangleF(inner - 2 * s, ry, iw - 90 * s, 22 * s), StringAlignment.Near);
                Write(g, r.Now, normal, Ink, new RectangleF(inner + iw - 90 * s, ry, 92 * s, 22 * s), StringAlignment.Far);
                if (r.Sensor == SensorType.Temperature || r.Sensor == SensorType.Load)
                {
                    float part = Math.Max(0, Math.Min(r.Value, 100)) / 100;
                    Round(g, Track, inner, ry + 23 * s, iw, 4 * s, 2 * s);
                    if (part > 0.01f) Round(g, r.Sensor == SensorType.Load ? Blue : Heat(r.Value), inner, ry + 23 * s, iw * part, 4 * s, 2 * s);
                }
                ry += row;
            }
            if (all.Count > 6)
            {
                var box = new RectangleF(inner - 2 * s, ry, iw, 24 * s);
                Write(g, expanded ? "Show less" : "Show " + (all.Count - 6) + " more", normal, Blue, box, StringAlignment.Near);
                links.Add(new KeyValuePair<Rectangle, string>(Rectangle.Round(box), group.Key));
            }
            bottoms[col] += h + gap;
        }

        contentHeight = (int)(bottoms.Max() + pad - gap);
        if (offset > MaxOffset)
        {
            offset = MaxOffset;
            Invalidate();
        }
        g.ResetTransform();
        var thumb = Thumb();
        if (!thumb.IsEmpty) Round(g, overBar || grab >= 0 ? Color.FromArgb(104, 114, 146) : Color.FromArgb(58, 66, 92), thumb.X, thumb.Y, thumb.Width, thumb.Height, thumb.Width);
    }
}

// A rounded button that matches the dashboard.
class Pill : Control
{
    readonly Color color;
    bool over;

    public Pill(Color color, float scale)
    {
        this.color = color;
        SetStyle(ControlStyles.AllPaintingInWmPaint | ControlStyles.UserPaint | ControlStyles.OptimizedDoubleBuffer | ControlStyles.ResizeRedraw, true);
        Dock = DockStyle.Bottom;
        Height = (int)(54 * scale);
        Padding = new Padding((int)(20 * scale), (int)(6 * scale), (int)(20 * scale), (int)(6 * scale));
        Font = new Font("Segoe UI", 10f, FontStyle.Bold);
        Cursor = Cursors.Hand;
        Visible = false;
    }

    protected override void OnMouseEnter(EventArgs e) { base.OnMouseEnter(e); over = true; Invalidate(); }
    protected override void OnMouseLeave(EventArgs e) { base.OnMouseLeave(e); over = false; Invalidate(); }
    protected override void OnTextChanged(EventArgs e) { base.OnTextChanged(e); Invalidate(); }
    protected override void OnEnabledChanged(EventArgs e) { base.OnEnabledChanged(e); Invalidate(); }

    protected override void OnPaint(PaintEventArgs e)
    {
        var g = e.Graphics;
        g.Clear(Color.FromArgb(13, 15, 23));
        g.SmoothingMode = SmoothingMode.AntiAlias;
        var box = new RectangleF(Padding.Left, Padding.Top, Width - Padding.Horizontal, Height - Padding.Vertical);
        using (var path = Dashboard.Shape(box.X, box.Y, box.Width, box.Height, 12))
        using (var fill = new SolidBrush(!Enabled ? Color.FromArgb(38, 44, 63) : over ? ControlPaint.Light(color, 0.4f) : color)) g.FillPath(fill, path);
        using (var ink = new SolidBrush(Enabled ? Color.FromArgb(13, 15, 23) : Color.FromArgb(200, 206, 224)))
        using (var format = new StringFormat { Alignment = StringAlignment.Center, LineAlignment = StringAlignment.Center, Trimming = StringTrimming.EllipsisCharacter, FormatFlags = StringFormatFlags.NoWrap })
            g.DrawString(Text, Font, ink, box, format);
    }
}

class MainForm : Form
{
    readonly Dashboard view;
    readonly Label status = new Label();
    readonly Pill enable, update;
    const int Version = 4;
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
        using (var res = Assembly.GetExecutingAssembly().GetManifestResourceStream("window.ico"))
            if (res != null) Icon = new Icon(res);
        view = new Dashboard(Icon) { Dock = DockStyle.Fill };
        MinimumSize = new Size((int)(420 * scale), (int)(400 * scale));
        var area = Screen.PrimaryScreen.WorkingArea;
        Size = new Size(Math.Min((int)(860 * scale), area.Width), Math.Min((int)(780 * scale), area.Height));
        StartPosition = FormStartPosition.CenterScreen;

        status.Dock = DockStyle.Bottom;
        status.Height = (int)(36 * scale);
        status.AutoEllipsis = true;
        status.ForeColor = Color.FromArgb(139, 147, 170);
        status.TextAlign = ContentAlignment.MiddleLeft;
        status.Padding = new Padding((int)(18 * scale), 0, (int)(18 * scale), 0);

        enable = new Pill(Color.FromArgb(96, 165, 250), scale);
        enable.Text = "Missing temperatures? Click to install the free PawnIO sensor driver";
        enable.Visible = Environment.OSVersion.Platform == PlatformID.Win32NT && !DriverInstalled();
        enable.Click += InstallDriver;

        update = new Pill(Color.FromArgb(45, 212, 191), scale);
        update.Click += DoUpdate;

        Controls.Add(view);
        Controls.Add(update);
        Controls.Add(enable);
        Controls.Add(status);
        ActiveControl = view;

        timer.Tick += (s, e) => Poll();
        Shown += (s, e) => { Poll(); timer.Start(); CheckForUpdate(); };
        FormClosed += (s, e) =>
        {
            timer.Stop();
            if (pending != null) pending.Wait(3000);
            if (computer != null) computer.Close();
        };
    }

    [System.Runtime.InteropServices.DllImport("dwmapi.dll")]
    static extern int DwmSetWindowAttribute(IntPtr window, int attribute, ref int value, int size);

    // Asks Windows for a dark title bar. Windows 11 also takes the exact colours; older versions ignore what they don't know.
    protected override void OnHandleCreated(EventArgs e)
    {
        base.OnHandleCreated(e);
        if (Environment.OSVersion.Platform != PlatformID.Win32NT) return;
        try
        {
            int on = 1, back = 0x170F0D, ink = 0xFAF3F1, edge = 0x3F2C26;
            if (DwmSetWindowAttribute(Handle, 20, ref on, 4) != 0) DwmSetWindowAttribute(Handle, 19, ref on, 4);
            DwmSetWindowAttribute(Handle, 35, ref back, 4);
            DwmSetWindowAttribute(Handle, 36, ref ink, 4);
            DwmSetWindowAttribute(Handle, 34, ref edge, 4);
        }
        catch (Exception ex) { Program.Log("title bar", ex); }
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
        catch (Exception ex) { Program.Log("update check", ex); }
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
                "@echo off\r\nchcp 65001 >nul\r\nset tries=0\r\n:retry\r\nset /a tries+=1\r\nif %tries% gtr 30 goto open\r\nmove /y \"" + fresh + "\" \"" + exe + "\" >nul 2>&1\r\n" +
                "if errorlevel 1 (ping 127.0.0.1 -n 2 >nul & goto retry)\r\n:open\r\nstart \"\" \"" + exe + "\"\r\ndel \"%~f0\"\r\n");
            Process.Start(new ProcessStartInfo("cmd.exe", "/c \"" + script + "\"") { CreateNoWindow = true, UseShellExecute = false });
            Close();
        }
        catch (Exception ex)
        {
            Program.Log("update", ex);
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
            Program.Log("start", ex);
            if (!IsDisposed) status.Text = "Problem (details in PCStats-log.txt): " + ex.GetBaseException().Message;
        }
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
            catch (Exception ex) { Program.Log(part, ex); problems.Add(part + ": " + ex.GetBaseException().Message); }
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
                    if (!problems.Contains(note)) { problems.Add(note); Program.Log(hardware.Name, ex); }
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
