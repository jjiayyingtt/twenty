# Renders twenty's icon and installer artwork from art.html with headless Edge,
# and converts the installer pieces to the 24-bit BMPs NSIS and WiX need.
# Then, from the project root, `pnpm tauri icon src-tauri/branding/icon.png`
# makes every icon size from the 1024 px icon.
#
#   powershell -File src-tauri/branding/render.ps1
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$edge = @(
  "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe",
  "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $edge) { throw "Microsoft Edge not found" }

# A throwaway profile, so this never touches the user's own Edge.
$profile = Join-Path $env:TEMP "twenty-branding-edge"
$art = ([Uri](Join-Path $here "art.html")).AbsoluteUri

$pieces = @(
  @{ v = "icon";    w = 1024; h = 1024; bmp = $false },
  @{ v = "sidebar"; w = 164;  h = 314;  bmp = $true },
  @{ v = "header";  w = 150;  h = 57;   bmp = $true },
  @{ v = "banner";  w = 493;  h = 58;   bmp = $true },
  @{ v = "dialog";  w = 493;  h = 312;  bmp = $true }
)

Add-Type -AssemblyName System.Drawing
foreach ($p in $pieces) {
  $png = Join-Path $here "$($p.v).png"
  Remove-Item $png -ErrorAction SilentlyContinue
  # Edge logs harmless noise to stderr; that isn't a failure.
  $ErrorActionPreference = "Continue"
  # Headless Edge won't go narrower than ~500 px: shoot at least 520 wide, the
  # piece drawn in the top-left corner, and crop. --virtual-time-budget lets
  # fonts, images and layout settle before the shot.
  $winW = [Math]::Max($p.w, 520)
  $winH = [Math]::Max($p.h, 120)
  & $edge --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=1 `
    --virtual-time-budget=2000 --allow-file-access-from-files `
    --default-background-color=00000000 --user-data-dir="$profile" `
    --window-size="$winW,$winH" --screenshot="$png" "$art`?v=$($p.v)&w=$($p.w)&h=$($p.h)" 2>&1 | Out-Null
  $ErrorActionPreference = "Stop"
  # Edge returns before the file is closed; wait for it.
  for ($i = 0; $i -lt 50 -and -not (Test-Path $png); $i++) { Start-Sleep -Milliseconds 100 }
  # Crop to the piece; BMPs are 24-bit (no alpha) on white, PNGs keep alpha.
  $src = [Drawing.Image]::FromFile($png)
  $format = if ($p.bmp) { [Drawing.Imaging.PixelFormat]::Format24bppRgb } else { [Drawing.Imaging.PixelFormat]::Format32bppArgb }
  $out = New-Object Drawing.Bitmap $p.w, $p.h, $format
  $g = [Drawing.Graphics]::FromImage($out)
  if ($p.bmp) { $g.Clear([Drawing.Color]::White) }
  $rect = New-Object Drawing.Rectangle 0, 0, $p.w, $p.h
  $g.DrawImage($src, $rect, $rect, [Drawing.GraphicsUnit]::Pixel)
  $g.Dispose(); $src.Dispose()
  Remove-Item $png
  if ($p.bmp) {
    $out.Save((Join-Path $here "$($p.v).bmp"), [Drawing.Imaging.ImageFormat]::Bmp)
  } else {
    $out.Save($png, [Drawing.Imaging.ImageFormat]::Png)
  }
  $out.Dispose()
  "rendered $($p.v)"
}
