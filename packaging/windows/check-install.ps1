param(
    [Parameter(Mandatory = $true)][string]$Releases,
    [Parameter(Mandatory = $true)][string]$AppId
)

$ErrorActionPreference = 'Stop'
$env:NOTES_NO_LOGIN_ITEM = '1'

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NotesWindow {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out Rect rect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
}
'@

function Get-Snapshot([string]$Path) {
    if (-not (Test-Path $Path)) { return 'absent' }
    $files = Get-ChildItem -Path $Path -Recurse -File -Force | Sort-Object FullName
    ($files | ForEach-Object { "$($_.FullName)|$($_.Length)|$($_.LastWriteTimeUtc.Ticks)" }) -join "`n"
}

function Wait-ForWindow([System.Diagnostics.Process]$Process, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline) {
        if ($Process.HasExited) { throw "notes.exe ended with code $($Process.ExitCode) before it showed a window" }
        $Process.Refresh()
        if ($Process.MainWindowHandle -ne [IntPtr]::Zero) { return $Process.MainWindowHandle }
        Start-Sleep -Milliseconds 250
    }
    throw "notes.exe showed no window within $Seconds seconds"
}

function Test-WindowDraws([IntPtr]$Handle, [string]$Picture) {
    [NotesWindow]::SetForegroundWindow($Handle) | Out-Null
    Start-Sleep -Seconds 3
    $rect = New-Object NotesWindow+Rect
    [NotesWindow]::GetWindowRect($Handle, [ref]$rect) | Out-Null
    $width = $rect.Right - $rect.Left
    $height = $rect.Bottom - $rect.Top
    if ($width -lt 200 -or $height -lt 200) { throw "the window is only $width by $height" }
    $bitmap = New-Object System.Drawing.Bitmap $width, $height
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
    $bitmap.Save($Picture, [System.Drawing.Imaging.ImageFormat]::Png)
    $colours = @{}
    for ($x = 0; $x -lt $width; $x += 7) {
        for ($y = 0; $y -lt $height; $y += 7) { $colours[$bitmap.GetPixel($x, $y).ToArgb()] = $true }
    }
    $graphics.Dispose()
    $bitmap.Dispose()
    if ($colours.Count -lt 8) { throw "the window shows only $($colours.Count) colours, so it did not draw the app" }
    Write-Host "the window is $width by $height and shows $($colours.Count) colours"
}

function Start-Notes([string]$Exe, [string[]]$Arguments, [string]$Picture) {
    $process = Start-Process -FilePath $Exe -ArgumentList $Arguments -PassThru
    try {
        $handle = Wait-ForWindow $process 60
        Test-WindowDraws $handle $Picture
    } finally {
        if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force }
        $process.WaitForExit(30000) | Out-Null
    }
}

$library = Join-Path $env:APPDATA 'notes-app'
$notesApp = Join-Path $env:LOCALAPPDATA 'Programs\notes-app'
$root = Join-Path $env:LOCALAPPDATA $AppId
$before = Get-Snapshot $library
$notesAppBefore = Get-Snapshot $notesApp
if (Test-Path $root) { throw "$root is already there before the install" }

$setup = Get-ChildItem -Path $Releases -Filter '*-Setup.exe' | Select-Object -First 1
if (-not $setup) { throw "no Setup.exe in $Releases" }
$install = Start-Process -FilePath $setup.FullName -ArgumentList '--silent' -PassThru -Wait
if ($install.ExitCode -ne 0) { throw "Setup.exe --silent ended with code $($install.ExitCode)" }

$exe = Join-Path $root 'current\notes.exe'
if (-not (Test-Path $exe)) { throw "the installed program is not at $exe" }
$shortcut = Get-ChildItem -Path ([Environment]::GetFolderPath('Programs')) -Filter 'Notes Native.lnk' -Recurse -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $shortcut) { throw 'there is no Notes Native entry in the Start menu' }
$version = (Get-Item $exe).VersionInfo
if ($version.ProductName -ne 'Notes Native') { throw "the program's version resource names '$($version.ProductName)'" }
Write-Host "installed $exe, version $($version.ProductVersion), Start menu entry $($shortcut.FullName)"

$pictures = Join-Path $env:RUNNER_TEMP 'install-check'
New-Item -ItemType Directory -Force -Path $pictures | Out-Null
Start-Notes $exe @('--sample') (Join-Path $pictures 'sample.png')
$chosen = Join-Path $env:RUNNER_TEMP 'chosen-library'
Start-Notes $exe @('--dir', "`"$chosen`"") (Join-Path $pictures 'dir.png')
if (-not (Test-Path $chosen)) { throw "the installed program did not open the folder given with --dir" }

$update = Join-Path $root 'Update.exe'
$uninstall = Start-Process -FilePath $update -ArgumentList @('uninstall', '--silent') -PassThru -Wait
if ($uninstall.ExitCode -ne 0) { throw "Update.exe uninstall ended with code $($uninstall.ExitCode)" }
$deadline = (Get-Date).AddSeconds(60)
while ((Test-Path $exe) -and (Get-Date) -lt $deadline) { Start-Sleep -Seconds 1 }
if (Test-Path $exe) { throw "the program is still at $exe after the uninstall" }

if ((Get-Snapshot $library) -ne $before) { throw "the library folder $library changed" }
if ((Get-Snapshot $notesApp) -ne $notesAppBefore) { throw "notes-app's folder $notesApp changed" }
Write-Host "uninstalled; $library and $notesApp are as they were"
