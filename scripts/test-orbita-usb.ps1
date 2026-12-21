# Offline. No storage cmdlet is called.
. "$PSScriptRoot/Orbita-USB.ps1"
$disk = @{Number=9; BusType='USB'; IsBoot=$false; IsSystem=$false; IsOffline=$false
    IsReadOnly=$false; PartitionStyle='GPT'; NumberOfPartitions=1; SerialNumber='UNIT'
    UniqueId='D9'; Size=4GB}
$p = @{DiskNumber=9; DriveLetter='E'; IsSystem=$false; IsBoot=$false; IsReadOnly=$false
    IsOffline=$false; IsHidden=$false; Size=3GB; Offset=1MB
    GptType='{ebd0a0a2-b9e5-4433-87c0-68b6b72699c7}'}
$v = @{DriveLetter='E'; UniqueId='V9'; DriveType='Removable'}
$hw = @{Index=9; MediaType='Removable Media'}
if (!(Assert-OrbitaUsbTarget $disk $p $v $hw 'E')) {throw 'Valid fixture failed'}
$cases = 1
foreach ($pair in @(
    @($disk, 'BusType', 'SATA'), @($disk,'BusType','NVMe'), @($disk,'IsBoot',$true),
    @($disk,'IsSystem',$true), @($disk,'SerialNumber',''), @($disk,'UniqueId',''),
    @($disk,'NumberOfPartitions',2), @($p,'IsSystem',$true), @($p,'Size',128GB),
    @($p,'DriveLetter','D'), @($v,'DriveType','Fixed'), @($hw,'Index',0),
    @($p,'GptType','EFI'), @($hw,'MediaType','Fixed Hard Disk')
)) {
    $table, $field, $invalid = $pair
    $value = $table[$field]
    $table[$field]=$invalid
    $refused=$false
    try { $null = Assert-OrbitaUsbTarget $disk $p $v $hw 'E' } catch { $refused=$true }
    if (!$refused) {throw "Expected rejection of $field=$invalid"}
    $table[$field]=$value
    $cases++
}
$bytes=New-Object byte[] 512
$bytes[0]=77; $bytes[1]=90; $bytes[60]=128; $bytes[128]=80; $bytes[129]=69
$bytes[132]=100; $bytes[133]=134; $bytes[152]=11; $bytes[153]=2; $bytes[220]=10
[Text.Encoding]::ASCII.GetBytes('Orbita OS: live USB (RAM-only; storage drivers disabled, changes are not saved)').CopyTo($bytes,300)
function Get-TestDigest([byte[]]$Data) {
    $sha=[Security.Cryptography.SHA256]::Create()
    try { [BitConverter]::ToString($sha.ComputeHash($Data)).Replace('-','') }
    finally { $sha.Dispose() }
}
Test-OrbitaLiveLoader $bytes (Get-TestDigest $bytes)
foreach ($mode in 'checksum','production') {
    $bad='0'*64
    if ($mode -eq 'production') {$bytes[300]=0; $bad=Get-TestDigest $bytes}
    $refused=$false
    try {Test-OrbitaLiveLoader $bytes $bad} catch {$refused=$true}
    if (!$refused) {throw "Expected rejection of $mode"}
}
Write-Host "$cases storage guard cases and 3 EFI checks passed."
