#Requires -Version 5.1
<#
.SYNOPSIS
  Просмотр съёмного носителя или запись Orbita Setup на пустую флешку FAT32.
  Без -Prepare запись невозможна. Разметка и файловая система не меняются.
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [ValidatePattern('^[A-Za-z]$')][string]$Drive,
    [switch]$Prepare
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/Orbita-UsbTarget.ps1"

function Assert-OrbitaSetupVolume {
    param($Target, [long]$Required, [string]$Identity, [string]$VolumeId)
    if ($Target.Volume.FileSystem -ne 'FAT32' -or $Required -lt 0 -or
        $Target.Volume.SizeRemaining -lt ($Required + 4MB)) {
        throw 'Нужна пустая флешка FAT32 с достаточным запасом места.'
    }
    if ($Identity -cne $Target.Identity -or $VolumeId -cne $Target.Volume.UniqueId) {
        throw 'Изменился диск или раздел. Запись прервана.'
    }
}

function Assert-OrbitaEmptyRoot {
    param([string]$Root)
    foreach ($item in Get-ChildItem -LiteralPath $Root -Force -ErrorAction Stop) {
        if (!$item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            $item.Name -notin @('System Volume Information', '$RECYCLE.BIN')) {
            throw 'Выберите пустую флешку. Для записи нельзя использовать раздел с другими данными.'
        }
    }
}

function Get-OrbitaSetupFile {
    param([string]$Path, [string]$Hash)
    $file = Get-Item -LiteralPath $Path -Force
    if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $file.Length -lt 256 -or $file.Length -gt 64MB) { throw 'Неверный размер файла EFI.' }
    $bytes = [IO.File]::ReadAllBytes($file.FullName)
    $pos = [BitConverter]::ToUInt32($bytes, 60)
    if ($bytes[0] -ne 77 -or $bytes[1] -ne 90 -or $pos -gt $bytes.Length - 94 -or
        [BitConverter]::ToUInt32($bytes, $pos) -ne 17744 -or
        [BitConverter]::ToUInt16($bytes, $pos + 4) -ne 0x8664 -or
        [BitConverter]::ToUInt16($bytes, $pos + 24) -ne 0x20b -or
        [BitConverter]::ToUInt16($bytes, $pos + 92) -ne 10) { throw 'Ожидается приложение x64 UEFI.' }
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $actual = [BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-','') }
    finally { $sha.Dispose() }
    if ($Hash -notmatch '^[0-9a-fA-F]{64}$' -or $actual -ne $Hash) {
        throw "Контрольная сумма $($file.Name) не совпала."
    }
    return [pscustomobject]@{ Data = $bytes; Hash = $actual; Name = $file.Name }
}

function Get-OrbitaSetupKit {
    param([string]$Source)
    $lines = [IO.File]::ReadAllLines((Join-Path $Source 'SHA256SUMS'))
    $kit = @{}
    foreach ($name in 'DEMO.EFI', 'SYSTEM.EFI', 'BOOTX64.EFI') {
        $pattern = '^[0-9a-fA-F]{64}  ' + [regex]::Escape($name) + '$'
        $entry = @($lines | Where-Object { $_ -cmatch $pattern })
        if ($entry.Count -ne 1) { throw "Нужна одна контрольная сумма для $name." }
        $kit[$name] = Get-OrbitaSetupFile (Join-Path $Source $name) $entry[0].Substring(0, 64)
    }
    $loader = $kit['BOOTX64.EFI'].Data
    $text = [Text.Encoding]::ASCII.GetString($loader)
    $magic = 'OrbitaSetup-v1' + [char]0 + [char]0
    $from = 0
    while ($from -le $loader.Length - 88) {
        $offset = $text.IndexOf($magic, $from, [StringComparison]::Ordinal)
        if ($offset -lt 0 -or $offset -gt $loader.Length - 88) { break }
        $from = $offset + 1
        $offset += 16
        $ok = $true
        foreach ($name in 'DEMO.EFI', 'SYSTEM.EFI') {
            $hash = [BitConverter]::ToString($loader, $offset + 4, 32).Replace('-','')
            if ($hash -ne $kit[$name].Hash -or
                [BitConverter]::ToUInt32($loader, $offset) -ne $kit[$name].Data.Length) {
                $ok = $false
            }
            $offset += 36
        }
        if ($ok) { return $kit }
    }
    throw 'Образы не принадлежат этому установщику. Распакуйте комплект целиком.'
}

