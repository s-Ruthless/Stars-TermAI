# 生成 Stars TermAI 应用图标（assets/app.ico），图案与 assets/icons/logo.svg 保持一致：
# 蓝紫渐变圆角方块 + 白色四角星 + 终端提示符 ">_"。
# 每个尺寸都以 32bpp DIB（BITMAPINFOHEADER + BGRA 像素 + AND 掩码）写入 ICO，
# 兼容 rc.exe 资源编译与 Windows LoadImageW（任务栏 / Alt-Tab 图标）。
param(
    [string]$OutPath = (Join-Path $PSScriptRoot "..\assets\app.ico")
)

Add-Type -AssemblyName System.Drawing

$sizes = @(16, 24, 32, 48, 64, 256)

function New-RoundedRectPath([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = 2 * $r
    $p.AddArc($x, $y, $d, $d, 180, 90)
    $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure()
    return $p
}

function New-IconBitmap([int]$n) {
    $s = [float]$n / 64.0
    $bmp = New-Object System.Drawing.Bitmap($n, $n, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)

    # 圆角方块 + 三段落渐变背景
    $bgPath = New-RoundedRectPath 0 0 $n $n (15 * $s)
    $p1 = New-Object System.Drawing.PointF((6 * $s), (4 * $s))
    $p2 = New-Object System.Drawing.PointF((58 * $s), (60 * $s))
    $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush($p1, $p2, [System.Drawing.Color]::FromArgb(255, 74, 74, 74), [System.Drawing.Color]::FromArgb(255, 10, 10, 10))
    $blend = New-Object System.Drawing.Drawing2D.ColorBlend(3)
    $blend.Colors = @(
        [System.Drawing.Color]::FromArgb(255, 74, 74, 74),
        [System.Drawing.Color]::FromArgb(255, 38, 38, 38),
        [System.Drawing.Color]::FromArgb(255, 10, 10, 10)
    )
    $blend.Positions = @(0.0, 0.55, 1.0)
    $brush.InterpolationColors = $blend
    $g.FillPath($brush, $bgPath)

    # 白色四角星
    $star = New-Object System.Drawing.Drawing2D.GraphicsPath
    $star.StartFigure()
    $star.AddBezier((28 * $s), (9 * $s), (29.5 * $s), (18.5 * $s), (34 * $s), (23 * $s), (43.5 * $s), (24.5 * $s))
    $star.AddBezier((43.5 * $s), (24.5 * $s), (34 * $s), (26 * $s), (29.5 * $s), (30.5 * $s), (28 * $s), (40 * $s))
    $star.AddBezier((28 * $s), (40 * $s), (26.5 * $s), (30.5 * $s), (22 * $s), (26 * $s), (12.5 * $s), (24.5 * $s))
    $star.AddBezier((12.5 * $s), (24.5 * $s), (22 * $s), (23 * $s), (26.5 * $s), (18.5 * $s), (28 * $s), (9 * $s))
    $star.CloseFigure()
    $white = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::White)
    $g.FillPath($white, $star)

    # 终端提示符 ">" 与光标下划线
    $penWidth = [Math]::Max(1.0, 4.2 * $s)
    $pen = New-Object System.Drawing.Pen([System.Drawing.Color]::White, $penWidth)
    $pen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
    $pen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
    $pen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
    $pts = @(
        (New-Object System.Drawing.PointF((20 * $s), (45 * $s))),
        (New-Object System.Drawing.PointF((27 * $s), (50.5 * $s))),
        (New-Object System.Drawing.PointF((20 * $s), (56 * $s)))
    )
    $g.DrawLines($pen, [System.Drawing.PointF[]]$pts)

    $cursorPath = New-RoundedRectPath (32 * $s) (53.5 * $s) (14 * $s) (4.6 * $s) (2.3 * $s)
    $cursorBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 147, 197, 253))
    $g.FillPath($cursorBrush, $cursorPath)

    $g.Dispose()
    $bgPath.Dispose(); $star.Dispose(); $cursorPath.Dispose()
    $brush.Dispose(); $white.Dispose(); $pen.Dispose(); $cursorBrush.Dispose()
    return $bmp
}

function Get-IconDibBytes([System.Drawing.Bitmap]$bmp) {
    $n = $bmp.Width
    $rect = New-Object System.Drawing.Rectangle(0, 0, $n, $n)
    $data = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $stride = $data.Stride
    $raw = New-Object byte[] ($stride * $n)
    [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $raw, 0, $raw.Length)
    $bmp.UnlockBits($data)

    $maskRow = [int]([Math]::Floor(($n + 31) / 32) * 4)
    $maskSize = $maskRow * $n
    $ms = New-Object System.IO.MemoryStream
    $bw = New-Object System.IO.BinaryWriter($ms)
    # BITMAPINFOHEADER
    $bw.Write([uint32]40)
    $bw.Write([int32]$n)
    $bw.Write([int32]($n * 2))
    $bw.Write([uint16]1)
    $bw.Write([uint16]32)
    $bw.Write([uint32]0)
    $bw.Write([uint32]($n * $n * 4 + $maskSize))
    $bw.Write([int32]0); $bw.Write([int32]0); $bw.Write([uint32]0); $bw.Write([uint32]0)
    # 像素：自下而上，BGRA
    for ($y = $n - 1; $y -ge 0; $y--) {
        $bw.Write($raw, $y * $stride, $n * 4)
    }
    # AND 掩码（全 0）
    $zeros = New-Object byte[] $maskSize
    $bw.Write($zeros)
    $bw.Flush()
    $bytes = $ms.ToArray()
    $bw.Dispose(); $ms.Dispose()
    return ,$bytes
}

$entries = @()
foreach ($n in $sizes) {
    $bmp = New-IconBitmap $n
    [byte[]]$dib = Get-IconDibBytes $bmp
    $bmp.Dispose()
    $entries += ,@{ Size = $n; Data = $dib }
}

$headerSize = 6 + 16 * $entries.Count
$offset = $headerSize
$out = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter($out)
$w.Write([uint16]0)
$w.Write([uint16]1)
$w.Write([uint16]$entries.Count)
foreach ($e in $entries) {
    $n = $e.Size
    $dim = if ($n -ge 256) { 0 } else { $n }
    $w.Write([byte]$dim)
    $w.Write([byte]$dim)
    $w.Write([byte]0)
    $w.Write([byte]0)
    $w.Write([uint16]1)
    $w.Write([uint16]32)
    $w.Write([uint32]$e.Data.Length)
    $w.Write([uint32]$offset)
    $offset += $e.Data.Length
}
foreach ($e in $entries) {
    [byte[]]$data = $e.Data
    $w.Write($data, 0, $data.Length)
}
$w.Flush()
[System.IO.File]::WriteAllBytes($OutPath, $out.ToArray())
$w.Dispose(); $out.Dispose()
Write-Output ("wrote {0} ({1} bytes, {2} sizes)" -f $OutPath, (Get-Item $OutPath).Length, $entries.Count)