# Clicks the tray icon ("icon") or selects Quit in its menu ("icon-menu").
param([int]$Process, [string]$Do)
$ErrorActionPreference = "Stop"
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text;
public static class Native {
  delegate bool Each(IntPtr window, IntPtr more);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each each, IntPtr more);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out int process);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder text, int size);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr w, IntPtr l);
  public static IntPtr FindClass(int wanted, string name) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((w, _) => {
      int process; GetWindowThreadProcessId(w, out process);
      var text = new StringBuilder(100); GetClassName(w, text, 100);
      if (process == wanted && text.ToString() == name) found = w;
      return true;
    }, IntPtr.Zero);
    return found;
  }
}
"@
if ($Do -like "icon*") {
  $icon = [Native]::FindClass($Process, "tray_icon_app")
  if ($icon -eq [IntPtr]::Zero) { throw "no icon" }
  $button = if ($Do -eq "icon-menu") { 0x204, 0x205 } else { 0x201, 0x202 }
  $button | ForEach-Object { [void][Native]::PostMessage($icon, 6002, [IntPtr]::Zero, [IntPtr]$_) }
  if ($Do -eq "icon-menu") {
    for ($i = 0; $i -lt 30 -and ($menu = [Native]::FindClass($Process, "#32768")) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 100 }
    if ($menu -eq [IntPtr]::Zero) { throw "no menu" }
    for ($i = 0; $i -lt 20 -and [Native]::FindClass($Process, "#32768") -ne [IntPtr]::Zero; $i++) {
      [void][Native]::PostMessage($menu, 0x100, [IntPtr]0x51, [IntPtr]::Zero)
      Start-Sleep -Milliseconds 200
    }
  }
  exit
}
throw "$Do is not known"
