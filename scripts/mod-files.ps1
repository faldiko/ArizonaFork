param([Parameter(Mandatory=$true)][string]$Folder)
$ErrorActionPreference = 'Stop'
$root = [System.IO.Path]::GetFullPath($Folder).TrimEnd('\')
if ($root -match '(?i)\\Arizona Games Launcher(\\|$)|~\d') {throw 'Use a separate mod source directory.'}
function Get-ModFiles([string]$Directory) {
    $dir = Get-Item -LiteralPath $Directory -Force
    if ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) {throw 'Links are not supported.'}
    foreach ($item in Get-ChildItem -LiteralPath $Directory -Force) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {throw 'Links are not supported.'}
        if ($item.Name -in '.git','Arizona Games Launcher') {continue}
        if ($item.PSIsContainer) {Get-ModFiles $item.FullName;continue}
        if ($item.Extension -in '.exe','.lnk','.url') {throw "Unsupported file $($item.Name)"}
        [ordered]@{path=$item.FullName.Substring($root.Length+1).Replace('\','/');size=$item.Length;md5=(Get-FileHash -LiteralPath $item.FullName -Algorithm MD5).Hash.ToLowerInvariant()}
    }
}
ConvertTo-Json -InputObject @(Get-ModFiles $root) -Depth 4
