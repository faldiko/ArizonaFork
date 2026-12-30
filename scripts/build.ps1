param([string]$Destination = (Join-Path $PSScriptRoot '..\dist'))
$ErrorActionPreference='Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    cargo test --locked
    if($LASTEXITCODE -ne 0){throw 'Tests failed'}
    cargo build --locked --release
    if($LASTEXITCODE -ne 0){throw 'Build failed'}
    $target=(cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
    if($env:CARGO_BUILD_TARGET){$target=Join-Path $target $env:CARGO_BUILD_TARGET}
    $exe=Join-Path $target 'release\arizona-fork.exe'
    New-Item -ItemType Directory -Force -Path $Destination | Out-Null
    $hostTarget=if($env:CARGO_BUILD_TARGET){$env:CARGO_BUILD_TARGET}else{((rustc -vV | Select-String '^host: ').Line -split ' ')[1]}
    if ($hostTarget -like '*gnu*') {
        $meta=cargo metadata --locked --format-version 1 --filter-platform $hostTarget | ConvertFrom-Json
        $dep=$meta.packages | Where-Object name -eq 'webview2-com-sys' | Select-Object -First 1
        $dll=Join-Path (Split-Path $dep.manifest_path) 'x64\WebView2Loader.dll'
        Copy-Item -LiteralPath $dll -Destination $Destination -Force
    }
    if (!(Test-Path -LiteralPath (Join-Path $Destination 'launcher.json'))) {
        Copy-Item -LiteralPath '1. MLS/launcher.json' -Destination $Destination
    }
    Copy-Item -LiteralPath $exe -Destination (Join-Path $Destination 'Arizona Fork.exe') -Force
} finally {
    Pop-Location
}

