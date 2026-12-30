param([string]$Before)
$ErrorActionPreference = 'Stop'
function Get-PackageVersion([string]$Text) {
    $package = [regex]::Match($Text, '(?ms)^\[package\]\s*(.*?)(?=^\[|\z)').Groups[1].Value
    $v = [regex]::Match($package, '(?m)^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"').Groups[1].Value
    if (!$v) { throw 'Expected a stable package version X.Y.Z in Cargo.toml' }
    return $v
}
$v = Get-PackageVersion (Get-Content Cargo.toml -Raw)
# Only change the root package version. Keep dependency resolution locked.
$lockPath = (Resolve-Path Cargo.lock).Path
$lock = [IO.File]::ReadAllText($lockPath)
$pattern = [regex]'(?m)(^name = "arizona-fork"\r?\nversion = ")[^"]+"'
if ($pattern.Matches($lock).Count -ne 1) {throw 'Expected one arizona-fork package in Cargo.lock'}
$updated = $pattern.Replace($lock, {param($m) $m.Groups[1].Value + $v + '"'})
if ($updated -cne $lock) { [IO.File]::WriteAllText($lockPath, $updated) }
if ($Before -and $Before -notmatch '^0+$') {
    $old = git show "${Before}:Cargo.toml"
    if ($LASTEXITCODE) {throw 'Cannot read previous package version'}
    $previous = Get-PackageVersion ($old -join "`n")
    Write-Host "Version: $previous -> $v"
    if ([version]$v -gt [version]$previous) { "tag=v$v" >> $env:GITHUB_OUTPUT }
}
