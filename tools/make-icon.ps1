# Authoring script: draws the program's icon and writes a multi-resolution .ico.
#
# It is run by hand when the artwork changes, and its output is committed. It is not part
# of the build: the build needs the .ico, not the ability to draw it.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools/make-icon.ps1
#
# The mark is three bars of decreasing length on a rounded square. It reads as memory being
# released without being a picture of anything, and it stays legible at 16 pixels, which is
# where a notification-area icon spends its life.

[CmdletBinding()]
param(
    [string] $OutputPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ([string]::IsNullOrWhiteSpace($OutputPath)) {
    # Resolved here rather than in the parameter default, because the automatic variable
    # that names the script's own folder is not yet set while defaults are evaluated.
    $OutputPath = Join-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) '..\src\NorlithCleaner.App\Assets\NorlithCleaner.ico'
}

Add-Type -AssemblyName System.Drawing

$sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256

# Windows draws the icon at these sizes; drawing each one separately keeps the edges clean
# instead of letting the shell scale a bitmap.
function New-IconBitmap {
    param([int] $Size)

    $bitmap = New-Object System.Drawing.Bitmap($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)

    try {
        $graphics.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $graphics.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
        $graphics.Clear([System.Drawing.Color]::Transparent)

        $edge = [Math]::Max(1.0, $Size * 0.055)
        $rect = New-Object System.Drawing.RectangleF($edge, $edge, ($Size - 2 * $edge), ($Size - 2 * $edge))
        $radius = $Size * 0.24

        $path = New-Object System.Drawing.Drawing2D.GraphicsPath
        try {
            $diameter = $radius * 2

            $path.AddArc($rect.X, $rect.Y, $diameter, $diameter, 180, 90)
            $path.AddArc(($rect.Right - $diameter), $rect.Y, $diameter, $diameter, 270, 90)
            $path.AddArc(($rect.Right - $diameter), ($rect.Bottom - $diameter), $diameter, $diameter, 0, 90)
            $path.AddArc($rect.X, ($rect.Bottom - $diameter), $diameter, $diameter, 90, 90)
            $path.CloseFigure()

            $start = [System.Drawing.Color]::FromArgb(255, 0x4C, 0x6B, 0xE8)
            $end = [System.Drawing.Color]::FromArgb(255, 0x7A, 0x45, 0xD8)

            $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
                $rect, $start, $end,
                [System.Drawing.Drawing2D.LinearGradientMode]::ForwardDiagonal)

            try {
                $graphics.FillPath($brush, $path)
            }
            finally {
                $brush.Dispose()
            }
        }
        finally {
            $path.Dispose()
        }

        # The bars: longest at the top, shortest at the bottom, evenly spaced.
        $barHeight = $Size * 0.115
        $gap = $Size * 0.105
        $totalHeight = 3 * $barHeight + 2 * $gap
        $top = ($Size - $totalHeight) / 2

        $widths = 0.54, 0.40, 0.26
        $alphas = 255, 200, 150
        $barRadius = $barHeight / 2

        for ($index = 0; $index -lt 3; $index++) {
            $width = $Size * $widths[$index]
            $x = ($Size - $width) / 2
            $y = $top + $index * ($barHeight + $gap)

            $bar = New-Object System.Drawing.RectangleF($x, $y, $width, $barHeight)
            $barPath = New-Object System.Drawing.Drawing2D.GraphicsPath
            try {
                $barDiameter = $barRadius * 2
                $barPath.AddArc($bar.X, $bar.Y, $barDiameter, $barDiameter, 180, 90)
                $barPath.AddArc(($bar.Right - $barDiameter), $bar.Y, $barDiameter, $barDiameter, 270, 90)
                $barPath.AddArc(($bar.Right - $barDiameter), ($bar.Bottom - $barDiameter), $barDiameter, $barDiameter, 0, 90)
                $barPath.AddArc($bar.X, ($bar.Bottom - $barDiameter), $barDiameter, $barDiameter, 90, 90)
                $barPath.CloseFigure()

                $barBrush = New-Object System.Drawing.SolidBrush(
                    [System.Drawing.Color]::FromArgb($alphas[$index], 255, 255, 255))

                try {
                    $graphics.FillPath($barBrush, $barPath)
                }
                finally {
                    $barBrush.Dispose()
                }
            }
            finally {
                $barPath.Dispose()
            }
        }

        return $bitmap
    }
    finally {
        $graphics.Dispose()
    }
}

