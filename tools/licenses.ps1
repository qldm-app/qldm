# Creates the license files for the packages from the license files of all linked crates.
# Fails if a license text is missing.
param([string]$Out = "target\licenses")

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot
Push-Location $root
try {
    $used = cargo tree --workspace --locked -e normal --target x86_64-pc-windows-msvc --prefix none -f "{p}"
    if ($LASTEXITCODE) { throw "cargo tree failed" }
    $used = $used | Where-Object { $_ } | ForEach-Object { $p = $_ -split " "; "$($p[0]) $($p[1].TrimStart('v'))" } | Sort-Object -Unique
    $metadata = cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc
    if ($LASTEXITCODE) { throw "cargo metadata failed" }
    $packages = ($metadata | ConvertFrom-Json).packages | Where-Object { ($_.source -or $_.name -eq "librqbit-dualstack-sockets") -and $used -contains "$($_.name) $($_.version)" }

    # group crates with identical texts
    $texts = [ordered]@{}
    $read = { param($file) [IO.File]::ReadAllText($file).Replace("`r`n", "`n").Trim() }
    $add = {
        param($who, $text)
        if (-not $texts.Contains($text)) { $texts[$text] = @() }
        $texts[$text] += $who
    }
    $notices = & $read "$root\THIRD-PARTY-NOTICES.md"
    # extract a license text from THIRD-PARTY-NOTICES.md
    $noted = {
        param($after)
        $found = [regex]::Match($notices, "(?s)$([regex]::Escape($after))((?!\n## ).)*?``````\n(.+?)\n``````").Groups[2].Value
        if ($found -notmatch "(?s)Copyright.*Permission is hereby granted") { throw "THIRD-PARTY-NOTICES.md has no license text after '$after'" }
        $found
    }
    $own = & $read "$root\LICENSE"
    $hyperdownload = & $noted "## HyperDownload"
    & $add "QLDM" $own
    & $add "HyperDownload (download engine)" $hyperdownload
    & $add "Archivo (typeface for titles)" (& $read "$root\crates\window\assets\Archivo-OFL.txt")
    & $add "QuickJS" (& $noted "[QuickJS-ng]")
    # yt-dlp includes its own license texts
    # crates published without a license text
    $missing = @{}
    @{
        "accesskit" = "accesskit", "accesskit_consumer", "accesskit_windows"
        "assert_cfg" = , "assert_cfg"
        "governor" = , "governor"
        "lyon" = "lyon_geom", "lyon_path"
        "profiling" = "profiling", "profiling-procmacros"
        "rqbit" = "librqbit", "librqbit-bencode", "librqbit-buffers", "librqbit-clone-to-owned", "librqbit-core", "librqbit-dht",
            "librqbit-lsd", "librqbit-peer-protocol", "librqbit-sha1-wrapper", "librqbit-tracker-comms", "librqbit-upnp"
        "rust-i18n" = "rust-i18n-macro", "rust-i18n-support"
        "seahash" = , "seahash"
        "taffy" = , "taffy"
        "Apache-2.0" = "mac", "svg_fmt"
    }.GetEnumerator() | ForEach-Object { foreach ($c in $_.Value) { $missing[$c] = "$root\tools\licenses\$($_.Key).txt" } }
    foreach ($p in $packages | Sort-Object name, version) {
        $files = Get-ChildItem (Split-Path $p.manifest_path) -File |
            Where-Object { $_.Name -match '^(licen[cs]e|copying|copyright|notice|unlicense)' }
        if (-not $files -and $missing[$p.name]) { $files = Get-Item $missing[$p.name] }
        if (-not $files) { throw "$($p.name) $($p.version) has no license file" }
        foreach ($f in $files) { & $add "$($p.name) $($p.version) ($($p.license))" (& $read $f.FullName) }
    }

    $line = "=" * 80
    $parts = foreach ($t in $texts.Keys) { "$line`n$(($texts[$t] | Select-Object -Unique) -join "`n")`n$line`n`n$t`n" }
    New-Item -ItemType Directory -Force (Split-Path ([IO.Path]::GetFullPath("$root\$Out"))) | Out-Null
    [IO.File]::WriteAllText("$root\$Out.txt", ($parts -join "`n"))
    # the extension is also distributed separately
    $origin = "Parts of this extension are derived from HyperDownload (https://github.com/gelenmedya/hyperdownload):"
    [IO.File]::WriteAllText("$root\$Out-extension.txt", "$own`n`n`n$origin`n`n$hyperdownload`n")
    # Rust standard library
    Copy-Item "$(rustc --print sysroot)\share\doc\rust\COPYRIGHT-library.html" "$root\$Out-rust.html"
    "$Out.txt: $($packages.Count) crates, $($texts.Count) different texts"
} finally {
    Pop-Location
}
