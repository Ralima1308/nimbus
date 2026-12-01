# Draws Nimbus's app icon, app\nimbus.ico: icon 1 of the mockups' identity
# board, as app\identity\package\Assets\logo.png shows it (the orb with its
# ring on a dark tile), redrawn at 16, 24, 32, 48, 64 and 256 px rather
# than scaled from the 150 px logo. The small sizes get a slightly larger orb
# and ring and a ring at least about a pixel wide, so it does not fade out.
# Each size is drawn eight times larger and scaled down. Run it from the
# repository in Windows PowerShell (System.Drawing):
#
#   powershell -ExecutionPolicy Bypass -File scripts\make-icon.ps1

Add-Type -AssemblyName System.Drawing

$sizes = 16, 24, 32, 48, 64, 256
$over = 8

function Draw-Icon([int]$size) {
  $n = $size * $over
  $big = New-Object System.Drawing.Bitmap $n, $n, ([System.Drawing.Imaging.PixelFormat]::Format32bppPArgb)
  $g = [System.Drawing.Graphics]::FromImage($big)
  $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
  $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
  $g.Clear([System.Drawing.Color]::Transparent)

  # The tile: a rounded square, a little lighter at the top (the logo's colours).
  $r = 0.24 * $n
  $tile = New-Object System.Drawing.Drawing2D.GraphicsPath
  $tile.AddArc(0, 0, 2 * $r, 2 * $r, 180, 90)
  $tile.AddArc($n - 2 * $r, 0, 2 * $r, 2 * $r, 270, 90)
  $tile.AddArc($n - 2 * $r, $n - 2 * $r, 2 * $r, 2 * $r, 0, 90)
  $tile.AddArc(0, $n - 2 * $r, 2 * $r, 2 * $r, 90, 90)
  $tile.CloseFigure()
  $top = [System.Drawing.Color]::FromArgb(34, 37, 43)
  $bottom = [System.Drawing.Color]::FromArgb(14, 15, 18)
  $fill = New-Object System.Drawing.Drawing2D.LinearGradientBrush (New-Object System.Drawing.PointF 0, -1), (New-Object System.Drawing.PointF 0, ($n + 1)), $top, $bottom
  $g.FillPath($fill, $tile)

  # Small sizes: orb and ring a little larger, the ring at least about a pixel wide.
  $grow = switch ($size) { 16 { 1.15 } 24 { 1.1 } 32 { 1.05 } default { 1.0 } }
  $c = $n / 2

  # The ring: grey, slightly lighter at the top.
  $width = [Math]::Max(0.037 * $size, 0.9 + 0.02 * $size) * $over
  $ring = 0.268 * $n * $grow
  $pen = New-Object System.Drawing.Pen ([System.Drawing.Color]::FromArgb(127, 130, 133)), $width
  $pen.Brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush (New-Object System.Drawing.PointF 0, ($c - $ring - $width)), (New-Object System.Drawing.PointF 0, ($c + $ring + $width)), ([System.Drawing.Color]::FromArgb(128, 131, 134)), ([System.Drawing.Color]::FromArgb(118, 121, 124))
  $g.DrawEllipse($pen, [single]($c - $ring), [single]($c - $ring), [single](2 * $ring), [single](2 * $ring))

  # The orb: white, lit from the upper left, darker towards its edge.
  $orb = 0.1667 * $n * $grow
  $path = New-Object System.Drawing.Drawing2D.GraphicsPath
  $path.AddEllipse([single]($c - $orb), [single]($c - $orb), [single](2 * $orb), [single](2 * $orb))
  $shade = New-Object System.Drawing.Drawing2D.PathGradientBrush $path
  $shade.CenterPoint = New-Object System.Drawing.PointF ([single]($c - 0.2 * $orb)), ([single]($c - 0.32 * $orb))
  $blend = New-Object System.Drawing.Drawing2D.ColorBlend 3
  $blend.Colors = [System.Drawing.Color[]]@(
    [System.Drawing.Color]::FromArgb(104, 109, 118),
    [System.Drawing.Color]::FromArgb(214, 217, 222),
    [System.Drawing.Color]::FromArgb(237, 239, 241))
  $blend.Positions = [single[]]@(0, 0.5, 1)
  $shade.InterpolationColors = $blend
  $g.FillPath($shade, $path)
  $g.Dispose()

  $small = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $s = [System.Drawing.Graphics]::FromImage($small)
  $s.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceCopy
  $s.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
  $s.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
  $s.DrawImage($big, (New-Object System.Drawing.Rectangle 0, 0, $size, $size))
  $s.Dispose()
  $big.Dispose()
  $small
}

# The .ico: a header, one directory entry per size, then each size as a PNG.
$images = foreach ($size in $sizes) {
  $bitmap = Draw-Icon $size
  $stream = New-Object System.IO.MemoryStream
  $bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
  $bitmap.Dispose()
  , $stream.ToArray()
}
$out = New-Object System.IO.MemoryStream
$writer = New-Object System.IO.BinaryWriter $out
$writer.Write([uint16]0)
$writer.Write([uint16]1)
$writer.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
  $side = [byte]($sizes[$i] % 256)  # 256 is written as 0
  $writer.Write($side)
  $writer.Write($side)
  $writer.Write([byte]0)     # no palette
  $writer.Write([byte]0)
  $writer.Write([uint16]1)   # planes
  $writer.Write([uint16]32)  # bits per pixel
  $writer.Write([uint32]$images[$i].Length)
  $writer.Write([uint32]$offset)
  $offset += $images[$i].Length
}
foreach ($image in $images) { $writer.Write($image) }
$writer.Flush()
$file = Join-Path $PSScriptRoot "..\app\nimbus.ico"
[System.IO.File]::WriteAllBytes([System.IO.Path]::GetFullPath($file), $out.ToArray())
"app\nimbus.ico: $($sizes -join ', ') px"

# The taskbar's logo without Windows' plate: a sparse package whose logo has
# no "unplated" form is drawn on a plate in the accent colour, which showed as
# blue corners round the settings window's button (the owner, 2026-12-01).
# These sit beside nimbus.exe with the logo, outside the signed package (no
# re-signing), and resources.pri tells Windows they are there. makepri comes
# with the Windows SDK.
$external = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot "..\app\identity\external"))
$assets = Join-Path $external "Assets"
New-Item -ItemType Directory -Force $assets | Out-Null
Get-ChildItem $assets -Filter "logo.targetsize-*" | Remove-Item
Copy-Item (Join-Path $PSScriptRoot "..\app\identity\package\Assets\logo.png") (Join-Path $assets "logo.png") -Force
foreach ($size in 16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 256) {
  $bitmap = Draw-Icon $size
  foreach ($form in "altform-unplated", "altform-lightunplated") {
    $bitmap.Save((Join-Path $assets "logo.targetsize-$($size)_$form.png"), [System.Drawing.Imaging.ImageFormat]::Png)
  }
  $bitmap.Dispose()
}
$makepri = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makepri.exe" | Sort-Object FullName | Select-Object -Last 1
if (-not $makepri) { throw "makepri.exe not found (Windows SDK)" }
$config = Join-Path $env:TEMP "nimbus-priconfig.xml"
& $makepri.FullName createconfig /cf $config /dq en-US /o | Out-Null
& $makepri.FullName new /pr $external /cf $config /mn (Join-Path $PSScriptRoot "..\app\identity\package\AppxManifest.xml") /of (Join-Path $external "resources.pri") /o | Out-Null
if ($LASTEXITCODE -ne 0) { throw "makepri failed" }
Remove-Item $config
"app\identity\external: unplated logos and resources.pri"
