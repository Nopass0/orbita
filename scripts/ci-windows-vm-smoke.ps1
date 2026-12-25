# Run only on a disposable Windows host. QEMU and firmware come from the
# caller's verified installation; this script does not download anything.
param(
    [Parameter(Mandatory)]
    [string] $QemuRoot
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Assert-LastExit([string] $Stage, [int] $Code) {
    if ($Code -ne 0) { throw "$Stage exited $Code" }
}

if (!$IsWindows) { throw 'This smoke requires Windows and cmd.exe' }
if (!$env:RUNNER_TEMP) { throw 'RUNNER_TEMP is required for isolated session files' }
if ((Get-Location).Path -notmatch ' ') { throw 'Checkout path must contain a space' }

$env:QEMU_BIN = Join-Path $QemuRoot 'qemu-system-x86_64.exe'
$env:QEMU_DATA = Join-Path $QemuRoot 'share'
$env:ORBITA_VM_OVMF_CODE = Join-Path $env:QEMU_DATA 'edk2-x86_64-code.fd'
$env:ORBITA_VM_OVMF_VARS = Join-Path $env:QEMU_DATA 'edk2-i386-vars.fd'
foreach ($path in @($env:QEMU_BIN, $env:ORBITA_VM_OVMF_CODE, $env:ORBITA_VM_OVMF_VARS)) {
    if (!(Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing verified QEMU input: $path" }
}
$qemuVersion = & $env:QEMU_BIN --version
Assert-LastExit 'QEMU version probe' $LASTEXITCODE
if ($qemuVersion[0] -notmatch '^QEMU emulator version 11\.1\.0(?:\s|$)') {
    throw "Unexpected QEMU version: $qemuVersion"
}
Write-Host $qemuVersion[0]

Remove-Item Env:PYTHON -ErrorAction SilentlyContinue
& py -3 --version
Assert-LastExit 'Python launcher probe' $LASTEXITCODE
$env:ORBITA_CC = (Get-Command clang.exe -CommandType Application -ErrorAction Stop).Source

# Use the real user-facing app-pack command, not an equivalent PowerShell build.
& cmd.exe /d /c 'call scripts\dm-build.cmd apps'
Assert-LastExit 'dm-build.cmd apps' $LASTEXITCODE
& cargo kernel --locked
Assert-LastExit 'Orbita EFI build' $LASTEXITCODE
# Keep Cargo/compiler temporary files outside the VM-only session root.
& cargo build --locked -p orbita-vm
Assert-LastExit 'Orbita VM build' $LASTEXITCODE
$vmExe = Join-Path (Get-Location).Path 'target/debug/orbita-vm.exe'
if (!(Test-Path -LiteralPath $vmExe -PathType Leaf)) { throw 'Orbita VM executable missing after build' }
& git diff --exit-code -- ':(glob)**/Cargo.lock' Cargo.lock
Assert-LastExit 'Lockfile comparison' $LASTEXITCODE

$inputs = @(
    (Join-Path (Get-Location).Path 'target/x86_64-orbita-uefi/release/orbita-kernel.efi'),
    (Join-Path (Get-Location).Path 'target/orbita-pkg.img'),
    $env:ORBITA_VM_OVMF_CODE, $env:ORBITA_VM_OVMF_VARS
)
$sha = @{}
foreach ($path in $inputs) {
    $sha[$path] = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
}

# Keep the writable session out of the checkout, with a space in that path too.
$session = Join-Path $env:RUNNER_TEMP ("Orbita VM sessions " + [guid]::NewGuid())
$null = New-Item -ItemType Directory -Path $session
$oldTemp, $oldTmp = $env:TEMP, $env:TMP
try {
    $env:TEMP = $session
    $env:TMP = $session
    $proof = & $vmExe run qemu 2 384 16 --smoke
    $code = $LASTEXITCODE
    $proof | Write-Host
    Assert-LastExit 'Orbita VM reference smoke' $code
    if (@($proof -match '^backend=reference-qemu-tcg vcpus=2 ram_mib=384 disk_bytes=16777216$').Count -ne 1) {
        throw 'Expected one TCG backend marker'
    }
    if (@($proof -match '^guest confirmed: .*gui first frame \(software\)').Count -ne 1) {
        throw 'Expected one guest first-frame marker'
    }
    foreach ($path in $inputs) {
        if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $sha[$path]) {
            throw "Smoke changed input: $path"
        }
    }
    Write-Host 'VM inputs unchanged: kernel, packages, firmware'
    $remaining = @(Get-ChildItem -LiteralPath $session -Name -Force)
    if ($remaining.Count -ne 0) {
        $remaining | Select-Object -First 8 | ForEach-Object {
            Write-Warning ('Remaining VM entry: ' + ($_ -replace '[^\x20-\x7e]', '?'))
        }
        throw "VM session files were not reclaimed ($($remaining.Count) entries)"
    }
    Write-Host 'VM temporary session root is empty'
} finally {
    $env:TEMP, $env:TMP = $oldTemp, $oldTmp
    # Keep a failed test's leftover session intact on the temporary runner.
    if (!(Get-ChildItem -LiteralPath $session -Force)) {
        Remove-Item -LiteralPath $session
    }
}

# Exercise the WHP host code in this checkout (including the space in the
# path). Hosted runners do not normally expose nested virtualization.
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$tree = & cargo tree --locked -p orbita-vm --features window --prefix none
Assert-LastExit 'VM hardware dependency graph' $LASTEXITCODE
if (@($tree -match '^(unicorn-engine(-sys)?|bindgen|clang-sys|cmake) v').Count -ne 0) {
    throw 'The WHP window unexpectedly requires the software CPU toolchain'
}
& cargo test --locked -p orbita-vm --features window --bin orbita-vm
Assert-LastExit 'VM window and WHP unit tests' $LASTEXITCODE
& cargo check --locked -p orbita-vm --features machine --bin orbita-vm
Assert-LastExit 'VM terminal with WHP' $LASTEXITCODE
foreach ($suite in @('test_vm_software.py', 'test_qemu_bundle.py')) {
    & py -3 -B (Join-Path 'scripts' $suite)
    Assert-LastExit $suite $LASTEXITCODE
}
