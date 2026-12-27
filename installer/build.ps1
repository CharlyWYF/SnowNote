param(
    [string]$MakeNsis = 'makensis.exe',
    [string]$Executable = (Join-Path $PSScriptRoot '..\dist\SnowNote.exe'),
    [string]$Output = (Join-Path $PSScriptRoot '..\dist\SnowNoteSetup.exe')
)

$ErrorActionPreference = 'Stop'
$executablePath = (Resolve-Path -LiteralPath $Executable).Path
$outputPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
$installerScript = Join-Path $PSScriptRoot 'SnowNote.nsi'
& $MakeNsis /V2 /INPUTCHARSET UTF8 "/DSNOWNOTE_EXE=$executablePath" "/DSNOWNOTE_SETUP=$outputPath" $installerScript
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Get-Item -LiteralPath $outputPath | Select-Object FullName, Length
