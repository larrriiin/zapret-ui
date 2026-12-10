param([string]$MakeNsis)
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot

if (!$MakeNsis) {
    if ($env:NSIS_PATH) {
        $configuredCompiler = Join-Path $env:NSIS_PATH 'makensis.exe'
        if (Test-Path -LiteralPath $configuredCompiler -PathType Leaf) {
            $MakeNsis = $configuredCompiler
        }
    } else {
        $MakeNsis = (Get-Command makensis.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
    }

    if (!$MakeNsis -and $env:LOCALAPPDATA) {
        $cache = Join-Path $env:LOCALAPPDATA 'tauri'
        if (Test-Path -LiteralPath $cache -PathType Container) {
            # Tauri uses versioned cache directories such as NSIS-3.13.
            $MakeNsis = Get-ChildItem -LiteralPath $cache -Directory |
                Where-Object { $_.Name -match '^NSIS(-\d+(\.\d+){1,3})?$' } |
                Sort-Object -Descending -Property {
                    if ($_.Name -eq 'NSIS') { [version]'0.0' } else { [version]$_.Name.Substring(5) }
                } |
                ForEach-Object { Join-Path $_.FullName 'makensis.exe' } |
                Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
                Select-Object -First 1
        }
    }
}

if (!$MakeNsis -or !(Test-Path -LiteralPath $MakeNsis -PathType Leaf)) {
    throw 'NSIS compiler not found. Pass -MakeNsis <path to makensis.exe> after building a Tauri NSIS bundle.'
}
Write-Verbose "Using NSIS compiler: $MakeNsis"
New-Item -ItemType Directory -Force (Join-Path $repoRoot 'artifacts/installer') | Out-Null
& $MakeNsis /V2 "/DPROJECT_ROOT=$repoRoot" (Join-Path $repoRoot 'installer/preview.nsi')
if ($LASTEXITCODE -ne 0) { throw 'NSIS preview compilation failed.' }
Write-Output (Join-Path $repoRoot 'artifacts/installer/nsis-preview.exe')
