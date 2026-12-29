param(
    [string]$DotNet = 'dotnet',
    [string]$Proxy = '',
    [switch]$Test,
    [switch]$Lite,
    [switch]$Full,
    [switch]$Zip
)

$ErrorActionPreference = 'Stop'
$repository = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$project = Join-Path $PSScriptRoot 'MCBot.WinUI\MCBot.WinUI.csproj'
$publish = Join-Path $repository 'dist\MCBot-WinUI'
$backend = Join-Path $repository 'artifacts\winui\backend\mcbot-core.exe'
$cargo = Get-Command cargo -ErrorAction Stop
if ($Proxy) { $env:HTTP_PROXY = $Proxy; $env:HTTPS_PROXY = $Proxy }
& (Join-Path $PSScriptRoot 'prepare-language.ps1')
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
if (Test-Path -LiteralPath $DotNet) { $DotNet = (Resolve-Path -LiteralPath $DotNet).Path }

# The desktop backend has a separate filename and protocol identity. Build it
# first so WinUI cannot package its own executable as the backend.
Push-Location $repository
try {
    & $cargo.Source build --locked --release --bin mcbot -j 4
    if ($LASTEXITCODE -ne 0) { throw 'Windows Rust backend build failed.' }
    $targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repository "target" }
    $builtBackend = Join-Path $targetDir "release\mcbot.exe"
    $protocol = & $builtBackend --desktop-protocol
    if ($LASTEXITCODE -ne 0 -or $protocol.Trim() -ne 'mcbot-desktop-v1') {
        throw 'The Windows Rust backend does not implement mcbot-desktop-v1.'
    }
    New-Item -ItemType Directory -Path (Split-Path -Parent $backend) -Force | Out-Null
    if(!(Test-Path -LiteralPath $backend) -or (Get-FileHash $builtBackend).Hash -ne (Get-FileHash $backend).Hash){
        Copy-Item -LiteralPath $builtBackend -Destination $backend -Force
    }
}
finally { Pop-Location }

$options=@()
if($Lite -or $Full){
    if($Lite -and $Full){throw 'Select one package per invocation'}
    $variant=if($Full){'full'}else{'lite'}
    $work=New-Item -ItemType Directory -Path (Join-Path $repository ("artifacts\winui\$variant-"+[guid]::NewGuid().ToString('N').Substring(0,8)))
    Write-Output $work.FullName
    $source=New-Item -ItemType Directory -Path (Join-Path $work 'MCBot.WinUI')
    Copy-Item (Join-Path $PSScriptRoot 'global.json') $work
    Copy-Item (Join-Path $PSScriptRoot 'zh_cn.json') $work
    Get-ChildItem (Split-Path $project -Parent) -Exclude bin,obj | ForEach-Object {Copy-Item -LiteralPath $_.FullName -Destination $source.FullName -Recurse}
    $project=Join-Path $source 'MCBot.WinUI.csproj'
    $publish=Join-Path $work 'app'
    $options=@('-p:WindowsAppSDKSelfContained=false','--no-self-contained',"-p:DesktopBackend=$backend",'-p:DebugType=none','-p:DebugSymbols=false','-p:NuGetAudit=false')
    if($Full){$options[0]='-p:WindowsAppSDKSelfContained=true';$options[1]='--self-contained'}
}
& $DotNet publish $project -c Release -p:Platform=x64 -o $publish --nologo @options
if ($LASTEXITCODE -ne 0) { throw 'WinUI publish failed. Close MCBot before republishing.' }
if(!$Lite -and !$Full){Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'README.md') -Destination $publish -Force}
$packageRoot = if ($env:NUGET_PACKAGES) { $env:NUGET_PACKAGES } else { Join-Path $HOME '.nuget\packages' }
$licenses = Join-Path $publish 'Licenses'
New-Item -ItemType Directory -Path $licenses -Force | Out-Null
foreach ($name in @('microsoft.windowsappsdk', 'microsoft.windowsappsdk.winui', 'microsoft.windows.sdk.net.ref', 'microsoft.netcore.app.runtime.win-x64', 'microsoft.windowsdesktop.app.runtime.win-x64')) {
    $package = Join-Path $packageRoot $name
    if (Test-Path -LiteralPath $package) {
        $version = Get-ChildItem -LiteralPath $package -Directory | Sort-Object Name | Select-Object -Last 1
        Get-ChildItem -LiteralPath $version.FullName -File | Where-Object { $_.Name -match '^(license|third-party-notices)\.(txt|md)$' } | ForEach-Object {
            Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $licenses ($name + '-' + $_.Name)) -Force
        }
    }
}
# These are optional SDK assets. This application never creates a WebView2.
foreach ($name in @('WebView2Loader.dll', 'Microsoft.Web.WebView2.Core.dll', 'Microsoft.Web.WebView2.Core.Projection.dll')) {
    $file = Join-Path $publish $name
    if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file -Force }
}
if ($Test) {
    Push-Location $PSScriptRoot
    try {
        $env:MCBOT_TEST_BACKEND = $backend
        & $DotNet run --project (Join-Path $PSScriptRoot 'MCBot.CoreTests') -- (Join-Path $repository ("artifacts\winui\core-"+[guid]::NewGuid().ToString('N')))
        if ($LASTEXITCODE -ne 0) { throw 'Core and Rust integration tests failed.' }
    }
    finally { Remove-Item Env:MCBOT_TEST_BACKEND -ErrorAction SilentlyContinue; Pop-Location }
}
if($Lite -or $Full){
    & (Join-Path $PSScriptRoot 'Launcher\pack.ps1') -Publish $publish -Destination (Join-Path $repository 'dist\MCBot-Release-x64') -Full:$Full
    return
}
if ($Zip) {
    Compress-Archive -LiteralPath $publish -DestinationPath (Join-Path $repository 'dist\MCBot-WinUI-x64.zip') -Force
}
Write-Output (Join-Path $publish 'MCBot.exe')
