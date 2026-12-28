# Installs a GridFlow .msi, runs it and removes it, in the real folders of the user. Only for a
# throwaway machine of GitHub Actions: it refuses to run anywhere else, and wherever GridFlow already has
# files. Usage: test-windows.ps1 -Msi <file> -Version <version>
param(
    [Parameter(Mandatory = $true)][string] $Msi,
    [Parameter(Mandatory = $true)][string] $Version
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$local = [Environment]::GetFolderPath('LocalApplicationData')
$books = Join-Path $local 'GridFlow'
$install = Join-Path $local 'GridFlowApp'

# --- the refusals: nothing may be written or started above the end of this section -----------------
if (-not $env:CI -or $env:GITHUB_ACTIONS -ne 'true') {
    [Console]::Error.WriteLine('refused: this test installs and removes GridFlow, so it only runs in GitHub Actions')
    exit 2
}
foreach ($folder in $books, $install) {
    if ((Test-Path -LiteralPath $folder) -and (Get-ChildItem -LiteralPath $folder -Force | Select-Object -First 1)) {
        [Console]::Error.WriteLine("refused: $folder has files of a GridFlow that is in use")
        exit 2
    }
}
$Msi = (Resolve-Path -LiteralPath $Msi).ProviderPath
# The app would use this folder instead of the real one.
Remove-Item Env:GRIDFLOW_DATA_DIR -ErrorAction Ignore

function Assert([bool] $Condition, [string] $Message) {
    if (-not $Condition) { throw "FAILED: $Message" }
}

function Wait-Until([scriptblock] $Condition, [string] $Message) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (-not (& $Condition)) {
        if ($clock.Elapsed.TotalSeconds -gt 60) { throw "FAILED: after 60 s, $Message" }
        Start-Sleep -Milliseconds 200
    }
}

# Calls a member of a Windows Installer object, which PowerShell cannot call by name.
function Invoke-Com($Object, [string] $Name, [Reflection.BindingFlags] $Kind, [object[]] $Arguments) {
    return [__ComObject].InvokeMember($Name, $Kind, $null, $Object, $Arguments)
}

# What the .msi says, without installing it.
function Read-Msi([string] $Path) {
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $database = Invoke-Com $installer 'OpenDatabase' InvokeMethod @($Path, 0)
    $view = Invoke-Com $database 'OpenView' InvokeMethod @('SELECT `Property`, `Value` FROM `Property`')
    $null = Invoke-Com $view 'Execute' InvokeMethod $null
    $found = @{}
    while ($record = Invoke-Com $view 'Fetch' InvokeMethod $null) {
        $found[(Invoke-Com $record 'StringData' GetProperty @(1))] = Invoke-Com $record 'StringData' GetProperty @(2)
    }
    $null = Invoke-Com $view 'Close' InvokeMethod $null
    $summary = Invoke-Com $database 'SummaryInformation' GetProperty @(0)
    $found['(flags)'] = Invoke-Com $summary 'Property' GetProperty @(15)
    # Or the file stays open, and Windows Installer cannot read it.
    foreach ($object in $summary, $view, $database, $installer) {
        $null = [Runtime.InteropServices.Marshal]::FinalReleaseComObject($object)
    }
    return $found
}

function Invoke-Msi([string] $Action, [string] $Log) {
    $done = Start-Process msiexec.exe -Wait -PassThru -ArgumentList "$Action `"$Msi`" /qn /norestart /l*v `"$Log`""
    if ($done.ExitCode -ne 0) {
        Get-Content -LiteralPath $Log -Tail 80 | Out-Host
        throw "FAILED: msiexec $Action ended with $($done.ExitCode)"
    }
}

# The text of a file that another program is writing.
function Read-Shared([string] $Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return '' }
    $stream = [IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite, Delete')
    try { return (New-Object IO.StreamReader $stream).ReadToEnd() } finally { $stream.Dispose() }
}

