# Verify: collapse-sidebar button, and size cursor over the column splitter.
# Uses window messages only (no simulated real mouse), then restores settings.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -Namespace PN -Name W -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")] public static extern IntPtr LoadCursorW(IntPtr inst, IntPtr name);
[DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr CopyIcon(IntPtr h);
[DllImport("user32.dll")] public static extern bool DrawIconEx(IntPtr hdc, int x, int y, IntPtr icon, int cx, int cy, uint step, IntPtr brush, uint flags);
[DllImport("user32.dll")] public static extern bool GetCursorInfo(ref CURSORINFO ci);
[DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
[StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
[StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
[StructLayout(LayoutKind.Sequential)] public struct CURSORINFO { public int cbSize; public int flags; public IntPtr hCursor; public POINT pt; }
'@ -ErrorAction SilentlyContinue
[void][PN.W]::SetProcessDPIAware()

$root = 'C:\Tools\audcore-midi-bridge\new'
$exe = Join-Path $root 'dist\audcore-midi-control.exe'
$dist = Join-Path $root 'dist'
$settingsPath = Join-Path $dist 'data\settings.json'
$shotCollapsed = Join-Path $root 'tools\capture-collapsed.png'
$shotExpanded = Join-Path $root 'tools\capture-expanded.png'

$WM_MOUSEMOVE = 0x0200
$WM_LBUTTONDOWN = 0x0201
$WM_LBUTTONUP = 0x0202
$WM_SETCURSOR = 0x0020
$HTCLIENT = 1

function LParamXY([int]$x, [int]$y) { [IntPtr]((($y -band 0xFFFF) -shl 16) -bor ($x -band 0xFFFF)) }
function PostMsg([IntPtr]$h, [uint32]$msg, [IntPtr]$w, [IntPtr]$l) { [void][PN.W]::PostMessage($h, $msg, $w, $l) }

# scale read from settings (ui_scale), panel width too
$orig = [System.IO.File]::ReadAllText($settingsPath)
$cfg = $orig | ConvertFrom-Json
$scale = [double]$cfg.ui_scale
$panelLogical = [int]$cfg.panel_width
$wasCollapsed = [bool]$cfg.panel_collapsed

function Shot([IntPtr]$h, [string]$path) {
    $r = New-Object PN.W+RECT
    [void][PN.W]::GetClientRect($h, [ref]$r)
    $bmp = New-Object System.Drawing.Bitmap -ArgumentList $r.Right, $r.Bottom
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    [void][PN.W]::PrintWindow($h, $hdc, 1)
    $g.ReleaseHdc($hdc)
    $g.Dispose()
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}

try {
    Get-Process audcore-midi-control -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 400
    $p = Start-Process -FilePath $exe -WorkingDirectory $dist -PassThru
    Start-Sleep -Seconds 7
    $p.Refresh()
    $hwnd = $p.MainWindowHandle
    if ($hwnd -eq [IntPtr]::Zero) { throw 'no main window' }

    $cr = New-Object PN.W+RECT
    [void][PN.W]::GetClientRect($hwnd, [ref]$cr)
    $cwPhys = $cr.Right; $chPhys = $cr.Bottom
    $cw = [int][Math]::Round($cwPhys / $scale)
    $ch = [int][Math]::Round($chPhys / $scale)
    "client physical ${cwPhys}x${chPhys}, logical ${cw}x${ch}"

    # --- collapse button (title bar, left of the close button) ---
    $bx = [int][Math]::Round(($cw - 68) * $scale)
    $by = [int][Math]::Round(22 * $scale)
    PostMsg $hwnd $WM_LBUTTONDOWN ([IntPtr]1) (LParamXY $bx $by)
    PostMsg $hwnd $WM_LBUTTONUP ([IntPtr]0) (LParamXY $bx $by)
    Start-Sleep -Milliseconds 900
    $now = Get-Content $settingsPath -Raw -Encoding UTF8 | ConvertFrom-Json
    "after click #1: panel_collapsed=$($now.panel_collapsed) (was $wasCollapsed)"
    Shot $hwnd $shotCollapsed

    # capture the geometric facts of the collapsed layout
    "collapsed screenshot: $shotCollapsed"

    # --- expand again ---
    PostMsg $hwnd $WM_LBUTTONDOWN ([IntPtr]1) (LParamXY $bx $by)
    PostMsg $hwnd $WM_LBUTTONUP ([IntPtr]0) (LParamXY $bx $by)
    Start-Sleep -Milliseconds 900
    $now2 = Get-Content $settingsPath -Raw -Encoding UTF8 | ConvertFrom-Json
    "after click #2: panel_collapsed=$($now2.panel_collapsed)"
    Shot $hwnd $shotExpanded

    # --- cursor over the column splitter ---
    # 必须让真实指针进入客户区：程序用 TrackMouseEvent 监听离开，合成 WM_MOUSEMOVE
    # 会被随后的 WM_MOUSELEAVE 清掉 hover，所以这里短暂移动指针并在结束后复位。
    # 先把窗口提到前台，否则指针落点可能被别的窗口挡住，消息根本到不了本程序。
    [void][PN.W]::SetForegroundWindow($hwnd)
    Start-Sleep -Milliseconds 400
    $bodyY = 80
    $bodyH = $ch - $bodyY
    $sx = [int][Math]::Round(($cw - $panelLogical - 2) * $scale)
    $sy = [int][Math]::Round(($bodyY + $bodyH / 2) * $scale)
    $origPos = New-Object PN.W+POINT
    [void][PN.W]::GetCursorPos([ref]$origPos)
    $target = New-Object PN.W+POINT
    $target.X = $sx; $target.Y = $sy
    [void][PN.W]::ClientToScreen($hwnd, [ref]$target)
    [void][PN.W]::SetCursorPos($target.X, $target.Y)
    Start-Sleep -Milliseconds 600
    $under = [PN.W]::WindowFromPoint($target)
    "pointer target screen=$($target.X),$($target.Y) window_from_point=$under hwnd=$hwnd same=$($under -eq $hwnd)"
    $width = [PN.W]::LoadCursorW([IntPtr]::Zero, [IntPtr]32644)
    $arrow = [PN.W]::LoadCursorW([IntPtr]::Zero, [IntPtr]32512)
    # SendMessage 的返回值 = 窗口过程对 WM_SETCURSOR 的处理结果：
    # 1 表示我们自己设了光标（在分隔条上），0 表示交给 DefWindowProc（普通箭头）
    $handled = [PN.W]::SendMessage($hwnd, $WM_SETCURSOR, $hwnd, [IntPtr]$HTCLIENT)
    Start-Sleep -Milliseconds 200
    $ci = New-Object PN.W+CURSORINFO
    $ci.cbSize = 24
    [void][PN.W]::GetCursorInfo([ref]$ci)
    "WM_SETCURSOR over splitter -> handled=$($handled)  cursor=$($ci.hCursor)  arrow=$arrow  sizewe=$width  differs_from_arrow=$($ci.hCursor -ne $arrow)"

    # --- cursor well inside the channel area (should NOT be sizewe) ---
    $target2 = New-Object PN.W+POINT
    $target2.X = [int](200 * $scale); $target2.Y = [int](200 * $scale)
    [void][PN.W]::ClientToScreen($hwnd, [ref]$target2)
    [void][PN.W]::SetCursorPos($target2.X, $target2.Y)
    Start-Sleep -Milliseconds 600
    $handled2 = [PN.W]::SendMessage($hwnd, $WM_SETCURSOR, $hwnd, [IntPtr]$HTCLIENT)
    Start-Sleep -Milliseconds 200
    $ci2 = New-Object PN.W+CURSORINFO
    $ci2.cbSize = 24
    [void][PN.W]::GetCursorInfo([ref]$ci2)
    "WM_SETCURSOR over channels -> handled=$($handled2)  cursor=$($ci2.hCursor)  equals_arrow=$($ci2.hCursor -eq $arrow)"
    [void][PN.W]::SetCursorPos($origPos.X, $origPos.Y)
}
finally {
    Get-Process audcore-midi-control -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 400
    # restore panel_collapsed to the value found at start
    $cur = Get-Content $settingsPath -Raw -Encoding UTF8
    $obj = $cur | ConvertFrom-Json
    $obj.panel_collapsed = $wasCollapsed
    $obj | ConvertTo-Json -Depth 8 | Set-Content $settingsPath -Encoding UTF8
    'cleanup done; panel_collapsed restored'
}
