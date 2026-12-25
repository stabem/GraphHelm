# Register (or, with -Remove, delete) the hidden task that marks pull request heads with pr_mark.py.
[CmdletBinding(SupportsShouldProcess)]
param(
    [string]$Repo = (Get-Location).Path,
    [string]$Root = 'D:\gh',
    [string]$Pythonw,
    [ValidateRange(1, 60)][int]$Minutes = 5,
    [switch]$Remove
)
$ErrorActionPreference = 'Stop'
$taskName = 'GraphHelm pull request status'

if ($Remove) {
    if ((Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue) -and
        $PSCmdlet.ShouldProcess($taskName, 'Unregister')) {
        Unregister-ScheduledTask -TaskName $taskName -Confirm:$false
        foreach ($name in 'main', 'tree') {  # pr_mark.py locks its pass tree too (#3158)
            $tree = Join-Path ([IO.Path]::GetFullPath($Root)) "pr-mark\$name"
            if (Test-Path -LiteralPath $tree) { & git -C $tree worktree unlock $tree }
        }
    }
    return
}

if (-not $Pythonw) { $Pythonw = (Get-Command pythonw.exe -ErrorAction Stop).Source }
$pythonPath = (Resolve-Path -LiteralPath $Pythonw).Path
if ((Split-Path $pythonPath -Leaf) -ne 'pythonw.exe') { throw 'Use pythonw.exe so the scheduled pass opens no console.' }

# The primary checkout only lends its Git directory; its files are never run or changed.
$common = & git -C $Repo rev-parse --path-format=absolute --git-common-dir
if ($LASTEXITCODE -ne 0) { throw "Cannot find the primary checkout for $Repo" }
$primary = Split-Path ([IO.Path]::GetFullPath($common.Trim())) -Parent

# The task runs from a detached checkout of its own, which each pass moves to origin/main. It is
# locked: clean, idle and on main is exactly what a disk sweeper would otherwise remove.
$Root = [IO.Path]::GetFullPath($Root)
$tree = Join-Path $Root 'pr-mark\main'
$script = Join-Path $tree 'tools\reached-tests\pr_mark.py'
if (-not $PSCmdlet.ShouldProcess($taskName, "Run $script every $Minutes minutes")) { return }
if (-not (Test-Path -LiteralPath $tree)) {
    & git -C $primary fetch --quiet origin main
    if ($LASTEXITCODE -ne 0) { throw 'Cannot fetch origin/main' }
    & git -C $primary worktree add --quiet --lock --reason 'pr_mark scheduled task' --detach $tree origin/main
    if ($LASTEXITCODE -ne 0) { throw "Cannot create $tree" }
}
if (-not (Test-Path -LiteralPath $script -PathType Leaf)) { throw "origin/main has no pr_mark.py at $script" }

$arguments = @($script, '--repo', $primary, '--root', $Root, '--follow-main')
# Quote Windows argv, including a path ending in a backslash. No shell evaluates these values.
$quoted = foreach ($argument in $arguments) {
    '"' + (($argument -replace '(\\*)"', '$1$1\"') -replace '(\\+)$', '$1$1') + '"'
}
$action = New-ScheduledTaskAction -Execute $pythonPath -Argument ($quoted -join ' ') -WorkingDirectory $Root
$trigger = New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(1) -RepetitionInterval (New-TimeSpan -Minutes $Minutes)
$settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -Hidden -ExecutionTimeLimit (New-TimeSpan -Hours 12) `
    -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
$principal = New-ScheduledTaskPrincipal -UserId ([Security.Principal.WindowsIdentity]::GetCurrent().Name) `
    -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $trigger -Settings $settings `
    -Principal $principal -Force | Out-Null
