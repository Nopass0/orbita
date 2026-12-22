#Requires -Version 5.1
<#
.SYNOPSIS
  Preview a removable USB volume or prepare it for an x64 UEFI Live boot.
  The default mode never writes. -Format requires an explicit confirmation.
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [ValidatePattern('^[A-Za-z]$')][string]$Drive,
    [ValidateRange(4,1024)][int]$ProfileMiB,
    [switch]$Format
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Assert-OrbitaUsbTarget {
    param($Disk, $Partition, $Volume, $Hardware, [char]$Letter)
    if ($Letter -eq 'C' -or "$Letter" + ':' -eq $env:SystemDrive -or
        $Disk.BusType -ne 'USB' -or $Volume.DriveType -ne 'Removable' -or
        $Disk.LogicalSectorSize -ne 512 -or $Disk.Size -ge 2TB -or
        $Hardware.MediaType -notmatch 'Removable' -or $Hardware.Index -ne $Disk.Number -or
        $Disk.Number -ne $Partition.DiskNumber -or $Partition.DriveLetter -ne $Letter -or
        $Volume.DriveLetter -ne $Letter -or $Disk.NumberOfPartitions -ne 1 -or
        $Disk.PartitionStyle -notin @('GPT', 'MBR') -or
        $Disk.IsSystem -or $Disk.IsBoot -or $Disk.IsReadOnly -or $Disk.IsOffline -or
        $Partition.IsBoot -or $Partition.IsSystem -or $Partition.IsReadOnly -or
        $Partition.IsHidden -or $Partition.IsOffline -or
        $Partition.Size -lt 128MB -or $Partition.Size -gt 32GB -or
        [string]::IsNullOrWhiteSpace($Disk.UniqueId) -or
        [string]::IsNullOrWhiteSpace($Disk.SerialNumber) -or
        [string]::IsNullOrWhiteSpace($Volume.UniqueId)) {
        throw 'Нужна съёмная USB-флешка с сектором 512 байт и одним обычным разделом 128 МиБ – 32 ГиБ. Системные и неопределённые устройства исключены.'
    }
    if (($Disk.PartitionStyle -eq 'GPT' -and
         $Partition.GptType -ne '{ebd0a0a2-b9e5-4433-87c0-68b6b72699c7}') -or
        ($Disk.PartitionStyle -eq 'MBR' -and [int]$Partition.MbrType -notin @(6,7,11,12,14))) {
        throw 'Служебные разделы и неизвестные типы запрещены.'
    }
    return "$($Disk.Number)|$($Disk.UniqueId)|$($Disk.SerialNumber)|$($Disk.Size)|$($Partition.Offset)|$($Partition.Size)"
}

function Get-OrbitaUsbTarget {
    param([char]$Letter)
    $p = Get-Partition -DriveLetter $Letter
    $d = Get-Disk -Number $p.DiskNumber
    $v = Get-Volume -Partition $p
    $hw = Get-CimInstance -ClassName Win32_DiskDrive -Filter ("Index = {0}" -f [int]$d.Number)
    $key = Assert-OrbitaUsbTarget $d $p $v $hw $Letter
    if (@(Get-Disk | Where-Object { $_.UniqueId -eq $d.UniqueId }).Count -ne 1) {
        throw 'Неоднозначный идентификатор диска.'
    }
    if (Get-CimInstance -ClassName Win32_PageFileUsage | Where-Object { $_.Name -like ("{0}:*" -f $Letter) }) {
        throw 'На устройстве находится файл подкачки.'
    }
    [pscustomobject]@{ Identity = $key; Disk = $d; Volume = $v; Partition = $p }
}

