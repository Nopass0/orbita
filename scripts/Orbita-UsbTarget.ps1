# Shared, read-only USB target identification for the Live and Setup tools.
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
