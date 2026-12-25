# Makes `cybertask` work from any folder in PowerShell and Command Prompt.
#
# Builds the program inside WSL, where Windows Smart App Control does not block it, and puts a
# small launcher on your PATH. Run it again after an update. To undo: delete the folder
# .cybertask in your user folder and remove its entry from your user PATH.
param(
    [string]$Distro = 'Ubuntu',
    # Use the program that is already installed in WSL.
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'

if (-not $SkipBuild) {
    $source = (Split-Path $PSScriptRoot).Replace('\', '/')
    wsl.exe -d $Distro --cd ~ -e bash -lc 'cargo install --locked --path \"$(wslpath -u \"$0\")\"' $source
    if ($LASTEXITCODE) { throw 'The build failed. It needs Rust and a C compiler inside WSL.' }
}
$program = wsl.exe -d $Distro --cd ~ -e bash -lc 'command -v cyberpsych'
if ($LASTEXITCODE -or -not $program) { throw "cyberpsych is not installed in $Distro. Run this without -SkipBuild." }

$bin = Join-Path $env:USERPROFILE '.cybertask\bin'
New-Item -ItemType Directory -Force $bin | Out-Null
@(
    '@rem WSL takes a few seconds to wake up if it has not been used for a while.'
    '@if "%~1"=="" echo Starting cybertask...'
    "@wsl.exe -d $Distro --cd / -e env COLORTERM=truecolor $program %*"
) | Set-Content -Encoding ascii (Join-Path $bin 'cybertask.cmd')

# Read and written unexpanded, so entries such as %USERPROFILE%\bin stay as they are.
$key = Get-Item 'HKCU:\Environment'
$path = $key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
if ($path.Split(';') -notcontains $bin) {
    Set-ItemProperty 'HKCU:\Environment' Path ($path.TrimEnd(';') + ';' + $bin).TrimStart(';') -Type ExpandString
    # Tells running programs, such as the taskbar, that the environment has changed.
    [Environment]::SetEnvironmentVariable('CYBERTASK_INSTALLED', $null, 'User')
}
"Done. Open a new terminal and type: cybertask"