function Test-OrbitaLiveLoader {
    param([byte[]]$Bytes, [string]$Hash)
    if ($Bytes.Length -lt 256 -or $Bytes.Length -gt 56MB -or $Bytes[0] -ne 77 -or $Bytes[1] -ne 90) {
        throw 'Повреждённый образ EFI.'
    }
    $pos = [BitConverter]::ToUInt32($Bytes, 60)
    if ($pos -gt $Bytes.Length - 94 -or [BitConverter]::ToUInt32($Bytes,$pos) -ne 17744 -or
        [BitConverter]::ToUInt16($Bytes,$pos + 4) -ne 0x8664 -or
        [BitConverter]::ToUInt16($Bytes,$pos + 24) -ne 0x20b -or
        [BitConverter]::ToUInt16($Bytes,$pos + 92) -ne 10 -or
        ![Text.Encoding]::ASCII.GetString($Bytes).Contains('Orbita OS: live USB (internal storage disabled; verified USB profile only)')) {
        throw 'Допускается только сборка Orbita Live x64 для UEFI.'
    }
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $actual = [BitConverter]::ToString($sha.ComputeHash($Bytes)).Replace('-','') }
    finally { $sha.Dispose() }
    if ($Hash -notmatch '^[a-fA-F0-9]{64}$' -or $Hash -ne $actual) { throw 'Ошибка проверки SHA-256.' }
}

# Input is the available space on a newly prepared volume. A requested
# size is exact. Automatic sizing can use less space on a small stick.
function Resolve-OrbitaProfileBytes {
    param([long]$AvailableBytes, [long]$LoaderBytes, [int]$RequestedMiB = 0)
    if ($AvailableBytes -lt 1 -or $LoaderBytes -lt 1 -or $LoaderBytes -gt 56MB -or
        ($RequestedMiB -ne 0 -and ($RequestedMiB -lt 4 -or $RequestedMiB -gt 1024))) {
        throw 'Некорректные параметры размера профиля.'
    }
    $room = [Math]::Floor(($AvailableBytes - $LoaderBytes - 8MB) / 1MB)
    if ($room -lt 4 -or $RequestedMiB -gt $room) {
        throw 'Недостаточно места для выбранного ORBITA.DAT и загрузчика.'
    }
    if ($RequestedMiB -eq 0) { $RequestedMiB = [int][Math]::Min(256.0, $room) }
    return [uint32]($RequestedMiB * 1MB)
}

function New-OrbitaProfileHeader {
    param([uint32]$Size, [guid]$Installation)
    if ($Size -lt 4MB -or $Size -gt 1024MB -or ($Size % 1MB) -ne 0 -or $Installation -eq [guid]::Empty) {
        throw 'Неверный размер или идентификатор файла данных.'
    }
    $header = [byte[]]::new(512)
    [Text.Encoding]::ASCII.GetBytes('ORBITA-PERSIST-1').CopyTo($header, 0)
    $Installation.ToByteArray().CopyTo($header, 16)
    [BitConverter]::GetBytes($Size).CopyTo($header, 32)
    [BitConverter]::GetBytes([uint32]([uint32]::MaxValue - $Size)).CopyTo($header, 36)
    return ,$header
}