# What Windows shows in the list of installed apps. The name of the key has a colon, so no path of
# PowerShell is made with it.
function Get-Entry {
    return [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($entry)
}

function Get-Running {
    Get-Process -Name gridflow -ErrorAction Ignore | Where-Object { $_.Path -eq $program }
}

# Closes the window as its user would, and returns the exit code. It waits for the title: before the
# window is there, .NET takes an internal one of the app, that nobody can see or close, for it.
function Close-App([Diagnostics.Process] $Process) {
    # Without the handle, .NET cannot tell the exit code of a program that it did not start.
    $null = $Process.Handle
    Wait-Until { $Process.Refresh(); $Process.MainWindowTitle -eq 'GridFlow' } 'the window is not there'
    $null = $Process.CloseMainWindow()
    Assert $Process.WaitForExit(60000) 'the app does not close'
    return $Process.ExitCode
}

# The SHA-256 of each file of the books.
function Get-Books {
    $files = @{}
    Get-ChildItem -LiteralPath $books -Recurse -Force -File | ForEach-Object {
        $files[$_.FullName] = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash
    }
    return $files
}

$program = Join-Path $install 'current\gridflow.exe'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'GridFlow App.lnk'
$entry = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\MSI:GridFlowApp'
$work = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
$null = New-Item -ItemType Directory -Path $work

try {
    # --- before installing --------------------------------------------------------------------------
    $says = Read-Msi $Msi
    # The uninstaller deletes the folders with these two names inside %LocalAppData%.
    foreach ($name in 'ApplicationFolderName', 'RustAppId') {
        Assert ($says.ContainsKey($name)) "the installer has no ${name}: read again what its uninstaller deletes"
        $deleted = [IO.Path]::GetFullPath((Join-Path $local $says[$name])).TrimEnd('\')
        Assert ($deleted.StartsWith("$local\", 'OrdinalIgnoreCase') -and $deleted -ne $books -and -not $deleted.StartsWith("$books\", 'OrdinalIgnoreCase')) `
            "uninstalling would delete the books: $name is '$($says[$name])'"
    }
    Assert (($says['(flags)'] -band 8) -ne 0) 'the installer asks for an administrator'
    Write-Host 'ok: the uninstaller does not name the folder of the books, and no administrator is needed'

    # --- the installation ---------------------------------------------------------------------------
    Invoke-Msi '/i' (Join-Path $work 'install.log')
    foreach ($file in $program, $shortcut, (Join-Path $install 'Update.exe')) {
        Assert (Test-Path -LiteralPath $file) "$file is not installed"
    }
    # Where the app updates itself: a real folder inside the user's own (`install_kind`).
    $own = [Environment]::GetFolderPath('UserProfile')
    Assert $install.StartsWith("$own\", 'OrdinalIgnoreCase') "$install is not inside $own"
    for ($folder = Get-Item -LiteralPath $install; $folder.FullName -ne $own; $folder = $folder.Parent) {
        Assert (-not ($folder.Attributes -band [IO.FileAttributes]::ReparsePoint)) "$($folder.FullName) is a link"
    }
    $manifest = [IO.File]::ReadAllText((Join-Path $install 'current\sq.version'))
    foreach ($text in '<id>GridFlowApp</id>', '<channel>win-x64</channel>', "<version>$Version</version>") {
        Assert $manifest.Contains($text) "the manifest does not have $text"
    }
    $registered = Get-Entry
    Assert ($null -ne $registered) 'Windows does not list the app'
    Assert ($registered.GetValue('InstallLocation').TrimEnd('\') -eq $install) "Windows has it in $($registered.GetValue('InstallLocation'))"
    Assert ($registered.GetValue('DisplayVersion') -eq $Version) "Windows has version $($registered.GetValue('DisplayVersion'))"
    $registered.Dispose()
    $notices = Join-Path $install 'current\THIRD_PARTY_NOTICES.html'
    Assert (Test-Path -LiteralPath $notices) 'the third-party notices are not installed'
    Assert ([IO.File]::ReadAllText($notices).Contains('Slint Royalty-free')) 'the notices are not complete'
    Write-Host "ok: installed in $install"

    # --- the self-check -----------------------------------------------------------------------------
    $report = Join-Path $work 'report.json'
    $check = Start-Process $program -Wait -PassThru -ArgumentList '--self-check', "`"$report`""
    Assert (Test-Path -LiteralPath $report) "the self-check wrote no report (exit code $($check.ExitCode))"
    $text = [IO.File]::ReadAllText($report)
    $result = $text | ConvertFrom-Json
    Assert ($check.ExitCode -eq 0 -and $result.ok -eq $true) "the self-check ended with $($check.ExitCode): $text"
    Assert ($result.version -eq $Version -and $result.schema_version -gt 0) "the self-check says $text"
    Assert (-not (Test-Path -LiteralPath $books)) 'the installer or the self-check touched the folder of the books'
    Write-Host "ok: self-check $text"

    # --- a real start, in the real folders ----------------------------------------------------------
    $database = Join-Path $books 'data\gridflow.db'
    $log = Join-Path $books 'data\gridflow.log'
    $null = New-Item -ItemType Directory -Path (Join-Path $books 'config')
    $mode = @{ type = 'local'; database = $database }
    [IO.File]::WriteAllText((Join-Path $books 'config\prefs.json'), (@{ mode = $mode } | ConvertTo-Json))
    # As the shortcut does.
    $null = Start-Process (Join-Path $install "$($says['RustAppTitle']).exe")
    Wait-Until { @(Get-Running).Count -eq 1 } 'the app is not running'
    $first = @(Get-Running)[0]
    Wait-Until { (Test-Path -LiteralPath $database) -and (Get-Item -LiteralPath $database).Length -gt 0 } 'there is no database'
    # The folder is in use, so this one says so, on the screen and in the log, and does not go on.
    $second = Start-Process $program -PassThru
    Wait-Until { (Read-Shared $log).Contains('the data folder cannot be used') } 'the log does not have the second start'
    $code = Close-App $second
    Assert ($code -eq 1) "the second start ended with $code, not 1"
    $code = Close-App $first
    Assert ($code -eq 0) "the app ended with $code"

    $lines = [IO.File]::ReadAllText($log)
    Write-Host "the log:`n$lines"
    foreach ($private in $env:USERNAME, $env:COMPUTERNAME, $own, $own.Replace('\', '\\'), $own.Replace('\', '/')) {
        Assert ($lines.IndexOf($private, [StringComparison]::OrdinalIgnoreCase) -lt 0) "the log has '$private'"
    }
    $header = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($database), 0, 15)
    Assert ($header -eq 'SQLite format 3') 'the database is not one'
    Write-Host 'ok: it opens and closes, and its log has nothing of the user'

    # --- the removal --------------------------------------------------------------------------------
    $before = Get-Books
    Invoke-Msi '/x' (Join-Path $work 'uninstall.log')
    foreach ($gone in $install, $shortcut) {
        Assert (-not (Test-Path -LiteralPath $gone)) "$gone is still there"
    }
    Assert ($null -eq (Get-Entry)) 'Windows still lists the app'
    Assert (Test-Path -LiteralPath $database) 'UNINSTALLING DELETED THE DATABASE'
    $after = Get-Books
    Assert ($after.Count -eq $before.Count) "the books had $($before.Count) files and now have $($after.Count)"
    foreach ($file in $before.Keys) {
        Assert ($after[$file] -eq $before[$file]) "uninstalling changed $file"
    }
    Write-Host "ok: removed; the $($before.Count) files of the books are the same, byte for byte"
    Write-Host 'windows package test passed'
}
catch {
    # First, because what comes next may fail too.
    Write-Host "FAILED: $_"
    # What the app and Windows know about it. A crash of the app is not in its own log.
    $log = Join-Path $books 'data\gridflow.log'
    Write-Host "--- the log of the app:`n$(Read-Shared $log)"
    Write-Host '--- the crashes that Windows recorded:'
    Get-WinEvent -FilterHashtable @{ LogName = 'Application'; Id = 1000, 1001 } -MaxEvents 5 -ErrorAction Ignore |
        Where-Object { $_.Message -like '*gridflow*' } | ForEach-Object { Write-Host $_.TimeCreated $_.Message }
    throw
}
finally {
    Get-Running | Stop-Process -Force
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction Ignore
}
