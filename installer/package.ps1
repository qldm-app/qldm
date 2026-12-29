# Creates the packages in target\package:
#   QLDM-<version>-setup.exe       installer
#   QLDM-<version>-portable.zip    portable archive
#   SHA256SUMS.txt
# Requires Node.js and NSIS 3 (in the PATH, the default folder, or given with -Makensis).
param([string]$Makensis, [switch]$NoBuild)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot
Push-Location $root
try {
    if (-not $Makensis) {
        $Makensis = @((Get-Command makensis -ErrorAction SilentlyContinue).Source, "${env:ProgramFiles(x86)}\NSIS\makensis.exe") |
            Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
        if (-not $Makensis) { throw "NSIS 3 not found: https://nsis.sourceforge.io" }
    }
    if (-not $NoBuild) {
        cargo build --release --locked
        if ($LASTEXITCODE) { throw "build failed" }
    }
    node tools\licenses.mjs
    if ($LASTEXITCODE) { throw "creating the license files failed" }

    $version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
    $out = "$root\target\package"
    $files = "$out\files"
    if (Test-Path $out) { Remove-Item -Recurse -Force $out }
    New-Item -ItemType Directory $files | Out-Null
    foreach ($p in "qldm-window", "qldm-desktop", "qldmd", "qldm-host", "qldm") { Copy-Item "target\release\$p.exe" $files }
    Copy-Item target\licenses.txt, target\licenses-rust.html, THIRD-PARTY-NOTICES.md $files
    Copy-Item -Recurse extension "$files\extension"
    Copy-Item target\licenses-extension.txt "$files\extension\LICENSE.txt"
    node tools\components.mjs fetch "$files\video"
    if ($LASTEXITCODE) { throw "downloading yt-dlp and QuickJS failed" }

    # TODO: sign the programs here, the installer after makensis, and the uninstaller with !uninstfinalize in qldm.nsi.

    & $Makensis /V2 /WX "/DVERSION=$version" "/DFROM=$files" "/DTO=$out\QLDM-$version-setup.exe" installer\qldm.nsi
    if ($LASTEXITCODE) { throw "makensis failed" }
    # Compress-Archive creates incompatible paths
    & "$env:SystemRoot\System32\tar.exe" -a -c -f "$out\QLDM-$version-portable.zip" -C $files (Get-ChildItem $files -Name)
    if ($LASTEXITCODE) { throw "creating the archive failed" }
    $made = Get-ChildItem $out -File
    # sha256sum requires LF line endings
    $sums = $made | ForEach-Object { "$((Get-FileHash $_.FullName).Hash.ToLower())  $($_.Name)`n" }
    Set-Content "$out\SHA256SUMS.txt" (-join $sums) -NoNewline -Encoding ascii
    $made | ForEach-Object { "{0}: {1:n1} MB" -f $_.Name, ($_.Length / 1MB) }
    "installed: {0:n1} MB" -f ((Get-ChildItem $files -Recurse -File | Measure-Object Length -Sum).Sum / 1MB)
} finally {
    Pop-Location
}
