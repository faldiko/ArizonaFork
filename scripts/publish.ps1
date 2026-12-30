param([switch]$Preview)
$ErrorActionPreference='Stop'
Set-Location -LiteralPath (Split-Path $PSScriptRoot)
$gitExe=(Get-Command git.exe -ErrorAction SilentlyContinue).Source
if (!$gitExe -and (Test-Path .git\git-path.txt)) {$gitExe=Get-Content .git\git-path.txt -First 1}
if (!$gitExe -or !(Test-Path -LiteralPath $gitExe)){
    $gitExe=Get-AppxPackage 'OpenAI.CodexPrimaryRuntime*' | ForEach-Object {
        Join-Path $_.InstallLocation 'dependencies\native\git\cmd\git.exe'
    } | Where-Object {Test-Path -LiteralPath $_} | Select-Object -First 1
}
if (!$gitExe) {throw 'Install Git for Windows.'}
$env:Path=(Split-Path $gitExe)+";"+$env:Path
function Invoke-ProjectGit {
    & $gitExe @args
    if ($LASTEXITCODE -ne 0) {throw 'Git stopped. No forced push was attempted.'}
}
$url='https://github.com/faldiko/ArizonaFork.git'
if ((Invoke-ProjectGit remote get-url --push origin) -cne $url) {throw 'Unexpected GitHub destination.'}
if ((Invoke-ProjectGit branch --show-current) -cne 'main') {throw 'Switch to main first.'}
Invoke-ProjectGit status --short --untracked-files=all
if ($Preview) {return}
$message=Read-Host 'Commit message (Enter = automatic, Ctrl+C = cancel)'
if (!$message.Trim()) {$message='Update Arizona Fork '+(Get-Date -Format 'yyyy-MM-dd HH:mm')}
Invoke-ProjectGit add -A -- .
& $gitExe diff --cached --quiet --exit-code
if ($LASTEXITCODE -eq 1) {Invoke-ProjectGit commit -m $message}
elseif ($LASTEXITCODE -ne 0) {throw 'Cannot inspect staged changes.'}
Invoke-ProjectGit fetch origin main
& $gitExe merge-base --is-ancestor origin/main HEAD
if ($LASTEXITCODE -eq 1) {
    Invoke-ProjectGit merge --ff-only origin/main
} elseif ($LASTEXITCODE -ne 0) {throw 'Cannot check remote history.'}
Invoke-ProjectGit push -u origin main
Write-Host 'Published to github.com/faldiko/ArizonaFork' -ForegroundColor Green
