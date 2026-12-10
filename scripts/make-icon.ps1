<#
.SYNOPSIS
    Draws the app icon (priority bars on a blue tile) and writes assets\app.ico
    and assets\app.png.

.DESCRIPTION
    The icon is drawn from code rather than kept only as a binary, so it can be
    changed and regenerated. Each size is drawn separately, snapped to whole
    pixels, so the bars stay crisp at 16px instead of being a blurred scale-down.
    app.png (64px) is the title bar icon, embedded with include_bytes!.
    Run it after changing the design and commit both files.
#>
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$root = Split-Path $PSScriptRoot
$ico = Join-Path $root 'assets\app.ico'
$png = Join-Path $root 'assets\app.png'
$sizes = 16, 20, 24, 32, 40, 48, 64, 256

# Fluent's default Windows accent (#0F6CBD), and white bars that fade as they
# get shorter: the top program keeps its priority, the ones below give way.
$tile = [System.Drawing.Color]::FromArgb(0x0F, 0x6C, 0xBD)
$bars = @(
    [System.Drawing.Color]::FromArgb(255, 255, 255, 255),
    [System.Drawing.Color]::FromArgb(205, 255, 255, 255),
    [System.Drawing.Color]::FromArgb(150, 255, 255, 255)
)

function New-RoundedRect([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    if ($r -le 0) { $path.AddRectangle((New-Object System.Drawing.RectangleF $x, $y, $w, $h)); return $path }
    $d = [Math]::Min(2 * $r, [Math]::Min($w, $h))
    $path.AddArc($x, $y, $d, $d, 180, 90)
    $path.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $path.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $path.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    $path
}

function Get-IconPng([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.PixelOffsetMode = 'HighQuality'
    $g.Clear([System.Drawing.Color]::Transparent)

    # The design is on an 80-unit grid; edges are rounded to whole pixels at
    # each size.
    $s = $size / 80.0
    $g.FillPath((New-Object System.Drawing.SolidBrush $tile), (New-RoundedRect 0 0 $size $size ([Math]::Max(2, [Math]::Round(18 * $s)))))

    # Three bars, left-aligned, each shorter than the one above.
    $barH = [Math]::Max(2, [Math]::Round(10 * $s))
    $gap = [Math]::Max(1, [Math]::Round(7 * $s))
    $left = [Math]::Round(16 * $s)
    $full = $size - 2 * $left
    $top = [Math]::Round(($size - (3 * $barH + 2 * $gap)) / 2.0)
    $radius = if ($size -ge 32) { $barH / 2.0 } else { 0 }
    $widths = 1.0, 0.7, 0.4
    for ($i = 0; $i -lt 3; $i++) {
        $w = [Math]::Max($barH, [Math]::Round($full * $widths[$i]))
        $y = $top + $i * ($barH + $gap)
        $g.FillPath((New-Object System.Drawing.SolidBrush $bars[$i]), (New-RoundedRect $left $y $w $barH $radius))
    }
    $g.Dispose()

    $stream = New-Object System.IO.MemoryStream
    $bmp.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    , $stream.ToArray()
}

# ICO container with PNG-compressed images (supported since Windows Vista).
$images = foreach ($size in $sizes) { , (Get-IconPng $size) }
$file = New-Object System.IO.MemoryStream
$writer = New-Object System.IO.BinaryWriter $file
$writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $dim = if ($sizes[$i] -ge 256) { 0 } else { $sizes[$i] }
    $writer.Write([byte]$dim); $writer.Write([byte]$dim)
    $writer.Write([byte]0); $writer.Write([byte]0)
    $writer.Write([uint16]1); $writer.Write([uint16]32)
    $writer.Write([uint32]$images[$i].Length); $writer.Write([uint32]$offset)
    $offset += $images[$i].Length
}
foreach ($image in $images) { $writer.Write($image) }
$writer.Flush()

New-Item -ItemType Directory -Force (Split-Path $ico) | Out-Null
[IO.File]::WriteAllBytes($ico, $file.ToArray())
[IO.File]::WriteAllBytes($png, (Get-IconPng 64))
Write-Host "Wrote $ico ($($sizes -join ', ') px) and $png (64 px)"
