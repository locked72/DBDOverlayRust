param([switch]$Test, [switch]$Offline)

$ErrorActionPreference = "Stop"
Set-Location -LiteralPath $PSScriptRoot
$env:PATH = "$(Join-Path $PSScriptRoot '.cargo\bin');$(Join-Path $env:USERPROFILE '.cargo\bin');$env:PATH"

if ((rustc -vV) -match '^host: x86_64-pc-windows-gnu$') {
    $sysroot = rustc --print sysroot
    $env:PATH = "$(Join-Path $sysroot 'lib\rustlib\x86_64-pc-windows-gnu\bin\gcc-ld');$(Join-Path $sysroot 'lib\rustlib\x86_64-pc-windows-gnu\bin');$env:PATH"
}

$cargoFlags = @("--locked")
if ($Offline) { $cargoFlags += "--offline" }

if ($Test) {
    $prevAppData = $env:DBD_OVERLAY_TEST_APPDATA
    $testAppData = Join-Path ([IO.Path]::GetTempPath()) ("dbd-overlay-test-appdata-" + [guid]::NewGuid())
    New-Item -ItemType Directory -Force -Path $testAppData | Out-Null
    try {
        $env:DBD_OVERLAY_TEST_APPDATA = $testAppData
        & cargo test @cargoFlags
        $code = $LASTEXITCODE
    } finally {
        $env:DBD_OVERLAY_TEST_APPDATA = $prevAppData
        Remove-Item -LiteralPath $testAppData -Recurse -Force -ErrorAction SilentlyContinue
    }
    exit $code
}

& cargo build --release @cargoFlags
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$dest = Join-Path $PSScriptRoot "DBDOverlaySuite.exe"
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
$built = Join-Path $targetDir "release\DBDOverlaySuite.exe"
if (!(Test-Path -LiteralPath $dest) -or
    (Get-FileHash -LiteralPath $built).Hash -ne (Get-FileHash -LiteralPath $dest).Hash) {
    Copy-Item -LiteralPath $built -Destination $dest -Force
}
Write-Output "BUILD_SUCCESS: $dest"

$versionLine = Select-String -LiteralPath "Cargo.toml" -Pattern '^version = "([^"]+)"$' | Select-Object -First 1
if (!$versionLine) { throw "Could not read release version from Cargo.toml" }
$version = $versionLine.Matches[0].Groups[1].Value
$packageName = "DBDOverlaySuite-Portable"
$dist = Join-Path $PSScriptRoot "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$entryPrefix = "$packageName/"

