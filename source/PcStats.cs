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

    public static string Format(SensorType sensor, float value)
    {
        switch (sensor)
        {
            case SensorType.Temperature: return value.ToString("0") + " \u00b0C";
            case SensorType.Load: return value.ToString("0") + " %";
            case SensorType.Fan: return value.ToString("0") + " RPM";
            case SensorType.Clock: return value.ToString("0") + " MHz";
            case SensorType.Power: return value.ToString("0.0") + " W";
            case SensorType.Data: return value.ToString("0.0") + " GB";
            default: return null;
        }
    }

    public string Label
    {
        get
        {
            var kind = Sensor.ToString().ToLower();
            return Sensor == SensorType.Temperature || Sensor == SensorType.Load || Sensor == SensorType.Data || Name.ToLower().Contains(kind) ? Name : Name + " " + kind;
        }
    }
}

// Kept small, because there are hundreds of these for every sensor.
struct Sample
{
    static readonly DateTime start = DateTime.Now;
    int time;
    public float Value;
    public DateTime At { get { return start.AddMilliseconds(time); } set { time = (int)(value - start).TotalMilliseconds; } }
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
    class Link { public RectangleF Box; public string Name; public Action Click; }
    readonly List<Link> links = new List<Link>();
    readonly List<float>[] history = Enumerable.Range(0, 4).Select(i => new List<float>()).ToArray();
    readonly Image logo;
    List<Reading> data = new List<Reading>();
    Reading[] dials = new Reading[4];
    DateTime lastPoint;
    int offset, contentHeight, grab = -1;
    bool overBar;

    // One moving number: it glides from where it is to where it should be.
    class Motion { public float Now, Goal, Speed, Close; public bool Small; }
    readonly Dictionary<string, Motion> motions = new Dictionary<string, Motion>();
    readonly Timer frames = new Timer { Interval = 15 };
    readonly Stopwatch clock = Stopwatch.StartNew();
    readonly List<KeyValuePair<RectangleF, string>> cards = new List<KeyValuePair<RectangleF, string>>();
    double paintTime = 5;
    float scroll;
    bool snap = true, resting, partial;
    float topHeight;
    RectangleF shown;
    List<List<Reading>> groups = new List<List<Reading>>();
    string hovered, hot;
    float speed;
    Point mouse;

    // The page for one reading, opened by clicking it.
    readonly Dictionary<string, List<Sample>> past = new Dictionary<string, List<Sample>>();
    readonly Timer appTimer = new Timer { Interval = 1000 };
    string detail, detailTitle, appKind, appProblem;
    int homeOffset, minutes = 1;
    List<AppUse> apps;
    bool reading;

    static string AppKind(HardwareType type)
    {
        return type == HardwareType.Cpu ? "cpu" : type == HardwareType.Memory ? "memory" : type.ToString().StartsWith("Gpu") ? "gpu" : null;
    }

    void Open(Reading r, string name)
    {
        if (detail == null) homeOffset = offset;
        detail = r.Key;
        detailTitle = name;
        var kind = AppKind(r.Type);
        if (kind != appKind)
        {
            apps = null;
            appProblem = null;
        }
        appKind = kind;
        TurnPage(0);
        appTimer.Stop();
        if (kind == null) return;
        appTimer.Interval = 1000;
        appTimer.Start();
        ReadApps();
    }

    void GoBack()
    {
        if (detail == null) return;
        detail = appKind = null;
        apps = null;
        appTimer.Stop();
        TurnPage(homeOffset);
    }

    void TurnPage(int place)
    {
        offset = place;
        scroll = place;
        speed = 0;
        snap = true;
        hot = hovered = null;
        Kick("page");
        Invalidate();
    }