function Write-OrbitaSetupFile {
    param([string]$Path, $Entry)
    $stream = [IO.File]::Open($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try {
        $stream.Write($Entry.Data, 0, $Entry.Data.Length)
        $stream.Flush($true)
    } finally {
        $stream.Dispose()
    }
    $copy = Get-OrbitaSetupFile $Path $Entry.Hash
    if ($copy.Data.Length -ne $Entry.Data.Length) { throw 'Ошибка проверки размера на USB.' }
}

function Write-OrbitaSetupKit {
    param([string]$Root, [hashtable]$Kit, [scriptblock]$Recheck)
    & $Recheck
    Assert-OrbitaEmptyRoot $Root
    foreach ($name in 'DEMO.EFI', 'SYSTEM.EFI') {
        & $Recheck
        Write-OrbitaSetupFile (Join-Path $Root $name) $Kit[$name]
    }
    & $Recheck
    $efi = Join-Path $Root 'EFI'
    if (Test-Path -LiteralPath $efi) { throw 'Каталог EFI уже существует.' }
    $boot = Join-Path $efi 'BOOT'
    [IO.Directory]::CreateDirectory($boot) | Out-Null
    & $Recheck
    $staging = Join-Path $boot 'ORBITA.TMP'
    Write-OrbitaSetupFile $staging $Kit['BOOTX64.EFI']
    & $Recheck
    # Give the firmware a bootable path only after verifying all three files.
    [IO.File]::Move($staging, (Join-Path $boot 'BOOTX64.EFI'))
}

# Tests load the pure guards and use temporary directories exclusively.
if ($MyInvocation.InvocationName -eq '.') { return }
if (!$Drive) {
    if ($Prepare) { throw 'Укажите букву флешки через -Drive.' }
    Get-Volume | Where-Object { $_.DriveType -eq 'Removable' } |
        Select-Object DriveLetter, FileSystemLabel, FileSystem, Size, SizeRemaining
    return
}
$letter = [char]$Drive.ToUpperInvariant()
$root = "{0}:\" -f $letter
$target = Get-OrbitaUsbTarget $letter
$target.Disk | Format-List Number, FriendlyName, SerialNumber, BusType, Size
$target.Volume | Format-List DriveLetter, FileSystemLabel, FileSystem, Size, SizeRemaining
if (!$Prepare) { Write-Host 'Только просмотр. Изменений нет.'; return }
if ([IO.Path]::GetPathRoot($PSScriptRoot) -eq $root) { throw 'Распакуйте установщик на другой диск.' }
$kit = Get-OrbitaSetupKit $PSScriptRoot
$required = [long]0
foreach ($file in $kit.Values) { $required += $file.Data.Length }
$identity = $target.Identity
$volumeId = $target.Volume.UniqueId
Assert-OrbitaSetupVolume $target $required $identity $volumeId
Assert-OrbitaEmptyRoot $root
$serial = $target.Disk.SerialNumber.Trim()
if (!$PSCmdlet.ShouldProcess("$letter $($target.Disk.FriendlyName) $serial", 'Записать Orbita Setup')) { return }
$confirm = "SETUP $letter $serial"
if ((Read-Host "Для записи введите $confirm") -cne $confirm) { throw 'Запись отменена.' }
Write-OrbitaSetupKit $root $kit {
    Assert-OrbitaSetupVolume (Get-OrbitaUsbTarget $letter) 0 $identity $volumeId
}
Write-Host 'Установщик проверен. Безопасно извлеките флешку. В меню UEFI выберите разовую загрузку с неё.'
