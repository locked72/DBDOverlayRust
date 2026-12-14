$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem

$destination = [IO.Path]::GetFullPath($env:DBD_UPDATE_INCOMING)
$prefix = $destination.TrimEnd('\') + '\'
$package = 'DBDOverlaySuite-Portable/'
$topFiles = @('DBDOverlaySuite.exe', 'README.md', 'run-admin.bat', 'portable-version.txt')
$budget = 480MB
$entries = 0
$zip = [IO.Compression.ZipFile]::OpenRead($env:DBD_UPDATE_ARCHIVE)
try {
    foreach ($entry in $zip.Entries) {
        $entries++
        if ($entries -gt 20000) { throw 'Too many ZIP entries' }
        $name = $entry.FullName
        if (!$name.StartsWith($package, [StringComparison]::Ordinal)) { throw 'Unexpected ZIP root' }
        $relative = $name.Substring($package.Length)
        if (!$relative) { continue }
        $isDir = $relative.EndsWith('/')
        $parts = $relative.TrimEnd('/').Split('/')
        if ($parts[0] -cne 'assets' -and ($parts.Count -ne 1 -or $isDir -or $parts[0] -cnotin $topFiles)) {
            throw 'Unexpected entry in Portable archive'
        }
        if (($entry.ExternalAttributes -band 0x400) -or (($entry.ExternalAttributes -shr 16) -band 0xF000) -eq 0xA000) {
            throw 'Links are forbidden in the Portable archive'
        }
        foreach ($part in $parts) {
            if (!$part -or $part -match '[<>:"\\|?*\x00-\x1F]|[ .]$|^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\.|$)') {
                throw 'Unsafe ZIP path'
            }
        }
        $target = [IO.Path]::GetFullPath([IO.Path]::Combine($destination, ($parts -join '\')))
        if (!$target.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) { throw 'ZIP entry escapes staging' }
        # .NET Framework needs extended paths for deeply nested portable assets.
        if (!$target.StartsWith('\\?\')) {
            if ($target.StartsWith('\\')) {
                $target = '\\?\UNC\' + $target.Substring(2)
            } else {
                $target = '\\?\' + $target
            }
        }
        if ($isDir) {
            [void][IO.Directory]::CreateDirectory($target)
            continue
        }
        $budget -= $entry.Length
        if ($entry.Length -lt 0 -or $budget -lt 0) { throw 'Unpacked ZIP exceeds its size limit' }
        [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $false)
    }
} finally { $zip.Dispose() }

