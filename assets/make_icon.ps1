# Renders the app icon: "PDF" over "res" in red letters (two centred lines), transparent background.
# Font: the first .ttf/.otf file in this folder whose name contains "1050"
# (LG1050_JW.ttf is kept here). Without it, Arial Black is used as a stand-in.
# Writes icon.ico (for the .exe) and icon.png (for the window title bar).
# Usage:  .\assets\make_icon.ps1   (build.ps1 runs it automatically)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$here = $PSScriptRoot
$red = [Drawing.Color]::FromArgb(255, 226, 6, 18)   # Leica red #E20612
$words = 'PDF', 'res'
$lineGap = 14   # space between the lines, in font units (font size 100)

$fontFile = Get-ChildItem $here -File | Where-Object { $_.Extension -in '.ttf', '.otf' -and $_.Name -match '1050' } | Select-Object -First 1
$pfc = New-Object Drawing.Text.PrivateFontCollection
if ($fontFile) {
    $pfc.AddFontFile($fontFile.FullName)
    $family = $pfc.Families[0]
    Write-Host "Icon font: $($family.Name) ($($fontFile.Name))"
} else {
    $family = New-Object Drawing.FontFamily 'Arial Black'
    Write-Host "Icon font: Arial Black (stand-in; put LG1050_JW.ttf in assets\)"
}
$style = if ($family.IsStyleAvailable([Drawing.FontStyle]::Bold)) { [Drawing.FontStyle]::Bold } else { [Drawing.FontStyle]::Regular }

function Render([int]$size) {
    $bmp = New-Object Drawing.Bitmap $size, $size, ([Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'; $g.Clear([Drawing.Color]::Transparent)
    # Each word as its own outline, then "res" placed just under "PDF", both centred.
    $path = New-Object Drawing.Drawing2D.GraphicsPath
    $lines = foreach ($word in $words) {
        $p = New-Object Drawing.Drawing2D.GraphicsPath
        $p.AddString($word, $family, [int]$style, 100, (New-Object Drawing.PointF 0, 0), [Drawing.StringFormat]::GenericTypographic)
        , $p
    }
    $widest = ($lines | ForEach-Object { $_.GetBounds().Width } | Measure-Object -Maximum).Maximum
    $y = 0.0
    foreach ($p in $lines) {
        $lb = $p.GetBounds()
        $t = New-Object Drawing.Drawing2D.Matrix
        $t.Translate(($widest - $lb.Width) / 2 - $lb.X, $y - $lb.Y)
        $p.Transform($t)
        $path.AddPath($p, $false)
        $y += $lb.Height + $lineGap
    }
    $b = $path.GetBounds()
    $margin = [Math]::Max(1, $size * 0.04)
    $scale = [Math]::Min(($size - 2 * $margin) / $b.Width, ($size - 2 * $margin) / $b.Height)
    $m = New-Object Drawing.Drawing2D.Matrix
    $m.Translate(($size - $b.Width * $scale) / 2, ($size - $b.Height * $scale) / 2)
    $m.Scale($scale, $scale)
    $m.Translate(-$b.X, -$b.Y)
    $path.Transform($m)
    $brush = New-Object Drawing.SolidBrush $red
    $g.FillPath($brush, $path)
    $g.Dispose()
    $ms = New-Object IO.MemoryStream
    $bmp.Save($ms, [Drawing.Imaging.ImageFormat]::Png)
    if ($size -eq 256) { $bmp.Save("$here\icon.png", [Drawing.Imaging.ImageFormat]::Png) }
    $bmp.Dispose()
    , $ms.ToArray()
}

# ICO file with PNG-compressed images.
$sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
$images = foreach ($s in $sizes) { , (Render $s) }
$out = New-Object IO.MemoryStream
$w = New-Object IO.BinaryWriter $out
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $s = $sizes[$i]; $len = $images[$i].Length
    $w.Write([byte]($s % 256)); $w.Write([byte]($s % 256)); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32); $w.Write([uint32]$len); $w.Write([uint32]$offset)
    $offset += $len
}
foreach ($img in $images) { $w.Write($img) }
$w.Flush()
[IO.File]::WriteAllBytes("$here\icon.ico", $out.ToArray())
Write-Host "Wrote assets\icon.ico and assets\icon.png"
