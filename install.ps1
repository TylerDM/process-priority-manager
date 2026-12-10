<#
.SYNOPSIS
    Builds the MSI from this checkout and installs it, exactly as a release
    would be installed (per machine, so Windows asks for admin rights). Run it
    again to update.

.PARAMETER Uninstall
    Remove Process Priority Manager, the same as Settings > Apps. The priority
    settings it saved stay in place.
#>
param(
    [switch]$Uninstall
)
$ErrorActionPreference = 'Stop'

function Get-InstalledProductCode {
    # Every version shares the UpgradeCode in installer/ProcessPriorityManager.wxs.
    $installer = New-Object -ComObject WindowsInstaller.Installer
    @($installer.RelatedProducts('{6B3E01BB-4B61-4FFD-AA0A-EC664C1986B2}')) | Select-Object -First 1
}

function Invoke-Msiexec([string[]]$Arguments) {
    $process = Start-Process msiexec.exe -ArgumentList $Arguments -Wait -PassThru
    # 3010: success, restart required (never expected here).
    if ($process.ExitCode -notin 0, 3010) { throw "msiexec failed with exit code $($process.ExitCode)" }
}

if ($Uninstall) {
    $code = Get-InstalledProductCode
    if (-not $code) {
        Write-Host 'Process Priority Manager is not installed.'
        return
    }
    Invoke-Msiexec '/x', $code, '/passive'
    Write-Host 'Process Priority Manager uninstalled.'
    return
}

& (Join-Path $PSScriptRoot 'scripts\build-msi.ps1')
Invoke-Msiexec '/i', "`"$(Join-Path $PSScriptRoot 'target\wix\ProcessPriorityManager.msi')`"", '/passive', '/norestart'
Write-Host 'Installed and started.'