    async void ReadApps()
    {
        var form = FindForm();
        if (reading || form != null && form.WindowState == FormWindowState.Minimized) return;
        reading = true;
        var kind = appKind;
        try
        {
            var list = await Task.Run(() => Apps.Read(kind));
            if (kind != appKind || IsDisposed) return;
            if (list == null) return;
            apps = list;
            appProblem = null;
            appTimer.Interval = 2000;
        }
        catch (Exception ex)
        {
            Program.Log("apps", ex);
            if (kind == appKind) appProblem = kind == "gpu" ? "Couldn't read which apps are using graphics." : "Couldn't read the list of apps.";
            appTimer.Stop();
        }
        finally
        {
            reading = false;
            if (!IsDisposed) Invalidate();
        }
    }

    // Returns the current value of a named number and keeps it moving towards the goal.
    // "Small" ones only redraw the top of the page, and jump straight there when another window is in use.
    float Glide(string name, float goal, float start, float seconds, float close, bool small = false)
    {
        Motion m;
        if (!motions.TryGetValue(name, out m)) motions[name] = m = new Motion { Now = start, Small = small };
        m.Goal = goal;
        m.Speed = seconds;
        m.Close = close;
        if (small && resting) m.Now = goal;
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

    void Kick(string name) { motions[name] = new Motion { Now = 1, Speed = 0.12f, Close = 0.02f, Small = name != "page" }; }

    void NextFrame()
    {
        float passed = Math.Min(0.1f, (float)clock.Elapsed.TotalSeconds);
        clock.Restart();
        bool moving = false, large = snap;
        foreach (var m in motions.Values)
        {
            if (m.Now == m.Goal) continue;
            m.Now += (m.Goal - m.Now) * (1 - (float)Math.Exp(-passed / m.Speed));
            if (Math.Abs(m.Goal - m.Now) <= m.Close) m.Now = m.Goal;
            else moving = true;
            if (!m.Small) large = true;
        }
        if (speed != 0 || scroll != offset) large = true;
        if (speed != 0)
        {
            // Coasts after the wheel stops, slowing down a little more each frame.
            float keep = (float)Math.Exp(-passed / Coast);
            scroll += speed * Coast * (1 - keep);
            speed *= keep;
            if (scroll <= 0 || scroll >= MaxOffset || Math.Abs(speed) < 12) speed = 0;
            scroll = Math.Max(0, Math.Min(MaxOffset, scroll));
            offset = (int)Math.Round(scroll);
            moving = true;
        }
        else if (scroll != offset)
        {
            scroll += (offset - scroll) * (1 - (float)Math.Exp(-passed / 0.07f));
            if (Math.Abs(offset - scroll) < 0.5f) scroll = offset;
            else moving = true;
        }
        if (!moving) frames.Stop();
        // Small changes get 25 frames a second and only redraw the top. Drawing is also kept to about a
        // quarter of one core, except while scrolling.
        frames.Interval = Math.Max(large ? 15 : 40, Math.Min(100, (int)(paintTime * (scroll != offset || speed != 0 ? 1.3 : 4))));
        if (large) Invalidate();
        else Invalidate(new Rectangle(0, 0, ClientSize.Width, Math.Max(0, (int)(topHeight - scroll) + 2)));
    }

    protected override void OnResize(EventArgs e) { snap = true; base.OnResize(e); }

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            frames.Dispose();
            appTimer.Dispose();
        }
        base.Dispose(disposing);
    }

    public Dashboard(Icon icon)
    {
        frames.Tick += (s, e) => NextFrame();
        appTimer.Tick += (s, e) => ReadApps();
        SetStyle(ControlStyles.Selectable, true);
        DoubleBuffered = true;
        ResizeRedraw = true;
        BackColor = Back;
        if (icon != null) using (var large = new Icon(icon, 48, 48)) logo = large.ToBitmap();
    }

    public void SetData(List<Reading> list)
    {
        data = list;
        groups = data.GroupBy(r => r.Hardware).Select(g => g.OrderBy(r => r.Sensor == SensorType.Temperature ? 0 : r.Sensor == SensorType.Load ? 1 : 2).ToList()).ToList();
        resting = System.Windows.Forms.Form.ActiveForm == null;
        Func<HardwareType, bool> cpu = t => t == HardwareType.Cpu;
        dials = new[] {
            Pick(cpu, SensorType.Temperature, "Package", "Tctl", "Average"),
            Pick(t => t.ToString().StartsWith("Gpu"), SensorType.Temperature, "Core"),
            Pick(cpu, SensorType.Load, "Total"),
            Pick(t => t == HardwareType.Memory, SensorType.Load, "Memory") };
        if ((DateTime.Now - lastPoint).TotalMilliseconds > 900)
        {
            lastPoint = DateTime.Now;
            foreach (var r in data)
            {
                List<Sample> points;
                if (!past.TryGetValue(r.Key, out points)) past[r.Key] = points = new List<Sample>();
                points.Add(new Sample { At = lastPoint, Value = r.Value });
                if (points.Count > 960) points.RemoveRange(0, 60);
            }
            for (int i = 0; i < 4; i++)
            {
                if (dials[i] == null) continue;
                history[i].Add(dials[i].Value);
                if (history[i].Count > 61) history[i].RemoveAt(0);
            }
            var form = FindForm();
            if (!resting && (form == null || form.WindowState != FormWindowState.Minimized))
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
        speed = 0;
        if (value == offset) return;
        offset = value;
        if (grab >= 0) scroll = value;
        else if (!frames.Enabled) { clock.Restart(); frames.Start(); }
        Invalidate();
    }

    bool OnBar(int x) { return MaxOffset > 0 && x >= ClientSize.Width - 16 * Dpi; }

    protected override void OnMouseWheel(MouseEventArgs e) { base.OnMouseWheel(e); Push(-e.Delta / 120f); }

    const float Coast = 0.32f;

    // Each step of the wheel adds speed, so quick flicks travel further and glide to a stop.
    void Push(float steps)
    {
        if (MaxOffset == 0) return;
        float limit = 9000 * Dpi, boost = 1 + 0.8f * Math.Min(1, Math.Abs(speed) / (2500 * Dpi));
        if (speed * steps < 0) speed = 0;
        speed = Math.Max(-limit, Math.Min(limit, speed + steps * boost * 85 * Dpi / Coast));
        if (!frames.Enabled) { clock.Restart(); frames.Start(); }
    }

    protected override void OnMouseUp(MouseEventArgs e) { base.OnMouseUp(e); grab = -1; Invalidate(); }
    protected override void OnMouseLeave(EventArgs e) { base.OnMouseLeave(e); overBar = false; hovered = hot = null; mouse = new Point(-1, -1); Invalidate(); }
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
            case Keys.Escape:
            case Keys.Back: GoBack(); break;
        }
    }

    protected override void OnMouseDown(MouseEventArgs e)
    {
        base.OnMouseDown(e);
        Focus();
        speed = 0;
        if (e.Button == MouseButtons.XButton1) GoBack();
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
        mouse = e.Location;
        var link = over ? null : LinkAt(e.Location);
        var name = link == null ? null : link.Name;
        if (over != overBar || card != hovered || name != hot || detail != null) { overBar = over; hovered = card; hot = name; Invalidate(); }
        Cursor = link != null ? Cursors.Hand : Cursors.Default;
    }

    Link LinkAt(Point at) { return links.LastOrDefault(l => l.Box.Contains(at.X, at.Y + scroll)); }

    protected override void OnMouseClick(MouseEventArgs e)
    {
        base.OnMouseClick(e);
        if (e.Button != MouseButtons.Left || OnBar(e.X)) return;
        var link = LinkAt(e.Location);
        if (link == null) return;
        link.Click();
        Invalidate();
    }

    void AddLink(string name, RectangleF box, Action click) { if (!partial) links.Add(new Link { Name = name, Box = box, Click = click }); }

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
        if (!partial) cards.Add(new KeyValuePair<RectangleF, string>(new RectangleF(x, y, w, h), name));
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
        partial = !e.ClipRectangle.Contains(ClientRectangle);
        shown = new RectangleF(0, e.ClipRectangle.Y + scroll, ClientSize.Width, e.ClipRectangle.Height);
        g.TranslateTransform(0, -scroll);
        if (!partial)
        {
            links.Clear();
            cards.Clear();
        }
        float slide = Glide("slide", 0, 0, 0.12f, 0.02f, true), turn = Glide("page", 0, 0, 0.07f, 0.01f);
        // A newly opened page slides in from the side while it fades in.
        if (turn > 0) g.TranslateTransform((detail == null ? -30 : 30) * s * turn, 0);
        if (detail == null) PaintHome(g, s, slide);
        else PaintDetail(g, s, slide);
        if (offset > MaxOffset)
        {
            offset = MaxOffset;
            if (snap) scroll = offset;
            else if (!frames.Enabled) { clock.Restart(); frames.Start(); }
            Invalidate();
        }
        g.ResetTransform();
        Veil(g, 1 - turn, 0, 0, ClientSize.Width, ClientSize.Height);
        var thumb = Thumb();
        if (!thumb.IsEmpty) Round(g, Blend(Color.FromArgb(58, 66, 92), Color.FromArgb(104, 114, 146), Glide("scrollbar", overBar || grab >= 0 ? 1 : 0, 0, 0.08f, 0.02f)), thumb.X, thumb.Y, thumb.Width, thumb.Height, thumb.Width);

        snap = false;
        // A partial redraw is cheaper than usual, so it doesn't count.
        if (!partial) paintTime = paintTime * 0.8 + timer.Elapsed.TotalMilliseconds * 0.2;
    }

    // One line in a card: a name, a value and a bar.
    void Line(Graphics g, string key, string label, string text, float value, Color color, float x, float y, float w, float s, float room)
    {
        Write(g, label, normal, hot == key ? Ink : Soft, new RectangleF(x - 2 * s, y, w - room * s, 22 * s), StringAlignment.Near);
        Write(g, text, normal, Ink, new RectangleF(x + w - room * s, y, (room + 2) * s, 22 * s), StringAlignment.Far);
        if (value < 0) return;
        float part = Math.Max(0, Math.Min(value, 100)) / 100;
        Round(g, Track, x, y + 23 * s, w, 4 * s, 2 * s);
        if (part > 0.01f) Round(g, color, x, y + 23 * s, w * part, 4 * s, 2 * s);
    }

    // Bars only animate changes big enough to see, so tiny ones cost nothing.
    float Bar(string name, float value)
    {
        Motion m;
        if (motions.TryGetValue(name, out m) && m.Now == m.Goal && (resting || Math.Abs(m.Now - value) < 3)) m.Now = value;
        return Glide(name, value, 0, 0.12f, 0.5f);
    }

    void SensorLine(Graphics g, Reading r, float x, float y, float w, float s, bool clickable)
    {
        bool bar = r.Sensor == SensorType.Temperature || r.Sensor == SensorType.Load;
        float value = bar ? Bar("bar " + r.Key, r.Value) : -1;
        Line(g, r.Key, r.Label, r.Now, value, r.Sensor == SensorType.Load ? Blue : Heat(value), x, y, w, s, 90);
        if (clickable) AddLink(r.Key, new RectangleF(x - 8 * s, y - 2 * s, w + 16 * s, 31 * s), () => Open(r, r.Label));
    }

    bool Choice(Graphics g, string text, bool on, float right, float y, float s, Action click, out float w)
    {
        w = g.MeasureString(text, normal).Width + 20 * s;
        float light = Glide("choice " + text, on ? 1 : hot == text ? 0.4f : 0, on ? 1 : 0, 0.08f, 0.02f);
        Round(g, Blend(Card, Color.FromArgb(62, 74, 112), light), right - w, y, w, 28 * s, 14 * s);
        Write(g, text, normal, Blend(Soft, Ink, light), new RectangleF(right - w, y, w, 28 * s), StringAlignment.Center);
        AddLink(text, new RectangleF(right - w, y, w, 28 * s), click);
        return on;
    }

    void PaintDetail(Graphics g, float s, float slide)
    {
        float pad = 20 * s, gap = 14 * s, width = ClientSize.Width - pad * 2, w;
        var r = data.FirstOrDefault(d => d.Key == detail);
        List<Sample> points;
        if (!past.TryGetValue(detail, out points)) points = new List<Sample>();
        var sensor = r == null ? SensorType.Load : r.Sensor;
        var color = sensor == SensorType.Temperature ? Heat(r.Value) : r != null && r.Type == HardwareType.Memory ? Violet : sensor == SensorType.Load ? Blue : Teal;

        Choice(g, "\u2039  Back", false, pad + g.MeasureString("\u2039  Back", normal).Width + 20 * s, 16 * s, s, GoBack, out w);
        float left = pad + w + 12 * s, right = pad + width;
        foreach (int m in new[] { 15, 5, 1 })
        {
            int choice = m;
            Choice(g, m + " min", minutes == m, right, 16 * s, s, () => minutes = choice, out w);
            right -= w + 6 * s;
        }
        Write(g, detailTitle, title, Ink, new RectangleF(left, 8 * s, right - left, 44 * s), StringAlignment.Near);

        // The big graph.
        float y = 62 * s, h = 300 * s;
        Tile(g, "graph", pad, y, width, h, 16 * s);
        Write(g, r == null ? "" : r.Hardware, normal, Soft, new RectangleF(pad + 18 * s, y + 12 * s, width - 36 * s, 22 * s), StringAlignment.Near);
        float span = Glide("span", minutes * 60, minutes * 60, 0.12f, 0.3f);
        var end = points.Count == 0 ? DateTime.Now : points[points.Count - 1].At;
        if (points.Count > 1) end = end.AddSeconds(-slide * Math.Min(2, (end - points[points.Count - 2].At).TotalSeconds));
        var view = points.Where(p => (end - p.At).TotalSeconds <= minutes * 60).ToList();
        float high = view.Count == 0 ? 0 : view.Max(p => p.Value), low = view.Count == 0 ? 0 : view.Min(p => p.Value);
        bool percent = sensor == SensorType.Load || sensor == SensorType.Temperature;
        float ceiling = Glide("ceiling " + detail, percent && high <= 100 ? 100 : Nice(high), percent && high <= 100 ? 100 : Nice(high), 0.15f, 0.01f);
        var plot = new RectangleF(pad + 74 * s, y + 46 * s, width - 94 * s, h - 82 * s);
        using (var pen = new Pen(Color.FromArgb(34, 40, 58)))
            for (int i = 0; i <= 4; i++)
            {
                float gy = plot.Bottom - plot.Height * i / 4;
                g.DrawLine(pen, plot.Left, gy, plot.Right, gy);
                Write(g, Reading.Format(sensor, ceiling * i / 4), normal, Soft, new RectangleF(pad, gy - 11 * s, 68 * s, 22 * s), StringAlignment.Far);
            }
        Write(g, minutes == 1 ? "1 minute ago" : minutes + " minutes ago", normal, Soft, new RectangleF(plot.Left - 4 * s, plot.Bottom + 6 * s, 160 * s, 22 * s), StringAlignment.Near);
        Write(g, "Now", normal, Soft, new RectangleF(plot.Right - 96 * s, plot.Bottom + 6 * s, 100 * s, 22 * s), StringAlignment.Far);
        Func<Sample, PointF> place = p => new PointF(plot.Right - (float)(end - p.At).TotalSeconds / span * plot.Width, plot.Bottom - Math.Max(0, Math.Min(1.02f, p.Value / ceiling)) * plot.Height);
        var seen = points.Where(p => (end - p.At).TotalSeconds <= span + 10).ToList();
        if (seen.Count > 1)
        {
            var line = seen.Select(place).ToArray();
            var area = new[] { new PointF(line[0].X, plot.Bottom) }.Concat(line).Concat(new[] { new PointF(line[line.Length - 1].X, plot.Bottom) }).ToArray();
            var clip = g.Save();
            g.SetClip(new RectangleF(plot.X, plot.Y - 4 * s, plot.Width + 2 * s, plot.Height + 4 * s), CombineMode.Intersect);
            using (var fill = new LinearGradientBrush(new RectangleF(plot.X, plot.Y - 5 * s, plot.Width, plot.Height + 10 * s), Color.FromArgb(90, color), Color.FromArgb(4, color), 90f)) g.FillPolygon(fill, area);
            using (var pen = new Pen(color, 2 * s) { LineJoin = LineJoin.Round }) g.DrawLines(pen, line);
            g.Restore(clip);

            // Shows the exact value under the mouse.
            var at = new PointF(mouse.X, mouse.Y + scroll);
            if (plot.Contains(at))
            {
                var near = seen.OrderBy(p => Math.Abs(place(p).X - at.X)).First();
                var dot = place(near);
                if (dot.X >= plot.Left - 1)
                {
                    using (var pen = new Pen(Color.FromArgb(120, Soft)) { DashStyle = DashStyle.Dash }) g.DrawLine(pen, dot.X, plot.Top, dot.X, plot.Bottom);
                    using (var brush = new SolidBrush(Ink)) g.FillEllipse(brush, dot.X - 4 * s, dot.Y - 4 * s, 8 * s, 8 * s);
                    int ago = (int)Math.Round((points[points.Count - 1].At - near.At).TotalSeconds);
                    string note = Reading.Format(sensor, near.Value) + "   " + (ago < 1 ? "now" : ago < 60 ? ago + " s ago" : ago / 60 + " min " + ago % 60 + " s ago");
                    float nw = g.MeasureString(note, normal).Width + 20 * s, nx = Math.Max(plot.Left, Math.Min(plot.Right - nw, dot.X - nw / 2)), ny = dot.Y - 40 * s < plot.Top ? dot.Y + 14 * s : dot.Y - 40 * s;
                    Round(g, Color.FromArgb(52, 60, 86), nx, ny, nw, 28 * s, 8 * s);
                    Write(g, note, normal, Ink, new RectangleF(nx, ny, nw, 28 * s), StringAlignment.Center);
                }
            }
        }
        else Write(g, "Collecting readings...", normal, Soft, plot, StringAlignment.Center);
        y += h + gap;
        topHeight = y;

        // Now, lowest, average and highest in the time shown.
        var facts = new[] {
            Tuple.Create("Now", r == null ? "--" : r.Now),
            Tuple.Create("Lowest", view.Count == 0 ? "--" : Reading.Format(sensor, low)),
            Tuple.Create("Average", view.Count == 0 ? "--" : Reading.Format(sensor, view.Average(p => p.Value))),
            Tuple.Create("Highest", view.Count == 0 ? "--" : Reading.Format(sensor, high)) };
        int across = width > 560 * s ? 4 : 2;
        float fw = (width - gap * (across - 1)) / across, fh = 76 * s;
        for (int i = 0; i < 4; i++)
        {
            float x = pad + i % across * (fw + gap), top = y + i / across * (fh + gap);
            Tile(g, facts[i].Item1, x, top, fw, fh, 16 * s);
            Write(g, facts[i].Item1, normal, Soft, new RectangleF(x + 16 * s, top + 10 * s, fw - 32 * s, 22 * s), StringAlignment.Near);
            Write(g, facts[i].Item2, big, i == 0 ? color : Ink, new RectangleF(x + 14 * s, top + 32 * s, fw - 24 * s, 34 * s), StringAlignment.Near);
        }
        y += (fh + gap) * (4 / across);

        var others = r == null ? new List<Reading>() : data.Where(d => d.Hardware == r.Hardware && d.Key != r.Key).OrderBy(d => d.Sensor == SensorType.Temperature ? 0 : d.Sensor == SensorType.Load ? 1 : 2).ToList();
        bool two = appKind != null && others.Count > 0 && width > 620 * s;
        float cw = two ? (width - gap) / 2 : width, row = 32 * s, leftEnd = y, rightEnd = y;
        if (appKind != null)
        {
            int count = apps == null || apps.Count == 0 ? 1 : apps.Count;
            float ah = Place("apps height", 62 * s + count * row);
            Tile(g, "apps", pad, y, cw, ah, 16 * s);
            float inner = pad + 18 * s, iw = cw - 36 * s;
            Write(g, appKind == "cpu" ? "Apps using the most processor" : appKind == "gpu" ? "Apps using the most graphics" : "Apps using the most memory", bold, Ink, new RectangleF(inner - 2 * s, y + 12 * s, iw, 28 * s), StringAlignment.Near);
            var clip = g.Save();
            g.SetClip(new RectangleF(pad, y, cw, ah - 4 * s), CombineMode.Intersect);
            if (apps == null || apps.Count == 0)
                Write(g, appProblem ?? (apps == null ? "Measuring..." : "Nothing is using much right now."), normal, Soft, new RectangleF(inner - 2 * s, y + 48 * s, iw, 22 * s), StringAlignment.Near);
            else
                for (int i = 0; i < apps.Count; i++)
                {
                    var app = apps[i];
                    // Bars are relative to the top app. Rows glide when the order changes.
                    float bar = Glide("app " + appKind + app.Name, 100 * app.Value / Math.Max(apps[0].Value, 0.01f), 0, 0.18f, 0.2f);
                    float ay = y + Glide("place " + appKind + app.Name, 48 * s + i * row, 48 * s + i * row, 0.12f, 0.5f);
                    Line(g, "app", app.Name, app.Text, bar, appKind == "memory" ? Violet : appKind == "gpu" ? Teal : Blue, inner, ay, iw, s, 80);
                }
            g.Restore(clip);
            leftEnd = y + ah + gap;
        }
        if (others.Count > 0)
        {
            float x = two ? pad + cw + gap : pad, top = two ? y : leftEnd, oh = 62 * s + others.Count * row, inner = x + 18 * s, iw = cw - 36 * s;
            Tile(g, "others", x, top, cw, oh, 16 * s);
            Write(g, "More from " + r.Hardware, bold, Ink, new RectangleF(inner - 2 * s, top + 12 * s, iw, 28 * s), StringAlignment.Near);
            for (int i = 0; i < others.Count; i++) SensorLine(g, others[i], inner, top + 48 * s + i * row, iw, s, true);
            rightEnd = top + oh + gap;
        }
        contentHeight = (int)(Math.Max(leftEnd, rightEnd) + pad - gap);
    }

    // The next round number above the highest value, for the top of the graph.
    static float Nice(float high)
    {
        if (high <= 0) return 1;
        double size = Math.Pow(10, Math.Floor(Math.Log10(high)));
        foreach (var step in new[] { 1, 2, 4, 6, 8, 10 })
            if (high * 1.05 <= step * size) return (float)(step * size);
        return (float)(20 * size);
    }

    void PaintHome(Graphics g, float s, float slide)
    {
        float pulse = Glide("pulse", 0, 0, 0.14f, 0.03f, true);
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
            float value = Glide("dial " + i, r == null ? 0 : r.Value, 0, 0.15f, 0.3f, true);
            var color = i < 2 ? Heat(value) : i == 2 ? Blue : Violet;
            float arrived = Arrive(names[i], i);
            top += (1 - arrived) * 18 * s;
            if (!shown.IntersectsWith(new RectangleF(x, top, dw, dh))) continue;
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
            if (r != null)
            {
                var name = names[i];
                AddLink(name, new RectangleF(x, top, dw, dh), () => Open(r, name));
                float chevron = Glide("chevron " + name, hot == name ? 1 : 0, 0, 0.08f, 0.02f);
                using (var pen = new Pen(Blend(Color.FromArgb(70, 79, 108), Ink, chevron), 1.8f * s) { StartCap = LineCap.Round, EndCap = LineCap.Round, LineJoin = LineJoin.Round })
                {
                    float px = x + dw - 18 * s + 2 * s * chevron, py = top + 20 * s;
                    g.DrawLines(pen, new[] { new PointF(px - 4 * s, py - 5 * s), new PointF(px + 1 * s, py), new PointF(px - 4 * s, py + 5 * s) });
                }
            }
            Veil(g, arrived, x, top, dw, dh);
        }
        y += (dh + gap) * (4 / across);

        int columns = width > 620 * s ? 2 : 1;
        float cw = (width - gap * (columns - 1)) / columns, row = 32 * s;
        var bottoms = Enumerable.Repeat(y, columns).ToArray();
        int order = 3;
        topHeight = y;
        foreach (var all in groups)
        {
            var key = all[0].Hardware;
            bool expanded = open.Contains(key), more = all.Count > 6;
            int col = Array.IndexOf(bottoms, bottoms.Min());
            float foot = more ? 34 * s : 8 * s, goal = 54 * s + (expanded ? all.Count : Math.Min(all.Count, 6)) * row + foot;
            // Cards glide to their new place and size when one is opened or closed.
            float x = Place("x " + key, pad + col * (cw + gap)), top = Place("y " + key, bottoms[col]), h = Place("h " + key, goal);
            bottoms[col] += goal + gap;
            float arrived = Arrive(key, ++order);
            top += (1 - arrived) * 18 * s;
            if (!shown.IntersectsWith(new RectangleF(x, top, cw, h))) continue;
            Tile(g, key, x, top, cw, h, 16 * s);
            float inner = x + 18 * s, iw = cw - 36 * s, ry = top + 48 * s;
            Color tint;
            float tag = Badge(g, Kind(all[0].Type, out tint), tint, inner + iw, top + 16 * s, s);
            Write(g, key, bold, Ink, new RectangleF(inner - 2 * s, top + 12 * s, iw - tag - 6 * s, 28 * s), StringAlignment.Near);
            var clip = g.Save();
            g.SetClip(new RectangleF(x, top, cw, h - foot - 6 * s), CombineMode.Intersect);
            foreach (var r in all)
            {
                if (ry >= top + h - foot - 7 * s) break;
                SensorLine(g, r, inner, ry, iw, s, ry + 28 * s < top + h - foot);
                ry += row;
            }
            g.Restore(clip);
            if (more)
            {
                var box = new RectangleF(inner - 2 * s, top + h - foot, iw, 24 * s);
                Write(g, expanded ? "Show less" : "Show " + (all.Count - 6) + " more", normal, Blue, box, StringAlignment.Near);
                AddLink("more " + key, box, () => { if (!open.Remove(key)) open.Add(key); });
            }
            Veil(g, arrived, x, top, cw, h);
        }

        contentHeight = (int)(bottoms.Max() + pad - gap);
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
    const int Version = 7;
    const string DownloadSite = "https://raw.githubusercontent.com/BurBwastaken/pc-stats-downloads/main/";
    readonly Timer timer = new Timer { Interval = 100 };
    readonly Queue<string> waiting = new Queue<string>(new[] { "Cpu", "Memory", "Gpu", "Motherboard", "Controller", "Storage" });
    readonly List<string> problems = new List<string>();
    readonly Dictionary<IHardware, List<Reading>> cache = new Dictionary<IHardware, List<Reading>>();
    Computer computer;
    Task pending;
    int ticks;
    bool settled;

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
        // Readings slow down while the window is minimised and catch up when it returns.
        Resize += (s, e) => { if (WindowState != FormWindowState.Minimized && timer.Interval == 5000) timer.Interval = 50; };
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
            timer.Interval = waiting.Count > 0 ? 100 : WindowState == FormWindowState.Minimized ? 5000 : 1000;
            if (waiting.Count == 0 && !settled)
            {
                // Loading the sensor library leaves a lot behind.
                settled = true;
                GC.Collect();
            }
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
            if (Reading.Format(s.SensorType, 0) == null) continue;
            list.Add(new Reading
            {
                Key = s.Identifier.ToString(), Hardware = hardware.Name, Type = hardware.HardwareType,
                Sensor = s.SensorType, Name = s.Name, Value = s.Value.Value,
                Now = Reading.Format(s.SensorType, s.Value.Value),
                Max = s.Max.HasValue ? Reading.Format(s.SensorType, s.Max.Value) : ""
            });
        }
        foreach (var sub in hardware.SubHardware) Collect(sub, list);
    }
}
