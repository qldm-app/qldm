# Reads and controls windows through UI Automation and window messages. Requests and responses are JSON lines.
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
[Console]::InputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase, System.Drawing, System.Web.Extensions, System.Windows.Forms
Add-Type -ReferencedAssemblies UIAutomationClient, UIAutomationTypes, WindowsBase, System.Drawing @"
using System; using System.Collections.Generic; using System.Drawing; using System.Runtime.InteropServices; using System.Text; using System.Threading;
using System.Windows.Automation;
public static class Ui {
  delegate bool Each(IntPtr window, IntPtr more);
  public struct Rect { public int L, T, R, B; }
  public struct Spot { public int X, Y; }
  [DllImport("user32.dll")] static extern bool EnumWindows(Each each, IntPtr more);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out int process);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder text, int size);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
  [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr window, IntPtr to, uint flags);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out Rect rect);
  [DllImport("user32.dll")] static extern bool ScreenToClient(IntPtr window, ref Spot spot);
  [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int w, int h, uint flags);
  [DllImport("user32.dll")] static extern int GetDpiForWindow(IntPtr window);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int how);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr window, uint message, IntPtr w, IntPtr l);
  [DllImport("user32.dll", SetLastError = true)] static extern bool AttachThreadInput(uint from, uint to, bool on);
  [DllImport("user32.dll")] static extern bool GetKeyboardState(byte[] keys);
  [DllImport("user32.dll")] static extern bool SetKeyboardState(byte[] keys);
  [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
  static Ui() { SetProcessDpiAwarenessContext((IntPtr)(-4)); }

  public static List<object[]> Windows(int wanted) {
    var found = new List<object[]>();
    EnumWindows((w, _) => {
      int process; GetWindowThreadProcessId(w, out process); Rect r; GetWindowRect(w, out r);
      if (process != wanted || !IsWindowVisible(w) || r.R - r.L < 60 || r.B - r.T < 30) return true;
      var text = new StringBuilder(200); GetWindowText(w, text, 200);
      found.Add(new object[] { w.ToInt64(), text.ToString(), r.L, r.T, r.R - r.L, r.B - r.T, GetDpiForWindow(w) });
      return true;
    }, IntPtr.Zero);
    return found;
  }
  public static List<object[]> Read(long window) {
    var ask = new CacheRequest { TreeScope = TreeScope.Subtree, TreeFilter = Automation.RawViewCondition };
    foreach (var p in new AutomationProperty[] { AutomationElement.NameProperty, AutomationElement.ControlTypeProperty, AutomationElement.BoundingRectangleProperty, AutomationElement.IsEnabledProperty, AutomationElement.HasKeyboardFocusProperty, AutomationElement.IsOffscreenProperty, ValuePattern.ValueProperty, TogglePattern.ToggleStateProperty, SelectionItemPattern.IsSelectedProperty, RangeValuePattern.ValueProperty, AutomationElement.HelpTextProperty })
      ask.Add(p);
    var all = new List<object[]>();
    using (ask.Activate()) Walk(AutomationElement.FromHandle((IntPtr)window), 0, all);
    return all;
  }
  static object Known(AutomationElement e, AutomationProperty p) {
    var v = e.GetCachedPropertyValue(p, true);
    return v == AutomationElement.NotSupported ? null : v is Enum ? v.ToString() : v;
  }
  static void Walk(AutomationElement e, int depth, List<object[]> all) {
    var r = e.Cached.BoundingRectangle; bool none = r.IsEmpty || double.IsInfinity(r.X);
    all.Add(new object[] { depth, e.Cached.ControlType.ProgrammaticName.Substring(12), e.Cached.Name, Known(e, ValuePattern.ValueProperty) ?? Known(e, RangeValuePattern.ValueProperty), Known(e, TogglePattern.ToggleStateProperty), Known(e, SelectionItemPattern.IsSelectedProperty),
      e.Cached.IsEnabled, e.Cached.HasKeyboardFocus, e.Cached.IsOffscreen, none ? 0 : (int)r.X, none ? 0 : (int)r.Y, none ? 0 : (int)r.Width, none ? 0 : (int)r.Height });
    foreach (AutomationElement child in e.CachedChildren) Walk(child, depth + 1, all);
  }
  static IntPtr At(long window, int x, int y) {
    var s = new Spot { X = x, Y = y }; ScreenToClient((IntPtr)window, ref s);
    return (IntPtr)((s.Y << 16) | (s.X & 0xffff));
  }
  // Waits until the window has processed its messages. Each round trip lets it take at least one more from the queue.
  static void Settle(IntPtr window) {
    for (int i = 0; i < 12; i++) { SendMessage(window, 0, IntPtr.Zero, IntPtr.Zero); Thread.Sleep(10); }
  }
  static void Held(long window, int held, Action act) {
    if (held == 0) { act(); return; }
    int _; uint there = GetWindowThreadProcessId((IntPtr)window, out _), here = GetCurrentThreadId();
    if (!AttachThreadInput(here, there, true)) throw new Exception("the keys cannot be held: " + Marshal.GetLastWin32Error());
    var before = new byte[256]; GetKeyboardState(before);
    var keys = (byte[])before.Clone();
    Array.Clear(keys, 0, 256);
    if ((held & 1) != 0) keys[0x10] = keys[0xA0] = 0x80;
    if ((held & 2) != 0) keys[0x11] = keys[0xA2] = 0x80;
    SetKeyboardState(keys);
    try { act(); Settle((IntPtr)window); } finally { SetKeyboardState(before); AttachThreadInput(here, there, false); }
  }
  public static int Tries;
  [StructLayout(LayoutKind.Sequential)] struct Input { public int Size; public int Time; }
  [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref Input last);
  static int Idle() { var last = new Input { Size = 8 }; GetLastInputInfo(ref last); return Environment.TickCount - last.Time; }
  public static void Click(long window, int x, int y, bool right, int times, int held, bool frame) {
    var w = (IntPtr)window; var at = At(window, x, y); int more = ((held & 1) != 0 ? 4 : 0) | ((held & 2) != 0 ? 8 : 0);
    if (Idle() > 2000) Aside(w);
    SendMessage(w, 0x200, (IntPtr)more, at); Thread.Sleep(40);
    var there = (IntPtr)((y << 16) | (x & 0xffff));
    int hit = 0;
    for (Tries = 0; Tries < 100; Tries++) {
      SendMessage(w, 0x200, (IntPtr)more, at);
      hit = (int)SendMessage(w, 0x84, IntPtr.Zero, there);
      if (!frame || hit == 8 || hit == 9 || hit == 20) break;
      Thread.Sleep(30);
    }
    if (frame && hit != 8 && hit != 9 && hit != 20) {
      Rect r; Spot s; GetWindowRect(w, out r); GetCursorPos(out s);
      throw new Exception("this is no button of the title bar for Windows, but part " + hit + ". State " + State(window) + ", window at " + r.L + "," + r.T + "," + r.R + "," + r.B + ", pointer at " + s.X + "," + s.Y + ", last input by a person " + Idle() + " ms ago");
    }
    if (hit == 8 || hit == 9 || hit == 20) {
      PostMessage(w, 0xA0, (IntPtr)hit, there); PostMessage(w, 0xA1, (IntPtr)hit, there); PostMessage(w, 0xA2, (IntPtr)hit, there);
      return;
    }
    if (hit != 1) throw new Exception("a click there would not reach the control, but part " + hit + " of the window's frame");
    Held(window, held, () => {
      for (int i = 0; i < times; i++) {
        SendMessage(w, right ? 0x204u : 0x201u, (IntPtr)((right ? 2 : 1) | more), at);
        SendMessage(w, right ? 0x205u : 0x202u, (IntPtr)more, at);
      }
    });
  }
  [DllImport("user32.dll")] static extern bool GetCursorPos(out Spot spot);
  public static int[] Under(long window) {
    Rect r; Spot s; GetWindowRect((IntPtr)window, out r); GetCursorPos(out s);
    SetWindowPos((IntPtr)window, (IntPtr)(-1), s.X - (r.R - r.L) / 2, s.Y - (r.B - r.T) / 2, 0, 0, 0x11);
    return new[] { r.L, r.T };
  }
  public static void Press(bool down) { var keys = new byte[256]; GetKeyboardState(keys); keys[1] = (byte)(down ? 0x80 : 0); SetKeyboardState(keys); }
  [StructLayout(LayoutKind.Sequential)] struct Gui { public int Size, Flags; public IntPtr Active, Focus, Capture, Menu, Moving, Caret; public Rect At; }
  [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread, ref Gui about);
  public static void Nudge() {
    uint thread = GetCurrentThreadId();
    new Thread(() => {
      for (int i = 0; i < 150; i++) {
        Thread.Sleep(30);
        var g = new Gui(); g.Size = Marshal.SizeOf(typeof(Gui));
        if (!GetGUIThreadInfo(thread, ref g) || g.Capture == IntPtr.Zero) { if (i > 20) return; continue; }
        Spot s; GetCursorPos(out s);
        if (i < 100) PostMessage(g.Capture, 0x200, (IntPtr)1, At((long)g.Capture, s.X, s.Y));
        else PostMessage(g.Capture, 0x100, (IntPtr)27, IntPtr.Zero);
      }
    }) { IsBackground = true }.Start();
  }
  public static void Back(long window, int x, int y) { SetWindowPos((IntPtr)window, (IntPtr)(-2), x, y, 0, 0, 0x11); }
  public static int State(long window) { return IsIconic((IntPtr)window) ? 1 : IsZoomed((IntPtr)window) ? 2 : 0; }
  [DllImport("user32.dll")] static extern bool IsIconic(IntPtr window);
  [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr window);
  public static void Move(long window, int x, int y) { PostMessage((IntPtr)window, 0x200, IntPtr.Zero, At(window, x, y)); }
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  // The real pointer would keep other entries of a menu selected.
  static void Aside(IntPtr w) {
    Rect r; Spot s; GetWindowRect(w, out r); GetCursorPos(out s);
    if (s.X < r.L || s.X >= r.R || s.Y < r.T || s.Y >= r.B) return;
    bool free = r.L > 0 || r.T > 0;
    SetCursorPos(free ? 0 : r.R + 5, free ? 0 : r.B + 5); Thread.Sleep(60);
  }
  // Windows sends moves without a button to the window under the real pointer, which would end up in the drag.
  public static void Drag(long window, int x, int y, int toX, int toY) {
    var w = (IntPtr)window; Rect r; Spot s;
    GetWindowRect(w, out r); GetCursorPos(out s);
    bool inside = s.X >= r.L && s.X < r.R && s.Y >= r.T && s.Y < r.B;
    if (inside) { SetCursorPos(r.L > 0 || r.T > 0 ? 0 : r.R + 5, r.L > 0 || r.T > 0 ? 0 : r.B + 5); Thread.Sleep(60); }
    PostMessage(w, 0x200, IntPtr.Zero, At(window, x, y)); Thread.Sleep(40);
    PostMessage(w, 0x201, (IntPtr)1, At(window, x, y)); Thread.Sleep(40);
    for (int i = 1; i <= 12; i++) { PostMessage(w, 0x200, (IntPtr)1, At(window, x + (toX - x) * i / 12, y + (toY - y) * i / 12)); Thread.Sleep(25); }
    PostMessage(w, 0x202, IntPtr.Zero, At(window, toX, toY));
    if (inside) { Thread.Sleep(150); SetCursorPos(s.X, s.Y); }
  }
  public static void Wheel(long window, int x, int y, int by, bool across) { PostMessage((IntPtr)window, across ? 0x20Eu : 0x20Au, (IntPtr)(by << 16), (IntPtr)((y << 16) | (x & 0xffff))); }
  public static void Type(long window, string text) { foreach (char c in text) PostMessage((IntPtr)window, 0x102, (IntPtr)c, (IntPtr)1); }
  public static void Key(long window, int key, int held) {
    Held(window, held, () => {
      PostMessage((IntPtr)window, 0x100, (IntPtr)key, (IntPtr)1);
      PostMessage((IntPtr)window, 0x101, (IntPtr)key, (IntPtr)unchecked((int)0xC0000001));
    });
  }
  public static void Size(long window, int w, int h) { int dpi = GetDpiForWindow((IntPtr)window); SetWindowPos((IntPtr)window, IntPtr.Zero, 0, 0, w * dpi / 96, h * dpi / 96, 0x16); }
  public static bool Drawn(long window) {
    Rect r; GetWindowRect((IntPtr)window, out r); int w = r.R - r.L, h = r.B - r.T;
    using (var picture = new Bitmap(w, h)) {
      using (var g = Graphics.FromImage(picture)) { var to = g.GetHdc(); PrintWindow((IntPtr)window, to, 2); g.ReleaseHdc(to); }
      var seen = new HashSet<int>();
      for (int x = w / 8; x < w * 7 / 8; x += 7) for (int y = h / 8; y < h * 7 / 8; y += 7) seen.Add(picture.GetPixel(x, y).ToArgb());
      return seen.Count > 2;
    }
  }
  public static void Picture(long window, string file) {
    Rect r; GetWindowRect((IntPtr)window, out r);
    using (var picture = new Bitmap(r.R - r.L, r.B - r.T)) {
      using (var g = Graphics.FromImage(picture)) { var to = g.GetHdc(); PrintWindow((IntPtr)window, to, 2); g.ReleaseHdc(to); }
      picture.Save(file);
    }
  }
}
"@
function Send-Text($window, [string]$text) {
  $was = [Ui]::Under($window)
  try {
    $data = New-Object System.Windows.Forms.DataObject
    $data.SetData([System.Windows.Forms.DataFormats]::UnicodeText, $text)
    [void][System.Windows.Forms.Application]::OleRequired()
    $from = New-Object System.Windows.Forms.Control
    [void]$from.Handle
    $end = [DateTime]::Now.AddMilliseconds(400)
    $from.add_QueryContinueDrag({ if (-not $_.EscapePressed) { $_.Action = if ([DateTime]::Now -lt $end) { "Continue" } else { "Drop" } } }.GetNewClosure())
    [Ui]::Press($true)
    [Ui]::Nudge()
    "$($from.DoDragDrop($data, "Copy, Link"))" -ne "None"
  } finally { [Ui]::Press($false); [Ui]::Back($window, $was[0], $was[1]) }
}
$json = New-Object System.Web.Script.Serialization.JavaScriptSerializer
$json.MaxJsonLength = [int]::MaxValue
while ($null -ne ($line = [Console]::In.ReadLine())) {
  $answer = $null
  try {
    $q = $json.DeserializeObject($line)
    $answer = switch ($q.do) {
      "process" { (Get-Process -Name $q.name -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $q.path } | Select-Object -First 1).Id }
      "windows" { , [Ui]::Windows($q.process) }
      "read" { , [Ui]::Read($q.window) }
      "click" { [Ui]::Click($q.window, $q.x, $q.y, [bool]$q.right, $(if ($q.times) { $q.times } else { 1 }), [int]$q.held, [bool]$q.frame); [Ui]::Tries }
      "move" { [Ui]::Move($q.window, $q.x, $q.y) }
      "drag" { [Ui]::Drag($q.window, $q.x, $q.y, $q.toX, $q.toY) }
      "wheel" { [Ui]::Wheel($q.window, $q.x, $q.y, $q.by, [bool]$q.across) }
      "type" { [Ui]::Type($q.window, $q.text) }
      "key" { [Ui]::Key($q.window, $q.key, [int]$q.held) }
      "size" { [Ui]::Size($q.window, $q.width, $q.height) }
      "close" { [void][Ui]::PostMessage([IntPtr]$q.window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) }
      "show" { [void][Ui]::ShowWindow([IntPtr]$q.window, $q.how) }
      "drop" { Send-Text $q.window $q.text }
      "state" { @("normal", "minimised", "maximised")[[Ui]::State($q.window)] }
      "drawn" { [Ui]::Drawn($q.window) }
      "picture" { [Ui]::Picture($q.window, $q.file) }
    }
    $out = if ($null -eq $answer) { '{"ok":null}' } else { $json.Serialize(@{ ok = $answer }) }
  } catch {
    $e = $_.Exception; while ($e.InnerException) { $e = $e.InnerException }
    $out = $json.Serialize(@{ error = "$($e.GetType().Name) 0x$($e.HResult.ToString('X8')): $($e.Message)" })
  }
  [Console]::Out.WriteLine($out)
}