function ConvertTo-IconBitmapBytes {
    param([System.Drawing.Bitmap] $Bitmap)

    $size = $Bitmap.Width
    $stream = New-Object System.IO.MemoryStream
    $writer = New-Object System.IO.BinaryWriter($stream)

    try {
        # BITMAPINFOHEADER, with the height doubled: the image rows, then the mask rows.
        $writer.Write([uint32] 40)
        $writer.Write([int32] $size)
        $writer.Write([int32] ($size * 2))
        $writer.Write([uint16] 1)
        $writer.Write([uint16] 32)
        $writer.Write([uint32] 0)          # BI_RGB
        $writer.Write([uint32] ($size * $size * 4))
        $writer.Write([int32] 0)
        $writer.Write([int32] 0)
        $writer.Write([uint32] 0)
        $writer.Write([uint32] 0)

        # Rows are written from the bottom up, and each pixel as blue, green, red, alpha.
        for ($y = $size - 1; $y -ge 0; $y--) {
            for ($x = 0; $x -lt $size; $x++) {
                $pixel = $Bitmap.GetPixel($x, $y)
                $writer.Write([byte] $pixel.B)
                $writer.Write([byte] $pixel.G)
                $writer.Write([byte] $pixel.R)
                $writer.Write([byte] $pixel.A)
            }
        }

        # The mask says which pixels are transparent, one bit each, rows padded to four
        # bytes. Every pixel here carries its own alpha, so the mask is all zero.
        $maskStride = [int]([Math]::Ceiling($size / 32.0) * 4)

        for ($y = 0; $y -lt $size; $y++) {
            for ($x = 0; $x -lt $maskStride; $x++) {
                $writer.Write([byte] 0)
            }
        }

        $writer.Flush()

        # The comma keeps the byte array from being unrolled into the pipeline one byte at
        # a time, which would hand the caller an object array instead of a byte array.
        return , $stream.ToArray()
    }
    finally {
        $writer.Dispose()
        $stream.Dispose()
    }
}


# An .ico is a directory of images. Small sizes are written as 32-bit bitmaps because every
# loader reads those, and the two largest as PNG because a 256-pixel bitmap would bloat the
# file. This split is what the tooling that generates Windows icons ships.
$images = @()

foreach ($size in $sizes) {
    $bitmap = New-IconBitmap -Size $size

    try {
        if ($size -ge 128) {
            $stream = New-Object System.IO.MemoryStream
            $bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
            $images += [pscustomobject]@{ Size = $size; Bytes = $stream.ToArray() }
            $stream.Dispose()
        }
        else {
            $images += [pscustomobject]@{ Size = $size; Bytes = (ConvertTo-IconBitmapBytes -Bitmap $bitmap) }
        }
    }
    finally {
        $bitmap.Dispose()
    }
}

$directory = Split-Path -Parent $OutputPath

if (-not (Test-Path -Path $directory)) {
    New-Item -ItemType Directory -Path $directory -Force | Out-Null
}

$file = [System.IO.File]::Create($OutputPath)
$writer = New-Object System.IO.BinaryWriter($file)

try {
    # ICONDIR
    $writer.Write([uint16] 0)              # reserved
    $writer.Write([uint16] 1)              # 1 = icon
    $writer.Write([uint16] $images.Count)

    $offset = 6 + 16 * $images.Count

    # ICONDIRENTRY, one per image
    foreach ($image in $images) {
        $dimension = if ($image.Size -ge 256) { 0 } else { $image.Size }

        $writer.Write([byte] $dimension)   # width
        $writer.Write([byte] $dimension)   # height
        $writer.Write([byte] 0)            # palette colours
        $writer.Write([byte] 0)            # reserved
        $writer.Write([uint16] 1)          # colour planes
        $writer.Write([uint16] 32)         # bits per pixel
        $writer.Write([uint32] $image.Bytes.Length)
        $writer.Write([uint32] $offset)

        $offset += $image.Bytes.Length
    }

    foreach ($image in $images) {
        $writer.Write($image.Bytes)
    }
}
finally {
    $writer.Dispose()
    $file.Dispose()
}

$written = Get-Item -Path $OutputPath
"{0}: {1} bytes, {2} images ({3})" -f $written.Name, $written.Length, $images.Count, ($sizes -join ', ')
