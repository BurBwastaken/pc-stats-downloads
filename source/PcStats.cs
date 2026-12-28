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

    // One moving number: it glides from where it is to where it should be.
    class Motion { public float Now, Goal, Speed, Close; public bool Seen; }
    readonly Dictionary<string, Motion> motions = new Dictionary<string, Motion>();
    readonly Timer frames = new Timer { Interval = 15 };
    readonly Stopwatch clock = Stopwatch.StartNew();
    readonly List<KeyValuePair<RectangleF, string>> cards = new List<KeyValuePair<RectangleF, string>>();
    double paintTime = 5;
    float scroll;
    bool snap = true;
    string hovered;

    // Returns the current value of a named number and keeps it moving towards the goal.
    float Glide(string name, float goal, float start, float seconds, float close)
    {
        Motion m;
        if (!motions.TryGetValue(name, out m)) motions[name] = m = new Motion { Now = start };
        m.Goal = goal;
        m.Speed = seconds;
        m.Close = close;
        m.Seen = true;
        if (m.Now != m.Goal && !frames.Enabled)
        {
            clock.Restart();
            frames.Start();
        }
        return m.Now;
    }

    // Same, for positions and sizes. They jump instead of gliding while the window is being resized.
    float Place(string name, float goal)
    {
        float now = Glide(name, goal, goal, 0.09f, 0.5f);
        if (!snap) return now;
        return motions[name].Now = goal;
    }

    void Kick(string name) { motions[name] = new Motion { Now = 1, Speed = 0.16f, Close = 0.01f, Seen = true }; }

    void NextFrame()
    {
        float passed = Math.Min(0.1f, (float)clock.Elapsed.TotalSeconds);
        clock.Restart();
        bool moving = false;
        foreach (var m in motions.Values)
        {
            if (m.Now == m.Goal) continue;
            m.Now += (m.Goal - m.Now) * (1 - (float)Math.Exp(-passed / m.Speed));
            if (Math.Abs(m.Goal - m.Now) <= m.Close) m.Now = m.Goal;
            else moving = true;
        }
        if (scroll != offset)
        {
            scroll += (offset - scroll) * (1 - (float)Math.Exp(-passed / 0.07f));
            if (Math.Abs(offset - scroll) < 0.5f) scroll = offset;
            else moving = true;
        }
        if (!moving) frames.Stop();
        // Never spends more than about a quarter of one core on drawing.
        frames.Interval = Math.Max(15, Math.Min(100, (int)(paintTime * 4)));
        Invalidate();
    }

    protected override void OnResize(EventArgs e) { snap = true; base.OnResize(e); }

    protected override void Dispose(bool disposing)
    {
        if (disposing) frames.Dispose();
        base.Dispose(disposing);
    }

    public Dashboard(Icon icon)
    {
        frames.Tick += (s, e) => NextFrame();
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
                if (history[i].Count > 61) history[i].RemoveAt(0);
            }
            var form = FindForm();
            if (form == null || form.WindowState != FormWindowState.Minimized)
            {
                Kick("slide");
                Kick("pulse");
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
        return new Rectangle(ClientSize.Width - w - 5, 4 + (int)((room - h) * Math.Min(scroll, MaxOffset) / MaxOffset), w, h);
    }

    void ScrollTo(int value)
    {
        value = Math.Max(0, Math.Min(MaxOffset, value));
        if (value == offset) return;
        offset = value;
        if (grab >= 0) scroll = value;
        else if (!frames.Enabled) { clock.Restart(); frames.Start(); }
        Invalidate();
    }

    bool OnBar(int x) { return MaxOffset > 0 && x >= ClientSize.Width - 16 * Dpi; }

    protected override void OnMouseWheel(MouseEventArgs e) { base.OnMouseWheel(e); ScrollTo(offset - e.Delta * (int)(80 * Dpi) / 120); }
    protected override void OnMouseUp(MouseEventArgs e) { base.OnMouseUp(e); grab = -1; Invalidate(); }
    protected override void OnMouseLeave(EventArgs e) { base.OnMouseLeave(e); overBar = false; hovered = null; Invalidate(); }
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
        var card = over ? null : cards.Where(c => c.Key.Contains(e.X, e.Y + scroll)).Select(c => c.Value).FirstOrDefault();
        if (over != overBar || card != hovered) { overBar = over; hovered = card; Invalidate(); }
        Cursor = !over && links.Any(l => l.Key.Contains(e.X, (int)(e.Y + scroll))) ? Cursors.Hand : Cursors.Default;
    }

    protected override void OnMouseClick(MouseEventArgs e)
    {
        base.OnMouseClick(e);
        if (e.Button != MouseButtons.Left || OnBar(e.X)) return;
        foreach (var link in links.ToList())
            if (link.Key.Contains(e.X, (int)(e.Y + scroll)))
            {
                if (!open.Remove(link.Value)) open.Add(link.Value);
                Invalidate();
            }
    }

    static Color Blend(Color a, Color b, float part)
    {
        part = Math.Max(0, Math.Min(1, part));
        return Color.FromArgb((int)(a.R + (b.R - a.R) * part), (int)(a.G + (b.G - a.G) * part), (int)(a.B + (b.B - a.B) * part));
    }

    // Green, then amber around 60, then red around 80, fading from one to the next.
    static Color Heat(float c) { return c < 70 ? Blend(Teal, Amber, (c - 57) / 6) : Blend(Amber, Red, (c - 77) / 6); }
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

    // Draws an empty card. It lights up a little while the mouse is over it.
    void Tile(Graphics g, string name, float x, float y, float w, float h, float r)
    {
        cards.Add(new KeyValuePair<RectangleF, string>(new RectangleF(x, y, w, h), name));
        float glow = Glide("hover " + name, hovered == name ? 1 : 0, 0, 0.08f, 0.02f);
        Round(g, Blend(Card, Color.FromArgb(29, 34, 50), glow), x, y, w, h, r);
        using (var path = Shape(x + 0.5f, y + 0.5f, w - 1, h - 1, r))
        using (var pen = new Pen(Blend(Edge, Color.FromArgb(78, 90, 128), glow))) g.DrawPath(pen, path);
    }

    // Cards fade in and rise into place the first time they show. Later cards start a little later.
    float Arrive(string name, int order)
    {
        return Math.Max(0, Glide("arrive " + name, 1, -0.35f * Math.Min(order, 8), 0.2f, 0.005f));
    }

    static void Veil(Graphics g, float arrived, float x, float y, float w, float h)
    {
        if (arrived >= 1) return;
        using (var brush = new SolidBrush(Color.FromArgb((int)(255 * (1 - arrived)), Back))) g.FillRectangle(brush, x - 1, y - 1, w + 2, h + 2);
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
    static void Trend(Graphics g, List<float> points, float slide, Color color, float x, float y, float w, float h, float s)
    {
        if (points.Count < 2) return;
        var clip = g.Save();
        g.SetClip(new RectangleF(x, y - 2, w, h + 4), CombineMode.Intersect);
        var line = points.Select((v, i) => new PointF(x + w - (points.Count - 1 - i - slide) * w / 59f, y + h - 3 * s - Math.Max(0, Math.Min(v, 100)) / 100 * (h - 6 * s))).ToArray();
        var area = new[] { new PointF(line[0].X, y + h) }.Concat(line).Concat(new[] { new PointF(line[line.Length - 1].X, y + h) }).ToArray();
        using (var fill = new LinearGradientBrush(new RectangleF(x, y - 1, w, h + 2), Color.FromArgb(70, color), Color.FromArgb(0, color), 90f)) g.FillPolygon(fill, area);
        using (var pen = new Pen(Color.FromArgb(190, color), 1.6f * s) { LineJoin = LineJoin.Round }) g.DrawLines(pen, line);
        g.Restore(clip);
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        if (ClientSize.Width < 200) return; // minimised
        var g = e.Graphics;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.InterpolationMode = InterpolationMode.HighQualityBicubic;
        g.TextRenderingHint = TextRenderingHint.ClearTypeGridFit;
        float s = g.DpiX / 96f;
        var timer = Stopwatch.StartNew();
        foreach (var m in motions.Values) m.Seen = false;
        g.TranslateTransform(0, -scroll);
        links.Clear();
        cards.Clear();
        float slide = Glide("slide", 0, 0, 0.16f, 0.01f), pulse = Glide("pulse", 0, 0, 0.3f, 0.01f);

        float pad = 20 * s, gap = 14 * s, width = ClientSize.Width - pad * 2, left = pad;
        if (logo != null)
        {
            g.DrawImage(logo, pad, 14 * s, 32 * s, 32 * s);
            left += 40 * s;
        }
        Write(g, "PC Stats", title, Ink, new RectangleF(left, 8 * s, width - 40 * s, 44 * s), StringAlignment.Near);
        bool live = data.Count > 0;
        float badge = Badge(g, live ? "LIVE" : "LOOKING FOR YOUR HARDWARE", live ? Teal : Soft, pad + width, 20 * s, s);
        if (live)
        {
            // A dot that sends out a soft ring each time new readings arrive.
            float dx = pad + width - badge - 12 * s, dy = 30 * s, ring = (4 + 7 * (1 - pulse)) * s;
            using (var brush = new SolidBrush(Color.FromArgb((int)(90 * pulse), Teal))) g.FillEllipse(brush, dx - ring, dy - ring, ring * 2, ring * 2);
            using (var brush = new SolidBrush(Teal)) g.FillEllipse(brush, dx - 3.5f * s, dy - 3.5f * s, 7 * s, 7 * s);
        }

        var names = new[] { "CPU temperature", "GPU temperature", "CPU usage", "Memory usage" };
        int across = width > 560 * s ? 4 : 2;
        float y = 62 * s, dw = (width - gap * (across - 1)) / across, dh = 200 * s;
        for (int i = 0; i < 4; i++)
        {
            float x = pad + i % across * (dw + gap), top = y + i / across * (dh + gap);
            var r = dials[i];
            float value = Glide("dial " + i, r == null ? 0 : r.Value, 0, 0.18f, 0.2f);
            var color = i < 2 ? Heat(value) : i == 2 ? Blue : Violet;
            float arrived = Arrive(names[i], i);
            top += (1 - arrived) * 18 * s;
            Tile(g, names[i], x, top, dw, dh, 16 * s);
            float size = Math.Min(dw - 30 * s, 112 * s), cx = x + (dw - size) / 2, cy = top + 18 * s;
            using (var pen = new Pen(Track, 9 * s) { StartCap = LineCap.Round, EndCap = LineCap.Round })
                g.DrawArc(pen, cx, cy, size, size, 135, 270);
            if (r != null && value > 0.5f)
            {
                float sweep = 270 * Math.Min(value, 100) / 100;
                using (var glow = new Pen(Color.FromArgb(28, color), 17 * s) { StartCap = LineCap.Round, EndCap = LineCap.Round })
                    g.DrawArc(glow, cx, cy, size, size, 135, sweep);
                using (var brush = new LinearGradientBrush(new RectangleF(cx - 10 * s, cy - 10 * s, size + 20 * s, size + 20 * s), color, Lighter(color), 0f))
                using (var pen = new Pen(brush, 9 * s) { StartCap = LineCap.Round, EndCap = LineCap.Round })
                    g.DrawArc(pen, cx, cy, size, size, 135, sweep);
            }
            Write(g, r == null ? "--" : value.ToString("0") + (i < 2 ? " \u00b0C" : " %"), big, r == null ? Soft : Ink, new RectangleF(x, cy, dw, size), StringAlignment.Center);
            Write(g, names[i], normal, Soft, new RectangleF(x, top + 126 * s, dw, 24 * s), StringAlignment.Center);
            Trend(g, history[i], slide, color, x + 14 * s, top + dh - 46 * s, dw - 28 * s, 36 * s, s);
            Veil(g, arrived, x, top, dw, dh);
        }
        y += (dh + gap) * (4 / across);

        int columns = width > 620 * s ? 2 : 1;
        float cw = (width - gap * (columns - 1)) / columns, row = 32 * s;
        var bottoms = Enumerable.Repeat(y, columns).ToArray();
        int order = 3;
        foreach (var group in data.GroupBy(r => r.Hardware))
        {
            var all = group.OrderBy(r => r.Sensor == SensorType.Temperature ? 0 : r.Sensor == SensorType.Load ? 1 : 2).ToList();
            bool expanded = open.Contains(group.Key), more = all.Count > 6;
            int col = Array.IndexOf(bottoms, bottoms.Min());
            float foot = more ? 34 * s : 8 * s, goal = 54 * s + (expanded ? all.Count : Math.Min(all.Count, 6)) * row + foot;
            // Cards glide to their new place and size when one is opened or closed.
            float x = Place("x " + group.Key, pad + col * (cw + gap)), top = Place("y " + group.Key, bottoms[col]), h = Place("h " + group.Key, goal);
            bottoms[col] += goal + gap;
            float arrived = Arrive(group.Key, ++order);
            top += (1 - arrived) * 18 * s;
            Tile(g, group.Key, x, top, cw, h, 16 * s);
            float inner = x + 18 * s, iw = cw - 36 * s, ry = top + 48 * s;
            Color tint;
            float tag = Badge(g, Kind(all[0].Type, out tint), tint, inner + iw, top + 16 * s, s);
            Write(g, group.Key, bold, Ink, new RectangleF(inner - 2 * s, top + 12 * s, iw - tag - 6 * s, 28 * s), StringAlignment.Near);
            var clip = g.Save();
            g.SetClip(new RectangleF(x, top, cw, h - foot - 6 * s), CombineMode.Intersect);
            foreach (var r in all)
            {
                if (ry >= top + h - foot - 7 * s) break;
                string label = r.Name + (r.Sensor == SensorType.Temperature || r.Sensor == SensorType.Load || r.Sensor == SensorType.Data || r.Name.ToLower().Contains(r.Sensor.ToString().ToLower()) ? "" : " " + r.Sensor.ToString().ToLower());
                Write(g, label, normal, Soft, new RectangleF(inner - 2 * s, ry, iw - 90 * s, 22 * s), StringAlignment.Near);
                Write(g, r.Now, normal, Ink, new RectangleF(inner + iw - 90 * s, ry, 92 * s, 22 * s), StringAlignment.Far);
                if (r.Sensor == SensorType.Temperature || r.Sensor == SensorType.Load)
                {
                    float value = Glide("bar " + r.Key, r.Value, 0, 0.18f, 0.2f), part = Math.Max(0, Math.Min(value, 100)) / 100;
                    Round(g, Track, inner, ry + 23 * s, iw, 4 * s, 2 * s);
                    if (part > 0.01f) Round(g, r.Sensor == SensorType.Load ? Blue : Heat(value), inner, ry + 23 * s, iw * part, 4 * s, 2 * s);
                }
                ry += row;
            }
            g.Restore(clip);
            if (more)
            {
                var box = new RectangleF(inner - 2 * s, top + h - foot, iw, 24 * s);
                Write(g, expanded ? "Show less" : "Show " + (all.Count - 6) + " more", normal, Blue, box, StringAlignment.Near);
                links.Add(new KeyValuePair<Rectangle, string>(Rectangle.Round(box), group.Key));
            }
            Veil(g, arrived, x, top, cw, h);
        }

        contentHeight = (int)(bottoms.Max() + pad - gap);
        if (offset > MaxOffset)
        {
            offset = MaxOffset;
            if (snap) scroll = offset;
            else if (!frames.Enabled) { clock.Restart(); frames.Start(); }
            Invalidate();
        }
        g.ResetTransform();
        var thumb = Thumb();
        if (!thumb.IsEmpty) Round(g, Blend(Color.FromArgb(58, 66, 92), Color.FromArgb(104, 114, 146), Glide("scrollbar", overBar || grab >= 0 ? 1 : 0, 0, 0.08f, 0.02f)), thumb.X, thumb.Y, thumb.Width, thumb.Height, thumb.Width);

        snap = false;
        foreach (var gone in motions.Where(m => !m.Value.Seen).Select(m => m.Key).ToList()) motions.Remove(gone);
        paintTime = paintTime * 0.8 + timer.Elapsed.TotalMilliseconds * 0.2;
    }
}

