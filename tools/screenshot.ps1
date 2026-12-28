# Avvia l'app su una schermata, cattura la finestra in PNG e chiude il processo.
# Uso: tools\screenshot.ps1 -Archive <file.gadb> -Screen <nome> -Out <file.png> [-Click "x,y"]
# -Click invia uno o più clic ("x,y;x,y") alla sola finestra dell'app (coordinate dell'area client in pixel fisici);
# -After N attende N secondi dopo i clic; -Maximize ingrandisce la finestra a tutto schermo; -Type precompila la ricerca generale (variabile OPENFATT_SEARCH); -Hover "x,y;x,y" sposta solo il mouse.
param([string]$Archive, [string]$Screen = "", [string]$Out, [int]$Wait = 4, [string]$Click = "", [string]$Type = "", [string]$Clicks = "", [string]$Hover = "", [switch]$Maximize, [int]$After = 0)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class W32 {
  public delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(Each cb, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  // La finestra del programma: visibile e con il titolo. Quella di servizio di winit è visibile
  // anche lei, ma senza titolo: presa per sbaglio e ingrandita, dava un'immagine tutta nera.
  public static IntPtr Program(uint pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p != pid || !IsWindowVisible(h)) return true;
      var t = new StringBuilder(260); GetWindowText(h, t, 260);
      if (!t.ToString().StartsWith("openFatt")) return true;
      found = h;
      return false;
    }, IntPtr.Zero);
    return found;
  }
}
"@
[void][W32]::SetProcessDPIAware()
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root 'target\release\openfatt.exe'
if ($env:OPENFATT_EXE) { $exe = $env:OPENFATT_EXE }
$env:OPENFATT_ARCHIVE = $Archive
$env:OPENFATT_SCREEN = $Screen
$env:OPENFATT_SEARCH = $Type
$env:OPENFATT_CLICKS = $Clicks
$p = Start-Process -FilePath $exe -PassThru
try {
  $h = [IntPtr]::Zero
  for ($i = 0; $i -lt 40 -and $h -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250; $h = [W32]::Program([uint32]$p.Id) }
  if ($h -eq [IntPtr]::Zero) { throw "finestra non trovata" }
  [void][W32]::ShowWindow($h, $(if ($Maximize) { 3 } else { 9 }))
  [void][W32]::SetForegroundWindow($h)
  Start-Sleep -Seconds $Wait
  # con archivi grandi la prima finestra trovata può essere provvisoria: si rilegge
  $again = [W32]::Program([uint32]$p.Id)
  if ($again -ne [IntPtr]::Zero) { $h = $again }
  # -Hover "x,y": solo il passaggio del mouse (pixel dell'area client), senza clic
  foreach ($pt in ($Hover.Split(";") | Where-Object { $_ -ne "" })) {
    $xy = $pt.Split(","); $lp = [IntPtr](([int]$xy[1] -shl 16) -bor ([int]$xy[0] -band 0xFFFF))
    [void][W32]::PostMessage($h, 0x200, [IntPtr]0, $lp)
    Start-Sleep -Milliseconds 120
  }
  if ($Hover -ne "") { Start-Sleep -Milliseconds 600 }
  foreach ($pt in ($Click.Split(";") | Where-Object { $_ -ne "" })) {
    $xy = $pt.Split(","); $lp = [IntPtr](([int]$xy[1] -shl 16) -bor ([int]$xy[0] -band 0xFFFF))
    [void][W32]::PostMessage($h, 0x200, [IntPtr]0, $lp)
    Start-Sleep -Milliseconds 300
    [void][W32]::PostMessage($h, 0x201, [IntPtr]1, $lp)
    Start-Sleep -Milliseconds 80
    [void][W32]::PostMessage($h, 0x202, [IntPtr]0, $lp)
    Start-Sleep -Seconds 1
  }
  # -After: attesa dopo i clic (salvataggi differiti del programma)
  if ($After -gt 0) { Start-Sleep -Seconds $After }
  $r = New-Object W32+RECT
  [void][W32]::GetWindowRect($h, [ref]$r)
  $w = $r.R - $r.L; $hh = $r.B - $r.T
  $bmp = New-Object System.Drawing.Bitmap $w, $hh
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  # cattura solo la finestra dell'app (anche se coperta da altre finestre)
  $hdc = $g.GetHdc()
  [void][W32]::PrintWindow($h, $hdc, 2)
  $g.ReleaseHdc($hdc)
  $bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
  Write-Output "salvato $Out ($w x $hh)"
} finally {
  if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
}
