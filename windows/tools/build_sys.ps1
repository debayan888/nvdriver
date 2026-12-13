# Build and audit an UNSIGNED no_std x64 Windows kernel image. Never install it.
param(
    [switch]$Release = $true,
    [switch]$CrossCompile,
    [string]$PythonCommand = ""
)
$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$OnWindows = [Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT
if (-not $Release) { throw "Only the release kernel configuration is validated." }
if (-not $PythonCommand) { $PythonCommand = if ($OnWindows) { "python" } else { "python3" } }

if ($CrossCompile) {
    if ($OnWindows) { throw "-CrossCompile selects the Linux host builder; omit it on Windows." }
    & $PythonCommand (Join-Path $PSScriptRoot "build_sys.py")
    if ($LASTEXITCODE -ne 0) { throw "Linux cross-build/audit failed with exit code $LASTEXITCODE" }
    return
}
if (-not $OnWindows) { throw "On Linux use -CrossCompile explicitly; native Windows validation has not run." }

$KmdDir = Join-Path $RepoRoot "kernel-wddm"
$OutDir = Join-Path $RepoRoot "target/wddm"
$OutSys = Join-Path $OutDir "nvdriver_wddm.sys"
$Target = "x86_64-pc-windows-msvc"
$SavedFlags = $env:RUSTFLAGS
$SavedEncodedFlags = $env:CARGO_ENCODED_RUSTFLAGS
$SavedTargetDir = $env:CARGO_TARGET_DIR
$env:RUSTFLAGS = "-C target-feature=-avx,-avx2,-fma -C link-arg=/DEBUG:NONE"
$env:CARGO_ENCODED_RUSTFLAGS = $null
$env:CARGO_TARGET_DIR = Join-Path $KmdDir "target"
Push-Location $RepoRoot
try {
    cargo build --locked --release --manifest-path (Join-Path $KmdDir "Cargo.toml") --target $Target
    if ($LASTEXITCODE -ne 0) { throw "Kernel build failed with exit code $LASTEXITCODE" }
    $BuiltDll = Join-Path $KmdDir "target/$Target/release/nvdriver_wddm.dll"
    if (-not (Test-Path $BuiltDll -PathType Leaf)) { throw "Missing compiled image: $BuiltDll" }
    $AuditText = & $PythonCommand (Join-Path $PSScriptRoot "check_kernel_module.py") $BuiltDll
    if ($LASTEXITCODE -ne 0) { throw "Kernel image audit failed: $AuditText" }
    $Audit = ($AuditText -join "`n") | ConvertFrom-Json
    if ($Audit.passed -ne $true) { throw "Kernel image audit did not pass." }
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    Copy-Item -Force $BuiltDll $OutSys
    $Audit.path = "target/wddm/nvdriver_wddm.sys"
    $Audit | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $OutDir "pe-audit.json")
    $Hash = (Get-FileHash -Algorithm SHA256 $OutSys).Hash.ToLowerInvariant()
    [ordered]@{
        artifact = "nvdriver_wddm.sys"; sha256 = $Hash; target = $Target
        signed = $false; validation = "Windows host build and PE hygiene; kernel/GPU execution unrun"
        rtx4050_live_gsp = "not implemented"
    } | ConvertTo-Json | Set-Content (Join-Path $OutDir "build-manifest.json")
    Write-Output "Built UNSIGNED development image: $OutSys ($((Get-Item $OutSys).Length) bytes, SHA-256 $Hash)"
    Write-Output "Ada live startup is incomplete. This is not an installable working GPU release."
} finally {
    Pop-Location
    $env:RUSTFLAGS = $SavedFlags
    $env:CARGO_ENCODED_RUSTFLAGS = $SavedEncodedFlags
    $env:CARGO_TARGET_DIR = $SavedTargetDir
}
