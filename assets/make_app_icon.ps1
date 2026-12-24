# Draws Hanap's app icon: assets/app_icon.png (window, taskbar) and assets/hanap.ico (hanap.exe).
# A mint folder with a dark blue strip inside. No letters, no magnifier (Franz).
# Run with PowerShell 7 on Windows: pwsh -File assets/make_app_icon.ps1
param([string]$Out = $PSScriptRoot)
Add-Type -AssemblyName System.Drawing
function C([string]$hex) { [Drawing.ColorTranslator]::FromHtml($hex) }
function Round([single]$x, [single]$y, [single]$w, [single]$h, [single]$r) {
    $p = [Drawing.Drawing2D.GraphicsPath]::new(); $d = 2 * $r
    $p.AddArc($x, $y, $d, $d, 180, 90); $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90); $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure(); $p
}
function Fade([single]$top, [single]$bottom, [string]$a, [string]$b) {
    [Drawing.Drawing2D.LinearGradientBrush]::new([Drawing.PointF]::new(0, $top - 1), [Drawing.PointF]::new(0, $bottom + 1), (C $a), (C $b))
}
function Draw([int]$size) {
    # Drawn four times too large and shrunk, for clean edges.
    $n = $size * 4
    $big = [Drawing.Bitmap]::new($n, $n); $g = [Drawing.Graphics]::FromImage($big)
    $g.SmoothingMode = 'AntiAlias'; $g.ScaleTransform($n / 256, $n / 256)
    $back = Fade 34 120 '#5BAA88' '#4A9475'
    $g.FillPath($back, (Round 10 34 104 60 14)); $g.FillPath($back, (Round 10 58 236 120 14))
    $g.FillPath([Drawing.SolidBrush]::new((C '#22365A')), (Round 28 72 200 60 8))
    $g.FillPath((Fade 94 226 '#A6EFCB' '#7FDDAE'), (Round 10 94 236 132 16))
    $g.Dispose()
    $img = [Drawing.Bitmap]::new($size, $size); $g = [Drawing.Graphics]::FromImage($img)
    $g.InterpolationMode = 'HighQualityBicubic'; $g.PixelOffsetMode = 'HighQuality'
    $g.DrawImage($big, [Drawing.Rectangle]::new(0, 0, $size, $size)); $g.Dispose(); $big.Dispose()
    $m = [IO.MemoryStream]::new(); $img.Save($m, [Drawing.Imaging.ImageFormat]::Png); $img.Dispose()
    , $m.ToArray()
}
[IO.File]::WriteAllBytes("$Out/app_icon.png", (Draw 256))
$sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
$pngs = foreach ($s in $sizes) { , (Draw $s) }
$ico = [IO.MemoryStream]::new(); $w = [IO.BinaryWriter]::new($ico)
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
$at = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $side = [byte]($sizes[$i] % 256)
    $w.Write($side); $w.Write($side); $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$pngs[$i].Length); $w.Write([uint32]$at); $at += $pngs[$i].Length
}
foreach ($p in $pngs) { $w.Write([byte[]]$p) }
[IO.File]::WriteAllBytes("$Out/hanap.ico", $ico.ToArray())
