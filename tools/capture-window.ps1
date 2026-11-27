# 用 PrintWindow 直接抓窗口自身内容（不受遮挡/DPI 虚拟化影响）
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -Namespace PW -Name Native -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
'@ -ErrorAction SilentlyContinue
[void][PW.Native]::SetProcessDPIAware()

$root = 'C:\Tools\audcore-midi-bridge\new'
$exe = Join-Path $root 'dist\audcore-midi-control.exe'
$dist = Join-Path $root 'dist'
$out = Join-Path $root 'tools\capture-current.png'

try {
    Get-Process audcore-midi-control -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 400
    $p = Start-Process -FilePath $exe -WorkingDirectory $dist -PassThru
    Start-Sleep -Seconds 7
    $p.Refresh()
    $hwnd = $p.MainWindowHandle
    if ($hwnd -eq [IntPtr]::Zero) { throw "no main window handle" }

    $r = New-Object PW.Native+RECT
    [void][PW.Native]::GetWindowRect($hwnd, [ref]$r)
    $w = $r.Right - $r.Left
    $h = $r.Bottom - $r.Top
    "window: ${w}x${h}"

    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    [void][PW.Native]::PrintWindow($hwnd, $hdc, 0)
    $g.ReleaseHdc($hdc)
    $g.Dispose()
    $bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    "saved: $out"
}
finally {
    Get-Process audcore-midi-control -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 300
}
