using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;

/// Captures and drives one window by handle, without touching the real mouse or other windows.
public static class ParityWindow {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int t, uint f);
  [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref Point p);
  [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out RECT r, int n);

  public static void Init() { SetThreadDpiAwarenessContext(new IntPtr(-4)); }

  public static IntPtr Find(int[] pids) {
    Init();
    IntPtr found = IntPtr.Zero; long best = 0;
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (Array.IndexOf(pids, (int)pid) < 0 || !IsWindowVisible(h)) return true;
      RECT r; GetWindowRect(h, out r);
      long area = IsIconic(h) ? long.MaxValue : (long)(r.R - r.L) * (r.B - r.T);
      if (area > best) { best = area; found = h; }
      return true;
    }, IntPtr.Zero);
    return IsIconic(found) || best > 600L * 400 ? found : IntPtr.Zero;
  }

  public static int[] Bounds(IntPtr h) {
    Init();
    RECT r;
    if (DwmGetWindowAttribute(h, 9, out r, 16) != 0) GetWindowRect(h, out r);
    return new[] { r.L, r.T, r.R - r.L, r.B - r.T };
  }

  /// Makes the visible frame exactly w x t physical pixels.
  public static void Resize(IntPtr h, int x, int y, int w, int t) {
    Init();
    RECT o; GetWindowRect(h, out o);
    int[] b = Bounds(h);
    SetWindowPos(h, IntPtr.Zero, x - (b[0] - o.L), y - (b[1] - o.T), w + (o.R - o.L - b[2]), t + (o.B - o.T - b[3]), 0x0014);
  }

  public static void Save(IntPtr h, string path) {
    Init();
    RECT o; GetWindowRect(h, out o);
    int[] b = Bounds(h);
    using (var full = new Bitmap(o.R - o.L, o.B - o.T, PixelFormat.Format32bppRgb)) {
      using (var g = Graphics.FromImage(full)) {
        IntPtr dc = g.GetHdc();
        PrintWindow(h, dc, 2);
        g.ReleaseHdc(dc);
      }
      using (var frame = full.Clone(new Rectangle(b[0] - o.L, b[1] - o.T, b[2], b[3]), full.PixelFormat)) frame.Save(path, ImageFormat.Png);
    }
  }

  static IntPtr Pack(int x, int y) { return new IntPtr((y << 16) | (x & 0xFFFF)); }

  /// Coordinates are logical pixels inside the window; the hit test decides between client and caption messages.
  public static int Click(IntPtr h, double lx, double ly, bool move = false, int count = 1) {
    Init();
    double scale = GetDpiForWindow(h) / 96.0;
    int x = (int)(lx * scale), y = (int)(ly * scale);
    var p = new Point(x, y); ClientToScreen(h, ref p);
    PostMessage(h, 0x0200, IntPtr.Zero, Pack(x, y));
    System.Threading.Thread.Sleep(60);
    int hit = (int)SendMessage(h, 0x0084, IntPtr.Zero, Pack(p.X, p.Y));
    if (move) return hit;
    bool caption = hit != 1;
    IntPtr at = caption ? Pack(p.X, p.Y) : Pack(x, y);
    IntPtr w = caption ? new IntPtr(hit) : new IntPtr(1);
    for (int i = 0; i < count; i++) {
      PostMessage(h, caption ? (i == 0 ? 0x00A1u : 0x00A3u) : 0x0201u, w, at);
      PostMessage(h, caption ? 0x00A2u : 0x0202u, caption ? w : IntPtr.Zero, at);
    }
    return hit;
  }

  public static void Wheel(IntPtr h, double lx, double ly, int notches) {
    Init();
    double scale = GetDpiForWindow(h) / 96.0;
    var p = new Point((int)(lx * scale), (int)(ly * scale));
    PostMessage(h, 0x0200, IntPtr.Zero, Pack(p.X, p.Y));
    ClientToScreen(h, ref p);
    PostMessage(h, 0x020A, new IntPtr((notches * 120) << 16), Pack(p.X, p.Y));
  }

  public static void Close(IntPtr h) { PostMessage(h, 0x0010, IntPtr.Zero, IntPtr.Zero); }
}
