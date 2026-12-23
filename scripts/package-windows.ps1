#requires -Version 7.2
[CmdletBinding()]
param([switch] $UseBuiltBinaries)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
Push-Location -LiteralPath $root
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
try {
    $hostTriple = (rustc -vV | Select-String '^host: ').Line.Substring(6)
    if ($hostTriple -ne 'x86_64-pc-windows-msvc') { throw 'Expected x86_64-pc-windows-msvc' }
    if (!$UseBuiltBinaries) {
        $flags = @("--remap-path-prefix=$root=zero-model","--remap-path-prefix=$env:USERPROFILE=home")
        if ($env:CARGO_HOME) { $flags += "--remap-path-prefix=$env:CARGO_HOME=cargo" }
        if ($oldFlags) { $flags += $oldFlags }
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
        cargo build --locked --offline --release --bins -j 1
        if ($LASTEXITCODE) { throw 'Windows build failed' }
    }
    $raw = cargo metadata --locked --offline --format-version 1 --filter-platform $hostTriple
    if ($LASTEXITCODE) { throw 'Cargo metadata unavailable' }
    $meta = $raw | ConvertFrom-Json -AsHashtable
    $package = $meta.packages | Where-Object name -EQ 'zero-model'
    $version = $package.version
    if ($version -notmatch '^[a-zA-Z0-9.+-]+$') { throw 'Invalid package version' }
    $name = "Zero-Model-$version-windows-x64"
    if ($UseBuiltBinaries) { $name += '-local' }
    $output = Join-Path $root 'target/distribution'
    $stage = Join-Path $output ([guid]::NewGuid().ToString('N'))
    $licenses = Join-Path $stage 'licenses'
    New-Item -ItemType Directory -Path $licenses -Force | Out-Null
    foreach ($file in @('zero-model.exe','zero-cli.exe')) {
        $src = Join-Path $meta.target_directory "release/$file"
        if (!(Test-Path -LiteralPath $src -PathType Leaf)) { throw "Missing $file" }
        Copy-Item -LiteralPath $src -Destination $stage
    }
    Copy-Item -LiteralPath 'docs/WINDOWS_RU.md' -Destination (Join-Path $stage 'README.md')
    Copy-Item -LiteralPath 'docs/FREEFALL-LICENSE.txt' -Destination $licenses
    $index = foreach ($crate in ($meta.packages | Where-Object source | Sort-Object name, version)) {
        $dir = Split-Path -Parent $crate.manifest_path
        $key = "$($crate.name)-$($crate.version)"
        $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(LICENSE|LICENCE|COPYING|NOTICE|COPYRIGHT|UNLICENSE)')
        if ($crate.name -eq 'epaint_default_fonts') {
            $files += @(Get-ChildItem -LiteralPath $dir -File -Recurse -Filter '*.txt')
        }
        if (!$files.Count -or $crate.name -eq 'epaint_default_fonts') {
            if ($crate.license -match 'Apache-2.0') {
                $base = $meta.packages | Where-Object name -EQ 'anyhow'
                $files += Get-Item -LiteralPath (Join-Path (Split-Path -Parent $base.manifest_path) 'LICENSE-APACHE')
            } elseif ($crate.license -eq 'BSL-1.0') {
                $base = $meta.packages | Where-Object name -EQ 'ryu'
                $files += Get-Item -LiteralPath (Join-Path (Split-Path -Parent $base.manifest_path) 'LICENSE-BOOST')
            } else { throw "Check third-party notices for $key" }
        }
        foreach ($file in $files) {
            Copy-Item -LiteralPath $file.FullName -Destination (Join-Path $licenses "$key-$($file.Name)")
        }
        "$key | $($crate.license) | $($crate.repository)"
    }
    Set-Content -LiteralPath (Join-Path $licenses 'THIRD-PARTY.txt') -Value $index -Encoding utf8
    $zip = Join-Path $output "$name.zip"
    if (Test-Path -LiteralPath $zip) { $zip = Join-Path $output "$name-$([guid]::NewGuid().ToString('N').Substring(0,8)).zip" }
    [System.IO.Compression.ZipFile]::CreateFromDirectory($stage,$zip)
    $archive = [System.IO.Compression.ZipFile]::OpenRead($zip)
    try {
        $entries = @($archive.Entries | ForEach-Object { $_.FullName.Replace('\','/') })
        foreach ($required in @('zero-model.exe','zero-cli.exe','README.md','licenses/THIRD-PARTY.txt','licenses/FREEFALL-LICENSE.txt')) {
            if ($entries -notcontains $required) { throw "Missing ZIP entry $required" }
        }
        if ($entries | Where-Object { $_ -notmatch '^(zero-(model|cli)\.exe|README\.md|licenses/[^/]+)$' }) { throw 'Unexpected files in ZIP' }
    } finally { $archive.Dispose() }
    $sha = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content -LiteralPath "$zip.sha256" -Value "$sha  $(Split-Path -Leaf $zip)" -Encoding ascii
    Write-Output "$zip | SHA-256 $sha | $($entries.Count) files"
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    Pop-Location
}