// A rounded button that matches the dashboard.
class Pill : Control
{
    readonly Color color;
    readonly Timer frames = new Timer { Interval = 15 };
    readonly int full;
    float light;
    bool over;

    public Pill(Color color, float scale)
    {
        this.color = color;
        full = (int)(54 * scale);
        frames.Tick += (s, e) => NextFrame();
        SetStyle(ControlStyles.AllPaintingInWmPaint | ControlStyles.UserPaint | ControlStyles.OptimizedDoubleBuffer | ControlStyles.ResizeRedraw, true);
        Dock = DockStyle.Bottom;
        Height = full;
        Padding = new Padding((int)(20 * scale), (int)(6 * scale), (int)(20 * scale), (int)(6 * scale));
        Font = new Font("Segoe UI", 10f, FontStyle.Bold);
        Cursor = Cursors.Hand;
        Visible = false;
    }

    protected override void OnMouseEnter(EventArgs e) { base.OnMouseEnter(e); over = true; frames.Start(); }
    protected override void OnMouseLeave(EventArgs e) { base.OnMouseLeave(e); over = false; frames.Start(); }

    // Slides the button up into view.
    public void Reveal()
    {
        Height = 1;
        Visible = true;
        frames.Start();
    }

    // Fades the colour under the mouse and finishes the slide.
    void NextFrame()
    {
        int goal = over ? 1 : 0;
        light += (goal - light) * 0.2f;
        if (Math.Abs(goal - light) < 0.02f) light = goal;
        if (Height < full) Height = Math.Min(full, Height + Math.Max(1, (full - Height) / 5));
        if (light == goal && Height == full) frames.Stop();
        Invalidate();
    }
    protected override void OnTextChanged(EventArgs e) { base.OnTextChanged(e); Invalidate(); }
    protected override void OnEnabledChanged(EventArgs e) { base.OnEnabledChanged(e); Invalidate(); }

    protected override void OnPaint(PaintEventArgs e)
    {
        var g = e.Graphics;
        g.Clear(Color.FromArgb(13, 15, 23));
        g.SmoothingMode = SmoothingMode.AntiAlias;
        var box = new RectangleF(Padding.Left, Padding.Top, Width - Padding.Horizontal, full - Padding.Vertical);
        if (box.Width < 40) return;
        using (var path = Dashboard.Shape(box.X, box.Y, box.Width, box.Height, 12))
        using (var fill = new SolidBrush(!Enabled ? Color.FromArgb(38, 44, 63) : Color.FromArgb((int)(color.R + (255 - color.R) * 0.35f * light), (int)(color.G + (255 - color.G) * 0.35f * light), (int)(color.B + (255 - color.B) * 0.35f * light)))) g.FillPath(fill, path);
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
    const int Version = 5;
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
                update.Reveal();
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
