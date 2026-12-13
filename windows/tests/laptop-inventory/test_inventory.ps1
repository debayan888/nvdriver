# Portable mocked management-query tests. No Windows/GPU execution is claimed.
$ErrorActionPreference = 'Stop'
$Script = Join-Path (Split-Path -Parent (Split-Path -Parent $PSScriptRoot)) 'tools/capture_laptop_inventory.ps1'
$Scratch = Join-Path ([System.IO.Path]::GetTempPath()) ('nvwin-inventory-' + [guid]::NewGuid().ToString('N'))

function Get-CimInstance {
    param([string]$ClassName, [string]$Namespace)
    switch ($ClassName) {
        'Win32_OperatingSystem' { [pscustomobject]@{ Caption='Windows 11'; Version='10.0'; BuildNumber='26100'; OSArchitecture='64-bit' } }
        'Win32_ComputerSystem' { [pscustomobject]@{ Manufacturer='Test OEM'; Model='Hybrid laptop'; SystemType='x64-based PC'; SerialNumber='must-not-be-collected' } }
        'Win32_VideoController' {
            [pscustomobject]@{ Name='Integrated GPU'; PNPDeviceID='PCI\VEN_8086'; DriverVersion='1'; Status='OK'; ConfigManagerErrorCode=0 }
            [pscustomobject]@{ Name='RTX 4050 Laptop'; PNPDeviceID='PCI\VEN_10DE&DEV_28A1'; DriverVersion='2'; Status='OK'; ConfigManagerErrorCode=0 }
        }
        'Win32_DeviceGuard' { throw 'Device Guard unavailable in mocked edition' }
        default { throw "Unexpected class: $ClassName" }
    }
}
function Get-PnpDevice {
    param([string]$Class, [switch]$PresentOnly)
    [pscustomobject]@{ InstanceId='PCI\VEN_10DE&DEV_28A1'; FriendlyName='RTX 4050 Laptop'; Status='OK' }
    [pscustomobject]@{ InstanceId='PCI\VEN_10DE&DEV_28E1'; FriendlyName='RTX 4050 Laptop variant'; Status='OK' }
    [pscustomobject]@{ InstanceId='PCI\VEN_8086'; FriendlyName='Integrated GPU'; Status='OK' }
}
function Get-PnpDeviceProperty {
    param([string]$InstanceId, [string]$KeyName)
    [pscustomobject]@{ Data=@($InstanceId + '&SUBSYS_12345678', $InstanceId) }
}
function Start-Process { throw 'Inventory must not launch GPU tools or driver installers' }

try {
    & $Script -OutDir $Scratch
    $Raw = Get-Content -LiteralPath (Join-Path $Scratch 'laptop-inventory.json') -Raw
    $Report = $Raw | ConvertFrom-Json
    if ($Report.displays.Count -ne 2) { throw 'Hybrid display adapters were not retained' }
    if ($Report.nvidia_hardware_ids.Count -ne 2) { throw 'NVIDIA PCI variants were not collected' }
    foreach ($Device in $Report.nvidia_hardware_ids) {
        if (-not $Device.is_rtx4050_pci_variant) { throw 'RTX 4050 hardware ID not recognized' }
    }
    if ($Report.errors.Count -ne 1) { throw 'Optional query failure was not recorded' }
    if ($Raw.Contains('must-not-be-collected') -or $Raw.Contains('SerialNumber')) { throw 'Unexpected serial-number collection' }
    $Hash = Get-Content -LiteralPath (Join-Path $Scratch 'checksum.json') -Raw | ConvertFrom-Json
    if ($Hash.Hash -ne (Get-FileHash -LiteralPath (Join-Path $Scratch 'laptop-inventory.json')).Hash) { throw 'Report checksum mismatch' }
    $Refused = $false
    try { & $Script -OutDir $Scratch } catch { $Refused = $true }
    if (-not $Refused) { throw 'Existing baseline directory was overwritten' }
    Write-Output 'PASS: hybrid inventory, both PCI variants, partial-query errors, privacy, checksum and overwrite refusal (mocked)'
} finally {
    if (Test-Path -LiteralPath $Scratch) { Remove-Item -LiteralPath $Scratch -Recurse -Force }
}