# Write a new ZIP first so a packaging failure preserves the previous archive.
$zip = Join-Path $dist "$packageName.zip"
$tempZip = Join-Path $dist ("package-" + [guid]::NewGuid() + ".zip")
try {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    # Use the project manifest so files left in an older unpacked copy cannot enter the ZIP.
    $archive = [IO.Compression.ZipFile]::Open($tempZip, 'Create')
    try {
        $excludedAssets = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        @(
            # Already embedded in DBDOverlaySuite.exe via include_bytes!/include_str!
            'assets/ui/teammate-perks.png',
            'assets/data/teammate_perks.json',
            'assets/ui/hud/cursed_status_reference.png',
            'assets/ui/hud/ds_perk_icon.png',
            'assets/ui/hud/killer-hook-counter.png',
            'assets/ui/hud/killer-hook-counter-v103.png',
            'assets/fonts/Poppins-Regular.ttf',
            'assets/fonts/Poppins-Medium.ttf',
            'assets/fonts/google-sans/GoogleSans-Medium.ttf',
            'assets/fonts/google-sans/GoogleSans-SemiBold.ttf',
            'assets/fonts/google-sans/GoogleSans-Bold.ttf',
            # Offline generator metadata / unreferenced legacy assets (0 runtime references)
            'assets/data/wiki_manifest.json',
            'assets/data/wiki_active.json',
            'assets/data/item_info.json',
            'assets/data/event_catalog.json',
            'assets/data/additional_icons.json',
            'assets/data/killer_aliases.json',
            'assets/data/match_layout.json',
            'assets/ui/glass-preview.jpg',
            'assets/ui/hud/bloodpoints_anchor_v46.png',
            'assets/ui/hud/v58_digit_4.png',
            # Unused fonts (GoogleSans Medium/SemiBold/Bold are embedded in DBDOverlaySuite.exe; OFL.txt & Square.ttf are shipped)
            'assets/fonts/google-sans/GoogleSans-Regular.ttf',
            'assets/fonts/google-sans/GoogleSansCode-Regular.ttf',
            'assets/fonts/inter/Inter-Variable.ttf',
            'assets/fonts/inter/OFL.txt'
        ) | ForEach-Object { [void]$excludedAssets.Add($_) }
        $files = @(Get-Item -LiteralPath $dest,"README.md","run-admin.bat") + @(
            Get-ChildItem -LiteralPath "assets" -Recurse -File |
                Where-Object {
                    $rel = $_.FullName.Substring($PSScriptRoot.Length + 1).Replace('\', '/')
                    $_.FullName -notmatch '\\assets\\liquid-glass\\' -and
                    $_.Name -notin @('Thumbs.db', 'desktop.ini', '.DS_Store') -and
                    !$excludedAssets.Contains($rel)
                }
        )
        # Map source paths, not just filenames: two characters can share a wiki filename.
        $iconPaths = @{}
        $shortPaths = @{}
        $sha = [Security.Cryptography.SHA256]::Create()
        try {
            foreach ($file in $files) {
                $relative = $file.FullName.Substring($PSScriptRoot.Length + 1).Replace('\', '/')
                if ($relative -notmatch '^assets/.+/wiki_normalized/[^/]+\.png$') { continue }
                $bytes = $sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($relative))
                $key = [BitConverter]::ToString($bytes, 0, 12).Replace('-', '').ToLowerInvariant()
                $short = "assets/wiki/$key.png"
                if ($shortPaths.ContainsKey($short) -or (Test-Path -LiteralPath (Join-Path $PSScriptRoot $short))) {
                    throw "Portable icon path collision: $short"
                }
                $iconPaths[$relative] = $short
                $shortPaths[$short] = $true
            }
        } finally { $sha.Dispose() }
        foreach ($file in $files) {
            $relative = $file.FullName.Substring($PSScriptRoot.Length + 1).Replace('\', '/')
            $packed = if ($iconPaths.ContainsKey($relative)) { $iconPaths[$relative] } else { $relative }
            $entryName = "$entryPrefix$packed"
            if ($entryName.Length -gt 100) { throw "Portable path exceeds the extraction budget: $entryName" }
            if ($relative -like 'assets/data/*.json') {
                $json = [IO.File]::ReadAllText($file.FullName)
                if ($json.Contains('/wiki_normalized/')) {
                    $json = [regex]::Replace($json, '"(assets/[^"]+/wiki_normalized/[^"/]+\.png)"', {
                        param($match)
                        $original = $match.Groups[1].Value
                        if ($iconPaths.ContainsKey($original)) { return '"' + $iconPaths[$original] + '"' }
                        return $match.Value
                    })
                    $stream = $archive.CreateEntry($entryName).Open()
                    try {
                        $data = [Text.Encoding]::UTF8.GetBytes($json)
                        $stream.Write($data, 0, $data.Length)
                    } finally { $stream.Dispose() }
                    continue
                }
            }
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $file.FullName, $entryName)
        }
        $marker = $archive.CreateEntry("${entryPrefix}portable-version.txt")
        $stream = $marker.Open()
        try {
            $versionBytes = [Text.Encoding]::UTF8.GetBytes($version)
            $stream.Write($versionBytes, 0, $versionBytes.Length)
        } finally { $stream.Dispose() }
    } finally { $archive.Dispose() }
    $archive = [IO.Compression.ZipFile]::OpenRead($tempZip)
    try {
        $entry = $archive.GetEntry("${entryPrefix}DBDOverlaySuite.exe")
        if (!$entry) { throw "Portable executable missing in ZIP" }
        $stream = $entry.Open()
        try { $packedHash = (Get-FileHash -Algorithm SHA256 -InputStream $stream).Hash }
        finally { $stream.Dispose() }
    } finally { $archive.Dispose() }
    if ($packedHash -ne (Get-FileHash -LiteralPath $dest).Hash) { throw "Portable executable hash mismatch" }
    if ((Get-Item -LiteralPath $tempZip).Length -gt 128MB) {
        throw "The auto-updater accepts a Portable archive of up to 128 MiB."
    }
    if ([IO.File]::Exists($zip)) {
        [IO.File]::Replace($tempZip, $zip, [NullString]::Value)
    } else {
        Move-Item -LiteralPath $tempZip -Destination $zip
    }
    Write-Output "PORTABLE_SUCCESS: $zip (GitHub tag: v$version)"
    Write-Output "PORTABLE_SHA256: $((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash)"
} finally {
    if (Test-Path -LiteralPath $tempZip) { Remove-Item -LiteralPath $tempZip }
}
exit 0
