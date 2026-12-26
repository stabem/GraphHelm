# Installs the published GraphHelm program for this user, after checking its SHA-256.
#
#   irm https://raw.githubusercontent.com/stabem/GraphHelm/main/install/get.ps1 | iex
#
# Parameters or variables: -Version / GRAPHHELM_VERSION (a release tag; default: the latest
# release), -BaseUrl / GRAPHHELM_BASE_URL, -InstallDir / GRAPHHELM_INSTALL_DIR, -NoModifyPath /
# GRAPHHELM_NO_MODIFY_PATH=1. GRAPHHELM_DOWNLOAD_TIMEOUT is in seconds. GRAPHHELM_PATH_KEY names
# another registry key under HKCU for the user Path (the tests use it).
# Everything is inside one function called on the last line, so a cut download runs nothing.
# It never uses `exit`, which would close the window that ran `iex`.
function Install-GraphHelm {
    [CmdletBinding()]
    param(
        [string]$Version = $env:GRAPHHELM_VERSION,
        [string]$BaseUrl = $env:GRAPHHELM_BASE_URL,
        [string]$InstallDir = $env:GRAPHHELM_INSTALL_DIR,
        [switch]$NoModifyPath
    )
    $ErrorActionPreference = 'Stop'
    $failed = 'GraphHelm was not installed:'
    $sourceBuild = 'build from source: https://github.com/stabem/GraphHelm/blob/main/docs/install/GETTING_STARTED.md'
    $supported = "a ready program exists for Windows x86_64 and Ubuntu 24.04-compatible Linux x86_64; elsewhere, $sourceBuild"

    # https, or plain http to this machine only. A redirect may only lead to https.
    function Get-ReleaseFile([string]$Url, [string]$To, [int]$Seconds) {
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $address = [Uri]$Url
        for ($hop = 0; $hop -le 5; $hop++) {
            $local = $hop -eq 0 -and $address.Scheme -eq 'http' -and -not $address.UserInfo -and
                @('127.0.0.1', 'localhost') -contains $address.Host
            if ($address.Scheme -ne 'https' -and -not $local) { throw "$failed the download address must use https." }
            $request = [Net.WebRequest]::Create($address)
            $request.AllowAutoRedirect = $false
            $request.Timeout = $Seconds * 1000
            $request.ReadWriteTimeout = $Seconds * 1000
            $request.UserAgent = 'graphhelm-installer'
            $response = $null
            try {
                try { $response = $request.GetResponse() }
                catch { $response = $_.Exception.InnerException.Response }
                $status = if ($response) { [int]$response.StatusCode } else { 0 }
                if ($status -ge 300 -and $status -lt 400) {
                    $address = New-Object Uri($address, [string]$response.Headers['Location'])
                    continue
                }
                if ($status -ne 200) { break }
                $source = $response.GetResponseStream()
                $target = [IO.File]::Create($To)
                try {
                    $buffer = New-Object byte[] 65536
                    while (($read = $source.Read($buffer, 0, $buffer.Length)) -gt 0) {
                        if ($clock.Elapsed.TotalSeconds -gt $Seconds) { throw 'deadline' }
                        $target.Write($buffer, 0, $read)
                    }
                    return
                }
                finally { $target.Close(); $source.Close() }
            }
            catch {
                if ("$_".StartsWith($failed)) { throw }
                break
            }
            finally { if ($response) { $response.Close() } }
        }
        throw "$failed could not download $Url (no network, or no such release is published); you can $sourceBuild"
    }

    function Test-Program([string]$Exe) {
        $start = New-Object Diagnostics.ProcessStartInfo($Exe, '--version')
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.RedirectStandardOutput = $true
        $start.RedirectStandardError = $true
        try { $process = [Diagnostics.Process]::Start($start) } catch { return $null }
        if (-not $process.WaitForExit(30000)) { $process.Kill(); return $null }
        if ($process.ExitCode -ne 0) { return $null }
        return 'ran ' + $process.StandardOutput.ReadToEnd().Trim()
    }

    $architecture = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    if ($env:OS -ne 'Windows_NT' -or $architecture -ne 'AMD64') { throw "$failed nothing was changed: $supported" }

    if (-not $InstallDir) { $InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\GraphHelm' }
    if ($InstallDir -notmatch '^([A-Za-z]:\\|\\\\)[^;]+$') { throw "$failed the install folder must be a full path without ';'." }
    $InstallDir = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
    if ((Test-Path -LiteralPath $InstallDir) -and
        -not (Test-Path -LiteralPath (Join-Path $InstallDir '.graphhelm-install')) -and
        (Get-ChildItem -LiteralPath $InstallDir -Force | Select-Object -First 1)) {
        throw "$failed $InstallDir holds files this installer did not put there."
    }
    if (-not $Version) { $Version = 'latest' }
    if ($Version -notmatch '^[A-Za-z0-9._-]+$') { throw "$failed the version is not a release tag." }
    $release = if ($Version -eq 'latest') { 'latest/download' }
        elseif ($Version.StartsWith('v')) { "download/$Version" } else { "download/v$Version" }
    if (-not $BaseUrl) { $BaseUrl = 'https://github.com/stabem/GraphHelm/releases' }
    $seconds = if ($env:GRAPHHELM_DOWNLOAD_TIMEOUT) { [int]$env:GRAPHHELM_DOWNLOAD_TIMEOUT } else { 600 }
    $protocols = [Net.ServicePointManager]::SecurityProtocol
    if ([int]$protocols -ne 0) { [Net.ServicePointManager]::SecurityProtocol = $protocols -bor [Net.SecurityProtocolType]::Tls12 }

    $stem = 'graphhelm-windows-x86_64'
    $name = "$stem.zip"
    $parent = Split-Path -Parent $InstallDir
    [void][IO.Directory]::CreateDirectory($parent)
    # An interrupted run leaves its work folder behind. Its `old` may be the only copy of an
    # install, so it stays while there is none.
    foreach ($left in Get-ChildItem -LiteralPath $parent -Directory -Force) {
        if ($left.Name -cnotmatch '^\.gh-get-[0-9a-f]{8}$' -or ($left.Attributes -band [IO.FileAttributes]::ReparsePoint)) { continue }
        if ((Test-Path -LiteralPath (Join-Path $left.FullName 'old')) -and -not (Test-Path -LiteralPath $InstallDir)) { continue }
        try { [IO.Directory]::Delete($left.FullName, $true) }
        catch { Write-Host "Temporary files were left in $($left.FullName)." }
    }
    # A short name: the new files are unpacked here, and Windows paths have a length limit.
    $work = Join-Path $parent ('.gh-get-' + [Guid]::NewGuid().ToString('N').Substring(0, 8))
    [void][IO.Directory]::CreateDirectory($work)
    $old = Join-Path $work 'old'
    $new = Join-Path $work 'new'
    try {
        $archive = Join-Path $work $name
        $base = "$($BaseUrl.TrimEnd('/'))/$release"
        Get-ReleaseFile "$base/$name" $archive $seconds
        Get-ReleaseFile "$base/SHA256SUMS.txt" (Join-Path $work 'sums') $seconds
        $hashes = @(foreach ($line in [IO.File]::ReadAllLines((Join-Path $work 'sums'))) {
            $hash, $file = $line.Trim() -split '\s+', 2
            if ($file -and $file.TrimStart('*') -ceq $name) { $hash }
        })
        if ($hashes.Count -ne 1) { throw "$failed SHA256SUMS.txt does not have exactly one hash for $name." }
        $sha = [Security.Cryptography.SHA256]::Create()
        $stream = [IO.File]::OpenRead($archive)
        try { $actual = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '') }
        finally { $stream.Close(); $sha.Dispose() }
        if ($actual -ne $hashes[0]) { throw "$failed the SHA-256 of $name does not match SHA256SUMS.txt." }

        Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
        $zip = [IO.Compression.ZipFile]::OpenRead($archive)
        try {
            # Every name is checked before the first file is written.
            foreach ($entry in $zip.Entries) {
                $path = $entry.FullName.Replace('\', '/')
                $climbs = @($path.Split('/') | Where-Object { $_ -and -not $_.Trim(' ', '.') })
                if (-not $path.StartsWith("$stem/", [StringComparison]::Ordinal) -or $path.Contains(':') -or $climbs) {
                    throw "$failed $name holds a path outside its own folder."
                }
            }
            foreach ($entry in $zip.Entries) {
                $path = $entry.FullName.Replace('\', '/').Substring($stem.Length + 1)
                if (-not $path -or $path.EndsWith('/')) { continue }
                $to = Join-Path $new $path.Replace('/', '\')
                [void][IO.Directory]::CreateDirectory((Split-Path -Parent $to))
                [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $to)
            }
        }
        finally { $zip.Dispose() }

        $installed = Test-Program (Join-Path $new 'graphhelm.exe')
        if (-not $installed) { throw "$failed the downloaded program does not run on this system; $supported" }
        [IO.File]::WriteAllText((Join-Path $new '.graphhelm-install'), '')

        if (Test-Path -LiteralPath $InstallDir) {
            # Windows does move a folder whose program is running, so the move cannot tell: a
            # running program is one that cannot be opened for writing. Nothing has changed yet.
            $inUse = "$failed the installed GraphHelm is running or in use; stop it (agent sessions too) and run this command again."
            $program = Join-Path $InstallDir 'graphhelm.exe'
            if ([IO.File]::Exists($program)) {
                try { [IO.File]::Open($program, 'Open', 'ReadWrite', 'ReadWrite, Delete').Close() }
                catch { throw $inUse }
            }
            # Any other open file in the folder makes the move itself fail.
            try { [IO.Directory]::Move($InstallDir, $old) }
            catch { throw $inUse }
        }
        # A virus scanner can hold a file it has just seen, so the move gets a few tries.
        for ($try = 1; ; $try++) {
            try { [IO.Directory]::Move($new, $InstallDir); break }
            catch {
                if ($try -ge 10) { throw "$failed the new files could not be moved into $InstallDir." }
                Start-Sleep -Milliseconds 500
            }
        }
    }
    finally {
        if ((Test-Path -LiteralPath $old) -and -not (Test-Path -LiteralPath $InstallDir)) {
            try { [IO.Directory]::Move($old, $InstallDir) }
            catch { Write-Host "Your previous install is in $old." }
        }
        if (-not ((Test-Path -LiteralPath $old) -and -not (Test-Path -LiteralPath $InstallDir))) {
            try { [IO.Directory]::Delete($work, $true) } catch { Write-Host "Temporary files were left in $work." }
        }
    }

    Write-Host "Installed in $InstallDir"
    Write-Host $installed.Substring(4)
    $keyName = if ($env:GRAPHHELM_PATH_KEY) { $env:GRAPHHELM_PATH_KEY } else { 'Environment' }
    if ($NoModifyPath -or $env:GRAPHHELM_NO_MODIFY_PATH -eq '1') {
        Write-Host "PATH was not changed. Add this folder to your Path: $InstallDir"
        return
    }
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($keyName)
    try {
        # Read and written unexpanded, with the same value kind, so no existing entry changes.
        $current = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        $kind = if ($key.GetValueNames() -contains 'Path') { $key.GetValueKind('Path') } else { 'ExpandString' }
        $listed = @($current -split ';' | Where-Object {
            [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\') -eq $InstallDir })
        if (-not $listed) {
            $current = if ($current) { $current.TrimEnd(';') + ';' + $InstallDir } else { $InstallDir }
            $key.SetValue('Path', $current, $kind)
            # Deleting a variable that does not exist changes nothing and tells Windows to reload
            # the environment, so a new terminal sees the new Path.
            if ($keyName -eq 'Environment') {
                [Environment]::SetEnvironmentVariable('GRAPHHELM_PATH_REFRESH', $null, 'User')
            }
        }
    }
    finally { $key.Close() }
    if (@($env:Path -split ';') -notcontains $InstallDir) { $env:Path = "$env:Path;$InstallDir" }

    # A new terminal searches the machine Path first, then the user Path.
    $search = "$([Environment]::GetEnvironmentVariable('Path', 'Machine'));$([Environment]::ExpandEnvironmentVariables($current))"
    foreach ($folder in $search -split ';' | Where-Object { $_ }) {
        $folder = $folder.TrimEnd('\')
        if ($folder -eq $InstallDir) { break }
        if ([IO.File]::Exists("$folder\graphhelm.exe")) {
            Write-Host "Another graphhelm comes earlier on PATH and is the one that runs: $folder\graphhelm.exe"
            return
        }
    }
    Write-Host 'Open a new terminal to use graphhelm.'
}

Install-GraphHelm @args
