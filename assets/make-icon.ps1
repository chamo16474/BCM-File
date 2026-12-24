# Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.
# Draws icon.ico and icon.png. Run it again after changing the drawing.
Add-Type -AssemblyName System.Drawing
function Rounded($x,$y,$w,$h,$r){$p=New-Object Drawing.Drawing2D.GraphicsPath;$d=2*$r;$p.AddArc($x,$y,$d,$d,180,90);$p.AddArc($x+$w-$d,$y,$d,$d,270,90);$p.AddArc($x+$w-$d,$y+$h-$d,$d,$d,0,90);$p.AddArc($x,$y+$h-$d,$d,$d,90,90);$p.CloseFigure();$p}
function Blend($y,$h,$from,$to){New-Object Drawing.Drawing2D.LinearGradientBrush (New-Object Drawing.RectangleF 0,($y-1),256,($h+2)),([Drawing.ColorTranslator]::FromHtml($from)),([Drawing.ColorTranslator]::FromHtml($to)),70.0}
function Draw($size){
  $b=New-Object Drawing.Bitmap $size,$size;$g=[Drawing.Graphics]::FromImage($b);$g.SmoothingMode='AntiAlias';$g.PixelOffsetMode='HighQuality';$g.ScaleTransform($size/256,$size/256)
  $g.FillPath((Blend 34 190 '#4338CA' '#1E3A8A'),(Rounded 14 34 120 90 20))
  $g.FillPath((Blend 58 164 '#4F46E5' '#1D4ED8'),(Rounded 14 58 228 164 24))
  $g.FillPath((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(235,255,255,255))),(Rounded 40 74 176 110 12))
  $g.FillPath((Blend 100 126 '#38BDF8' '#6366F1'),(Rounded 14 100 228 126 24))
  # A lightning bolt: the fast one.
  $bolt=[Drawing.PointF[]]@((New-Object Drawing.PointF 142,112),(New-Object Drawing.PointF 98,170),(New-Object Drawing.PointF 124,170),(New-Object Drawing.PointF 114,214),(New-Object Drawing.PointF 160,154),(New-Object Drawing.PointF 133,154))
  $g.FillPolygon([Drawing.Brushes]::White,$bolt);$g.Dispose();$b}
$images=foreach($s in 256,128,64,48,32,24,20,16){$b=Draw $s;$m=New-Object IO.MemoryStream;$b.Save($m,[Drawing.Imaging.ImageFormat]::Png);if($s -eq 256){[IO.File]::WriteAllBytes("$PSScriptRoot\icon.png",$m.ToArray())};,@($s,$m.ToArray())}
$o=New-Object IO.MemoryStream;$w=New-Object IO.BinaryWriter $o
$w.Write([uint16]0);$w.Write([uint16]1);$w.Write([uint16]$images.Count);$at=6+16*$images.Count
foreach($i in $images){$s=$i[0] % 256;$w.Write([byte]$s);$w.Write([byte]$s);$w.Write([uint16]0);$w.Write([uint16]1);$w.Write([uint16]32);$w.Write([uint32]$i[1].Length);$w.Write([uint32]$at);$at+=$i[1].Length}
foreach($i in $images){$w.Write([byte[]]$i[1])}
[IO.File]::WriteAllBytes("$PSScriptRoot\icon.ico",$o.ToArray())
