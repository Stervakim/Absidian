# One fresh, local, owner-only capsule per invocation. Run non-elevated in PowerShell 7.
[CmdletBinding()]
param(
    [string]$Exe = (Join-Path $PSScriptRoot "stable620.exe"),
    [ValidateSet('describe','run')][string]$Mode = 'describe',
    [string]$Core = (Join-Path $PSScriptRoot "..\D3D12\D3D12Core.dll"),
    [string]$Lib = (Join-Path $PSScriptRoot "..\ntc\sdk\libntc.dll"),
    [switch]$StageOnly
)
$ErrorActionPreference = 'Stop'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
if ([Security.Principal.WindowsPrincipal]::new($identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'The DX12 lab needs a non-elevated session.'
}
$dir = Join-Path $PSScriptRoot ("probe-" + [guid]::NewGuid().ToString('N'))
$files = @(
    @($Exe,'abcent-stable620-engineering.exe',$null),
    @($Core,'D3D12\D3D12Core.dll','70A6D47D335B4A15180544C01A35B84474522A369DC582D85FE057313A3AEAA0'),
    @($Lib,'libntc.dll','52FFC8A52966F2DDAC32AAE8FACC6D70AA06852524C588B93275C84ACC81189E'),
    @("$PSScriptRoot\fixture5\original.bc4",'original.bc4','937DD024A16E907FDCE81D1FAFFB5B6781796CE32627FE9AF9F96F6198840AA3'),
    @("$PSScriptRoot\fixture5\roughness.ntc",'roughness.ntc','B6060E2EF5EA7EF3BA282F50A935CC7FD2A3A60818CE1C01E656C1A84B07BCFF')
)
$policy = [Security.AccessControl.DirectorySecurity]::new()
$policy.SetOwner($identity.User)
$policy.SetAccessRuleProtection($true,$false)
$policy.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($identity.User,'FullControl','ContainerInherit,ObjectInherit','None','Allow'))
foreach ($where in @($dir,"$dir\D3D12","$dir\empty-cwd")) {
    if (Test-Path -LiteralPath $where) { throw 'Scope already exists' }
    [IO.FileSystemAclExtensions]::Create([IO.DirectoryInfo]::new($where),$policy)
    $d = Get-Acl -LiteralPath $where
    if (!$d.AreAccessRulesProtected -or $d.Access.Count -ne 1 -or $d.Access[0].IsInherited -or
        $d.GetOwner([Security.Principal.SecurityIdentifier]) -ne $identity.User -or
        $d.Access[0].IdentityReference.Translate([Security.Principal.SecurityIdentifier]) -ne $identity.User -or
        [int]$d.Access[0].FileSystemRights -ne 0x1f01ff) {throw 'Expected owner-only directory'}
}
foreach ($f in $files) {
    $out = Join-Path $dir $f[1]
    [IO.File]::Copy((Get-Item -LiteralPath $f[0]).FullName,$out)
    if ($f[2] -and (Get-FileHash -LiteralPath $out).Hash -ne $f[2]) {throw "Hash check failed for $out"}
}
Write-Verbose "One-time probe $dir"
if ($StageOnly) { $dir; return }
$start = [Diagnostics.ProcessStartInfo]::new("$dir\abcent-stable620-engineering.exe")
$start.WorkingDirectory = "$dir\empty-cwd"
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardOutput = $true
$start.RedirectStandardError = $true
$start.ArgumentList.Add('abcent-stable620-engineering')
$start.ArgumentList.Add('--' + $Mode.ToLowerInvariant())
foreach ($k in @($start.Environment.Keys)) {
    if ($k -match '^(LARP_|VKD3D|D3D12_|DXGI_|SL_|NVSDK_|NVAPI_|NV_)') { [void]$start.Environment.Remove($k) }
}
$p = [Diagnostics.Process]::Start($start)
try {
    $stdout=$p.StandardOutput.ReadToEndAsync()
    $stderr=$p.StandardError.ReadToEndAsync()
    if (!$p.WaitForExit(90000)) { $p.Kill(); $p.WaitForExit(); throw "Probe timeout at $dir" }
    $stdout.Result | Set-Content -LiteralPath "$dir.stdout" -Encoding UTF8
    $stderr.Result | Set-Content -LiteralPath "$dir.stderr" -Encoding UTF8
    $stdout.Result.TrimEnd()
    if ($stderr.Result) {[Console]::Error.WriteLine($stderr.Result)}
    exit $p.ExitCode
} finally {
    $p.Dispose()
}
