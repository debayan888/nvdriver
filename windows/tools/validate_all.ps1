# Offline gate only. -CrossCompile explicitly selects Linux PowerShell 7 + LLVM.
# Neither mode loads a driver or proves Windows/GPU execution.
param([switch]$CrossCompile)
$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$OnWindows = [Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT
$PythonCommand = if ($OnWindows) { "python" } else { "python3" }
$ReportDir = Join-Path $RepoRoot "target/offline-validation"
New-Item -ItemType Directory -Force -Path $ReportDir | Out-Null
$Report = [ordered]@{
    passed = $false; host_platform = [Environment]::OSVersion.Platform.ToString()
    mode = $(if ($CrossCompile) { "Linux cross-build" } else { "Windows host build" })
    powershell = $PSVersionTable.PSVersion.ToString(); windows_kernel_execution = "unrun"
    gpu_execution = "unrun"; steps = @(); error = $null
}
$SourceFiles = @(
    Get-ChildItem (Join-Path $RepoRoot "src") -Filter *.rs -File -Recurse
    Get-ChildItem (Join-Path $RepoRoot "kernel-wddm/src") -Filter *.rs -File -Recurse
    Get-ChildItem (Join-Path $RepoRoot "src") -Filter Cargo.toml -File -Recurse
    Get-ChildItem (Join-Path $RepoRoot "kernel-wddm/defs") -Filter *.def -File
)
foreach ($Name in @("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "kernel-wddm/Cargo.toml", "kernel-wddm/Cargo.lock", "kernel-wddm/build.rs", "tools/validate_all.ps1", "tools/build_sys.ps1", "tools/build_sys.py", "tools/check_kernel_module.py", "tests/kernel-module-gate/test_pe_gate_cases.py")) {
    $SourceFiles += Get-Item (Join-Path $RepoRoot $Name)
}
$SourceHashes = [ordered]@{}
foreach ($File in ($SourceFiles | Sort-Object FullName -Unique)) {
    $Relative = $File.FullName.Substring($RepoRoot.Length + 1).Replace("\", "/")
    $SourceHashes[$Relative] = (Get-FileHash -Algorithm SHA256 $File.FullName).Hash.ToLowerInvariant()
}
$Report.source_sha256 = $SourceHashes
function Save-Report { $Report | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $ReportDir "result.json") }
function Invoke-Step {
    param([string]$Name, [scriptblock]$Action)
    Write-Output "[GATE] $Name"
    & $Action
    if ($LASTEXITCODE -ne 0) { throw "Validation step '$Name' failed with exit code $LASTEXITCODE" }
    $Report.steps += $Name
    Save-Report
}
Save-Report
Push-Location $RepoRoot
try {
    if (-not $OnWindows -and -not $CrossCompile) { throw "Linux requires explicit -CrossCompile. Windows host validation remains separate." }
    if ($OnWindows -and $CrossCompile) { throw "Omit -CrossCompile on Windows." }
    Invoke-Step "1/6 workspace formatting" { cargo fmt --all -- --check }
    Invoke-Step "2/6 kernel formatting" { cargo fmt --manifest-path (Join-Path $RepoRoot "kernel-wddm/Cargo.toml") --all -- --check }
    Invoke-Step "3/6 workspace and Windows-target kernel Clippy" {
        cargo clippy --locked --workspace --all-targets -- -D warnings
        if ($LASTEXITCODE -ne 0) { return }
        cargo clippy --locked --manifest-path (Join-Path $RepoRoot "kernel-wddm/Cargo.toml") --target x86_64-pc-windows-msvc --release -- -D warnings
    }
    Invoke-Step "4/6 workspace tests" { cargo test --locked --workspace }
    Invoke-Step "5/6 unsigned Windows-target build and audit" {
        & (Join-Path $PSScriptRoot "build_sys.ps1") -CrossCompile:$CrossCompile -PythonCommand $PythonCommand
    }
    Invoke-Step "6/6 PE hygiene and gate self-tests" {
        & $PythonCommand (Join-Path $PSScriptRoot "check_kernel_module.py") (Join-Path $RepoRoot "target/wddm/nvdriver_wddm.sys")
        if ($LASTEXITCODE -ne 0) { return }
        & $PythonCommand (Join-Path $RepoRoot "tests/kernel-module-gate/test_pe_gate_cases.py") -v
    }
    $Report.passed = $true
    Write-Output "ALL 6/6 OFFLINE VALIDATION GATES PASSED ($($Report.mode)); Windows kernel/GPU execution unrun."
} catch {
    $Report.error = $_.Exception.Message
    throw
} finally {
    Save-Report
    Pop-Location
}
