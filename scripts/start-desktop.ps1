#Requires -Version 5.1
[CmdletBinding()]
param(
    [switch]$Dev,
    [switch]$Rebuild,
    [switch]$BuildOnly
)

$ErrorActionPreference = 'Stop'
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path

if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = Join-Path $env:TEMP 'aurtrack-v1-target'
}

function Invoke-Step {
    param(
        [string]$Label,
        [scriptblock]$Action
    )
    Write-Host "[Aurtrack] $Label" -ForegroundColor Cyan
    & $Action
    if ($LASTEXITCODE -ne 0) {
        throw "Step failed ($LASTEXITCODE): $Label"
    }
}

function Ensure-NodeDeps {
    $nodeModules = Join-Path $RepoRoot 'ui\node_modules'
    if (-not (Test-Path $nodeModules)) {
        Invoke-Step 'Installing frontend dependencies (pnpm install)...' {
            pnpm install
        }
    }
}

function Wait-ForLocalPort {
    param(
        [int]$Port,
        [int]$TimeoutSeconds = 30
    )
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        try {
            $client = New-Object System.Net.Sockets.TcpClient
            $client.Connect('127.0.0.1', $Port)
            $client.Close()
            return $true
        } catch {
            Start-Sleep -Milliseconds 250
        }
    }
    return $false
}

Push-Location $RepoRoot
try {
    Ensure-NodeDeps

    if ($Dev) {
        Invoke-Step 'Building isolated CLAP plugin scanner (debug)...' {
            cargo build -p aurtrack-host --bin aurtrack-plugin-scanner
        }

        if ($BuildOnly) {
            Invoke-Step 'Building desktop app (debug)...' {
                cargo build --no-default-features -p aurtrack-desktop --bin aurtrack-desktop
            }
            Write-Host '[Aurtrack] Debug build ready.' -ForegroundColor Green
            return
        }

        Write-Host '[Aurtrack] Starting Vite dev server on http://localhost:5173 ...' -ForegroundColor Cyan
        $viteProc = Start-Process -FilePath 'cmd.exe' `
            -ArgumentList '/c', 'pnpm --dir ui dev --port 5173 --strictPort' `
            -WorkingDirectory $RepoRoot `
            -PassThru `
            -WindowStyle Minimized

        try {
            if (-not (Wait-ForLocalPort -Port 5173 -TimeoutSeconds 30)) {
                throw 'Vite dev server did not start on http://localhost:5173 within 30s.'
            }
            Invoke-Step 'Launching Aurtrack Desktop (dev mode)...' {
                cargo run --no-default-features -p aurtrack-desktop --bin aurtrack-desktop
            }
        } finally {
            if ($viteProc -and -not $viteProc.HasExited) {
                Write-Host '[Aurtrack] Stopping Vite dev server...' -ForegroundColor DarkGray
                & taskkill /PID $viteProc.Id /T /F *> $null
            }
        }
        return
    }

    $distIndex = Join-Path $RepoRoot 'ui\dist\index.html'
    if ($Rebuild -or -not (Test-Path $distIndex)) {
        Invoke-Step 'Building Svelte 5 frontend (pnpm --dir ui build)...' {
            pnpm --dir ui build
        }
    }

    $releaseDir = Join-Path $env:CARGO_TARGET_DIR 'release'
    $desktopExe = Join-Path $releaseDir 'aurtrack-desktop.exe'
    $scannerExe = Join-Path $releaseDir 'aurtrack-plugin-scanner.exe'

    if ($Rebuild -or -not (Test-Path $scannerExe)) {
        Invoke-Step 'Building isolated CLAP plugin scanner (release)...' {
            cargo build --release -p aurtrack-host --bin aurtrack-plugin-scanner
        }
    }

    if ($Rebuild -or -not (Test-Path $desktopExe)) {
        Invoke-Step 'Building standalone Aurtrack Desktop (release, first build takes ~2 min)...' {
            cargo build --release -p aurtrack-desktop --bin aurtrack-desktop
        }
    }

    if ($BuildOnly) {
        Write-Host "[Aurtrack] Standalone executable ready: $desktopExe" -ForegroundColor Green
        return
    }

    Write-Host "[Aurtrack] Launching $desktopExe ..." -ForegroundColor Green
    Start-Process -FilePath $desktopExe -WorkingDirectory $RepoRoot
} finally {
    Pop-Location
}
