# Temporary files only. Do not enumerate, format or inspect any real disk.
. "$PSScriptRoot/Orbita-Setup-USB.ps1"

function Assert-OrbitaRejected([string]$Label, [scriptblock]$Call) {
    try { & $Call | Out-Null }
    catch { return }
    throw "Allowed invalid input: $Label"
}

$testVolume = [pscustomobject]@{FileSystem='FAT32'; UniqueId='v1'; SizeRemaining=100MB}
$candidate = [pscustomobject]@{Volume=$testVolume; Identity='d1'}
Assert-OrbitaSetupVolume $candidate 80MB d1 v1
Assert-OrbitaRejected 'replaced disk' { Assert-OrbitaSetupVolume $candidate 80MB d2 v1 }
Assert-OrbitaRejected 'replaced partition' { Assert-OrbitaSetupVolume $candidate 80MB d1 v2 }
Assert-OrbitaRejected 'no space' { Assert-OrbitaSetupVolume $candidate 100MB d1 v1 }
$testVolume.FileSystem = 'NTFS'
Assert-OrbitaRejected 'NTFS' { Assert-OrbitaSetupVolume $candidate 80MB d1 v1 }

function New-OrbitaTestEfi([byte]$Tag) {
    $bytes = [byte[]]::new(512)
    $bytes[0] = 77
    $bytes[1] = 90
    $bytes[60] = 128
    $bytes[128] = 80
    $bytes[129] = 69
    $bytes[132] = 100
    $bytes[133] = 134
    $bytes[152] = 11
    $bytes[153] = 2
    $bytes[220] = 10
    $bytes[240] = $Tag
    return ,$bytes
}
function Set-OrbitaTestSums($Source) {
    $sums = foreach ($name in 'BOOTX64.EFI', 'DEMO.EFI', 'SYSTEM.EFI') {
        $hash = (Get-FileHash -LiteralPath (Join-Path $Source $name) -Algorithm SHA256).Hash
        "$hash  $name"
    }
    [IO.File]::WriteAllLines((Join-Path $Source 'SHA256SUMS'), [string[]]$sums)
}

$tree = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString('N'))
$sourceDir = Join-Path $tree 'release'
$outputDir = Join-Path $tree 'empty'
$cancelDir = Join-Path $tree 'cancel'
try {
    foreach ($dir in $sourceDir, $outputDir, $cancelDir) {
        [IO.Directory]::CreateDirectory($dir) | Out-Null
    }
    $loader = New-OrbitaTestEfi 1
    [Text.Encoding]::ASCII.GetBytes('OrbitaSetup-v1').CopyTo($loader, 300)
    $cursor = 316
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        foreach ($name in 'DEMO.EFI', 'SYSTEM.EFI') {
            $data = New-OrbitaTestEfi $name.Length
            [IO.File]::WriteAllBytes((Join-Path $sourceDir $name), $data)
            [BitConverter]::GetBytes([uint32]$data.Length).CopyTo($loader, $cursor)
            $sha.ComputeHash($data).CopyTo($loader, $cursor + 4)
            $cursor += 36
        }
    } finally { $sha.Dispose() }
    $bootFile = Join-Path $sourceDir 'BOOTX64.EFI'
    [IO.File]::WriteAllBytes($bootFile, $loader)
    Set-OrbitaTestSums $sourceDir
    $testKit = Get-OrbitaSetupKit $sourceDir
    Write-OrbitaSetupKit $outputDir $testKit {}
    $boot = Join-Path $outputDir 'EFI/BOOT/BOOTX64.EFI'
    if ((Get-FileHash $boot).Hash -ne $testKit['BOOTX64.EFI'].Hash) { throw 'Loader changed' }
    foreach ($name in 'DEMO.EFI', 'SYSTEM.EFI') {
        if ((Get-FileHash (Join-Path $outputDir $name)).Hash -ne $testKit[$name].Hash) {
            throw "Payload changed: $name"
        }
    }
    Assert-OrbitaRejected 'used stick' { Write-OrbitaSetupKit $outputDir $testKit {} }
    Assert-OrbitaRejected 'replace existing file' { Write-OrbitaSetupFile $boot $testKit['DEMO.EFI'] }
    if ((Get-FileHash $boot).Hash -ne $testKit['BOOTX64.EFI'].Hash) { throw 'Loader overwritten' }
    $counter = @{Value=0}
    Assert-OrbitaRejected 'unplug before publication' {
        Write-OrbitaSetupKit $cancelDir $testKit {
            $counter.Value++
            if ($counter.Value -eq 6) { throw 'Device changed' }
        }
    }
    if ($counter.Value -ne 6 -or (Test-Path (Join-Path $cancelDir 'EFI/BOOT/BOOTX64.EFI'))) {
        throw 'Partial kit was published'
    }
    $loader[352] = 10
    [IO.File]::WriteAllBytes($bootFile, $loader)
    Assert-OrbitaRejected 'modified loader' { Get-OrbitaSetupKit $sourceDir }
    Set-OrbitaTestSums $sourceDir
    Assert-OrbitaRejected 'different manifests with valid checksums' { Get-OrbitaSetupKit $sourceDir }
    $loader[220] = 0
    [IO.File]::WriteAllBytes($bootFile, $loader)
    Set-OrbitaTestSums $sourceDir
    Assert-OrbitaRejected 'non-UEFI image' { Get-OrbitaSetupKit $sourceDir }
    Write-Host 'SETUP_USB_GUARDS_PASS'
} finally {
    if (Test-Path -LiteralPath $tree) { [IO.Directory]::Delete($tree, $true) }
}
