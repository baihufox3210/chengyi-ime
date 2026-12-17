[CmdletBinding()]
param([ValidateSet('Add', 'Remove')][string]$Action = 'Add')

$ErrorActionPreference = 'Stop'
$tip = '0404:{1FC34C90-3112-45ED-9E84-DD4B5059E886}{261469A0-B4F8-4619-B775-63AD3D3657E8}'
Add-Type -Namespace Chengyi -Name Input -MemberDefinition @'
[DllImport("input.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern bool InstallLayoutOrTip(string list, uint flags);
'@
$flags = if ($Action -eq 'Remove') { 1 } else { 0 }
if (![Chengyi.Input]::InstallLayoutOrTip($tip, $flags)) {
    throw "InstallLayoutOrTip failed ($([Runtime.InteropServices.Marshal]::GetLastWin32Error()))"
}
