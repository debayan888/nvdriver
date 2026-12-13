<#
.SYNOPSIS
    Collects Windows laptop identity and display-driver metadata for RTX 4050 development.
.DESCRIPTION
    Uses Windows management queries only. Does not install/load a driver, change boot
    settings, open NVIDIA device nodes, or collect machine/BIOS serial numbers.
    Run under the working stock driver before attempting experimental driver testing.
#>
[CmdletBinding()]
param(
    [string]$OutDir = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $Stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    $OutDir = Join-Path $RepoRoot "target\laptop-inventory-$Stamp"
}
# Avoid mixing new and previous captures or overwriting a user's baseline.
if (Test-Path -LiteralPath $OutDir) {
    throw "Output directory already exists; select a new -OutDir: $OutDir"
}
New-Item -ItemType Directory -Path $OutDir | Out-Null
$Failures = New-Object System.Collections.Generic.List[string]
$Inventory = [ordered]@{
    schema_version = 1
    timestamp_utc = (Get-Date).ToUniversalTime().ToString("o")
    scope = "Management metadata only; GPU operation, MUX routing and panel ownership are not validated"
    os = $null
    laptop = $null
    displays = @()
    nvidia_hardware_ids = @()
    device_guard = $null
    errors = @()
}

try {
    $Inventory.os = Get-CimInstance Win32_OperatingSystem |
        Select-Object Caption, Version, BuildNumber, OSArchitecture
} catch {
    $Failures.Add("Operating system query failed: $($_.Exception.Message)")
}
try {
    $Inventory.laptop = Get-CimInstance Win32_ComputerSystem |
        Select-Object Manufacturer, Model, SystemType
} catch {
    $Failures.Add("Laptop model query failed: $($_.Exception.Message)")
}
try {
    # Include the iGPU: hybrid/Optimus machines need both adapters in the baseline.
    # AdapterRAM is intentionally omitted: Win32_VideoController exposes only uint32.
    $Inventory.displays = @(Get-CimInstance Win32_VideoController |
        Select-Object Name, PNPDeviceID, DriverVersion, DriverDate, Status, ConfigManagerErrorCode)
} catch {
    $Failures.Add("Display controller query failed: $($_.Exception.Message)")
}
try {
    $Inventory.nvidia_hardware_ids = @(Get-PnpDevice -Class Display -PresentOnly |
        Where-Object { $_.InstanceId -like 'PCI\VEN_10DE&*' } |
        ForEach-Object {
            $Device = $_
            $Ids = Get-PnpDeviceProperty -InstanceId $Device.InstanceId -KeyName 'DEVPKEY_Device_HardwareIds'
            [pscustomobject]@{
                name = $Device.FriendlyName
                status = $Device.Status
                hardware_ids = @($Ids.Data)
                is_rtx4050_pci_variant = @($Ids.Data | Where-Object {
                    $_ -match '^PCI\\VEN_10DE&DEV_(28A1|28E1)(&|$)'
                }).Count -gt 0
            }
        })
} catch {
    $Failures.Add("NVIDIA hardware-ID query failed: $($_.Exception.Message)")
}
try {
    $Inventory.device_guard = Get-CimInstance -Namespace 'root\Microsoft\Windows\DeviceGuard' -ClassName Win32_DeviceGuard |
        Select-Object VirtualizationBasedSecurityStatus, SecurityServicesConfigured, SecurityServicesRunning
} catch {
    # Optional metadata can be unavailable on some editions or without privileges.
    $Failures.Add("Optional Device Guard query unavailable: $($_.Exception.Message)")
}
$Inventory.errors = @($Failures.ToArray())
$Report = Join-Path $OutDir "laptop-inventory.json"
$Inventory | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $Report -Encoding UTF8
Get-FileHash -LiteralPath $Report -Algorithm SHA256 |
    Select-Object Algorithm, Hash | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $OutDir "checksum.json") -Encoding UTF8
Write-Output "Inventory saved to $Report"
if ($Failures.Count -gt 0) {
    Write-Warning "Some queries were unavailable; see the errors array in the report."
}
