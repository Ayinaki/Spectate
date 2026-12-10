# Captures the mpv video surface of a running Spectate, or compares two
# captures. A capture problem exits 2, the same as two identical frames, so a
# caller can treat either as a failed assertion.
#
# The app hides the video host for a moment while it reloads after a stall, so
# a single look can land on a hidden window. The capture polls the window and
# the painted pixels for up to 15 seconds before it gives up.
param(
  [int]$AppId = 0,
  [string]$Path = '',
  [string]$First = '',
  [string]$Second = ''
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class SmokeFrame {
  [StructLayout(LayoutKind.Sequential)]
  public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
  public delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc proc, IntPtr lParam);
  [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumProc proc, IntPtr lParam);
  [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr hwnd, uint cmd);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();

  // The video host is an owned popup, not a child of the app window.
  public static IntPtr VideoHost(IntPtr owner) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((hwnd, l) => {
      if (GetWindow(hwnd, 4) == owner) {
        RECT r; GetWindowRect(hwnd, out r);
        if (IsWindowVisible(hwnd) && r.Right > r.Left && r.Bottom > r.Top) {
          found = hwnd;
          return false;
        }
      }
      return true;
    }, IntPtr.Zero);
    return found;
  }

  // mpv draws into a child of the host; the largest visible child is the frame.
  public static IntPtr VideoChild(IntPtr host) {
    IntPtr found = IntPtr.Zero;
    long best = 0;
    EnumChildWindows(host, (hwnd, l) => {
      RECT r; GetWindowRect(hwnd, out r);
      long area = (long)(r.Right - r.Left) * (r.Bottom - r.Top);
      if (IsWindowVisible(hwnd) && area > best) { best = area; found = hwnd; }
      return true;
    }, IntPtr.Zero);
    return found;
  }

  public static int CentreDiff(byte[] a, int strideA, byte[] b, int strideB, int w, int h) {
    int diff = 0;
    for (int y = h / 4; y < h * 3 / 4; y++) {
      for (int x = w / 4; x < w * 3 / 4; x++) {
        int i = y * strideA + x * 4;
        int j = y * strideB + x * 4;
        int d = Math.Abs(a[i] - b[j]) + Math.Abs(a[i + 1] - b[j + 1]) + Math.Abs(a[i + 2] - b[j + 2]);
        if (d > 30) diff++;
      }
    }
    return diff;
  }
}
'@

function Read-FramePixels {
  param([string]$FramePath)
  $image = [System.Drawing.Bitmap]::FromFile($FramePath)
  try {
    $rect = [System.Drawing.Rectangle]::new(0, 0, $image.Width, $image.Height)
    $data = $image.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    try {
      $bytes = New-Object byte[] ($data.Stride * $image.Height)
      [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $bytes, 0, $bytes.Length)
    } finally {
      $image.UnlockBits($data)
    }
    return @{ Bytes = $bytes; Stride = $data.Stride; Width = $image.Width; Height = $image.Height }
  } finally {
    $image.Dispose()
  }
}

if ($First -and $Second) {
  if (-not (Test-Path $First) -or -not (Test-Path $Second)) {
    Write-Output 'warning: a frame is missing, the comparison cannot run'
    exit 2
  }
  $a = Read-FramePixels $First
  $b = Read-FramePixels $Second
  $w = [Math]::Min($a.Width, $b.Width)
  $h = [Math]::Min($a.Height, $b.Height)
  $diff = [SmokeFrame]::CentreDiff($a.Bytes, $a.Stride, $b.Bytes, $b.Stride, $w, $h)
  Write-Output "frames differ in $diff pixels of the centre half"
  if ($diff -eq 0) { exit 2 }
  exit 0
}

if (-not $Path) { Write-Output 'warning: no path and nothing to compare'; exit 2 }

# Counts the lit pixels in the centre half. A blank surface has almost none.
function Test-FrameContent {
  param([string]$FramePath)
  $frame = Read-FramePixels $FramePath
  $lit = 0
  for ($y = [int]($frame.Height / 4); $y -lt [int]($frame.Height * 3 / 4); $y++) {
    for ($x = [int]($frame.Width / 4); $x -lt [int]($frame.Width * 3 / 4); $x++) {
      $i = $y * $frame.Stride + $x * 4
      if (($frame.Bytes[$i] + $frame.Bytes[$i + 1] + $frame.Bytes[$i + 2]) -gt 60) { $lit++ }
    }
  }
  return $lit
}

[SmokeFrame]::SetProcessDPIAware() | Out-Null

$waitSeconds = 15
$deadline = (Get-Date).AddSeconds($waitSeconds)
$lastProblem = 'no attempt was made'
$captured = $false

while (-not $captured -and (Get-Date) -lt $deadline) {
  try {
    $window = Get-Process -Id $AppId -ErrorAction Stop
    $hwnd = $window.MainWindowHandle
  } catch {
    $lastProblem = 'the app process is gone'
    Start-Sleep -Milliseconds 100
    continue
  }
  if ($hwnd -eq [IntPtr]::Zero) {
    $lastProblem = 'the app has no main window handle'
    Start-Sleep -Milliseconds 100
    continue
  }
  $hostWindow = [SmokeFrame]::VideoHost($hwnd)
  if ($hostWindow -eq [IntPtr]::Zero) {
    $lastProblem = 'no visible video host window'
    Start-Sleep -Milliseconds 100
    continue
  }
  $video = [SmokeFrame]::VideoChild($hostWindow)
  if ($video -eq [IntPtr]::Zero) { $video = $hostWindow }
  $rect = New-Object SmokeFrame+RECT
  if (-not [SmokeFrame]::GetWindowRect($video, [ref]$rect)) {
    $lastProblem = 'GetWindowRect failed on the video window'
    Start-Sleep -Milliseconds 100
    continue
  }
  $width = $rect.Right - $rect.Left
  $height = $rect.Bottom - $rect.Top
  if ($width -le 0 -or $height -le 0) {
    $lastProblem = 'the video window has no size'
    Start-Sleep -Milliseconds 100
    continue
  }
  $printed = $false
  $bitmap = New-Object System.Drawing.Bitmap($width, $height)
  try {
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    try {
      $hdc = $graphics.GetHdc()
      try {
        $printed = [SmokeFrame]::PrintWindow($video, $hdc, 2)
        if (-not $printed) { $printed = [SmokeFrame]::PrintWindow($video, $hdc, 0) }
      } finally {
        $graphics.ReleaseHdc($hdc)
      }
    } finally {
      $graphics.Dispose()
    }
    if ($printed) {
      Remove-Item $Path -ErrorAction SilentlyContinue
      $bitmap.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
    }
  } catch {
    $lastProblem = "the capture failed: $($_.Exception.Message)"
    Start-Sleep -Milliseconds 100
    continue
  } finally {
    $bitmap.Dispose()
  }
  if (-not $printed) {
    $lastProblem = 'PrintWindow returned false'
    Start-Sleep -Milliseconds 100
    continue
  }
  $lit = Test-FrameContent $Path
  if ($lit -lt 100) {
    $lastProblem = "the captured frame was blank ($lit lit pixels)"
    Remove-Item $Path -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 100
    continue
  }
  Write-Output "captured $Path ${width}x${height} $((Get-Item $Path).Length) bytes (PrintWindow=$printed, lit=$lit)"
  $captured = $true
}

if (-not $captured) {
  Write-Output "warning: no video frame in ${waitSeconds} seconds: $lastProblem"
  exit 2
}
exit 0