# Dot sourcing exposes the pure guards for tests without enumerating any drives.
if ($MyInvocation.InvocationName -eq '.') { return }
if (!$Drive) {
    if ($Format) { throw 'Укажите одну букву диска через -Drive.' }
    Get-Volume | Where-Object { $_.DriveType -eq 'Removable' } |
        Select-Object DriveLetter, FileSystemLabel, FileSystem, Size
    Write-Host 'Просмотр: .\Orbita-USB.ps1 -Drive E. Замените E буквой флешки.'
    return
}
$letter = [char]$Drive.ToUpperInvariant()
$target = Get-OrbitaUsbTarget $letter
$target.Disk | Format-List Number, FriendlyName, SerialNumber, BusType, Size
$target.Volume | Format-List DriveLetter, FileSystemLabel, FileSystem, Size, SizeRemaining
if (!$Format) { Write-Host 'Режим просмотра. Изменений нет.'; return }
$source = Join-Path $PSScriptRoot 'BOOTX64.EFI'
$hash = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'BOOTX64.sha256')).Trim()
$bytes = [IO.File]::ReadAllBytes($source)
Test-OrbitaLiveLoader $bytes $hash
if ([IO.Path]::GetPathRoot($source) -eq ("{0}:\" -f $letter)) { throw 'Запускайте утилиту с другого диска.' }
# Reject an impossible explicit size before prompting for a destructive
# format. Keep a conservative FAT allowance even for very small partitions.
$estimatedFree = [long][Math]::Floor($target.Partition.Size * 0.98)
$planned = Resolve-OrbitaProfileBytes $estimatedFree $bytes.Length $ProfileMiB
Write-Host ("ORBITA.DAT {0} МиБ. Банк для данных до {1} байт с учётом формата снимка." -f ($planned / 1MB), ($planned / 2 - 1024))
$description = "$letter $($target.Disk.FriendlyName) $($target.Disk.SerialNumber)"
if (!$PSCmdlet.ShouldProcess($description, 'Стереть содержимое раздела, создать FAT32 и скопировать Orbita Live')) { return }
$id = [Security.Principal.WindowsIdentity]::GetCurrent()
if (!([Security.Principal.WindowsPrincipal]$id).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Для форматирования запустите PowerShell от имени администратора.'
}
$phrase = "ERASE $letter $($target.Disk.SerialNumber.Trim())"
Write-Warning 'Все данные на выбранной флешке будут удалены. Не отключайте её во время записи.'
if ((Read-Host "Для продолжения введите $phrase") -cne $phrase) { throw 'Операция отменена.' }
$again = Get-OrbitaUsbTarget $letter
if ($again.Identity -cne $target.Identity -or $again.Volume.UniqueId -cne $target.Volume.UniqueId) {
    throw 'Подключённое устройство изменилось.'
}
Format-Volume -Partition $again.Partition -FileSystem FAT32 -NewFileSystemLabel ORBITALIVE -Confirm:$false | Out-Null
$ready = Get-OrbitaUsbTarget $letter
if ($ready.Identity -cne $target.Identity -or $ready.Volume.FileSystem -ne 'FAT32' -or
    $ready.Volume.FileSystemLabel -ne 'ORBITALIVE') { throw 'Невозможно подтвердить целевой том после форматирования.' }
# Use the confirmed volume GUID, never a reassignable drive letter.
$root = [string]$ready.Volume.Path
if ($root -notmatch '^\\\\\?\\Volume\{[0-9a-fA-F-]{36}\}\\$') { throw 'Нет однозначного пути тома.' }
$size = Resolve-OrbitaProfileBytes $ready.Volume.SizeRemaining $bytes.Length $ProfileMiB
$header = New-OrbitaProfileHeader $size ([guid]::NewGuid())
# Reserve a contiguous file before copying the EFI. CreateNew cannot overwrite
# a previous installation. Allocate sequentially and publish the marker last.
$stream = [IO.File]::Open(($root + 'ORBITA.DAT'), [IO.FileMode]::CreateNew,
                          [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
try {
    $chunk = [byte[]]::new(1MB)
    for ($i = 0; $i -lt $size; $i += $chunk.Length) { $stream.Write($chunk,0,$chunk.Length) }
    $stream.Flush($true)
    $stream.Position = 0
    $stream.Write($header,0,512)
    $stream.Flush($true)
    $stream.Position = 0
    $back = [byte[]]::new(512)
    if ($stream.Length -ne $size -or $stream.Read($back,0,512) -ne 512 -or
        [Convert]::ToBase64String($header) -cne [Convert]::ToBase64String($back)) {
        throw 'Не удалось проверить файл данных на USB.'
    }
} finally { $stream.Dispose() }
$folder = $root + 'EFI\BOOT'
[IO.Directory]::CreateDirectory($folder) | Out-Null
$file = $folder + '\BOOTX64.EFI'
[IO.File]::WriteAllBytes($file,$bytes)
Test-OrbitaLiveLoader ([IO.File]::ReadAllBytes($file)) $hash
Write-Host 'Orbita Live записана. Извлеките флешку безопасно и выберите её в разовом меню UEFI.'
Write-Host ("Файл профиля {0} МиБ. Два банка по {1} байт данных." -f ($size / 1MB), ($size / 2 - 1024))
Write-Host 'После загрузки проверьте usb status. При RAM only изменения не сохраняются.'
