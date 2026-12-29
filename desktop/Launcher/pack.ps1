param([string]$Publish,[string]$Destination,[switch]$Full)
$ErrorActionPreference='Stop'
$work=Split-Path $Publish -Parent
$zip=Join-Path $work 'app.zip'
$list=Join-Path $work 'files.txt'
$icon=Join-Path $Publish 'Assets\MCBot.ico'
foreach($required in 'backend\mcbot-core.exe','MCBot.exe','MCBot.dll','MCBot.pri','App.xbf','MainWindow.xbf','Views\HomePage.xbf','Microsoft.WindowsAppRuntime.Bootstrap.dll','Assets\MCBot.ico'){
    if(!(Test-Path -LiteralPath (Join-Path $Publish $required) -PathType Leaf)){throw "Missing $required"}
}
$runtime=(Get-Content (Join-Path $Publish 'MCBot.runtimeconfig.json') -Raw|ConvertFrom-Json).runtimeOptions
if($Full){
    if($runtime.includedFrameworks.name -notcontains 'Microsoft.NETCore.App'){throw 'Expected self-contained app'}
    foreach($name in 'coreclr.dll','hostfxr.dll','hostpolicy.dll','Microsoft.UI.Xaml.dll'){
        if(!(Test-Path (Join-Path $Publish $name))){throw "Missing $name"}
    }
}elseif($runtime.framework.name -ne 'Microsoft.NETCore.App'){throw 'Expected framework-dependent app'}
$files=Get-ChildItem $Publish -File -Recurse -Force|Sort-Object FullName
$lines=foreach($file in $files){
    $path=$file.FullName.Substring($Publish.Length+1)
    $extra=$Full -and $path -match '^(?:[^\\]+\.winmd|[\w-]+\\Microsoft\.UI\.Xaml(?:\.Phone)?\.dll\.mui|(?:createdump|RestartAgent)\.exe|Microsoft\.[\w.]+\.pri|WindowsAppRuntime\.png|workloads(?:\.\w+)?\.json|Microsoft\.UI\.Xaml\\Assets\\(?:map\.html|NoiseAsset_256x256_PNG\.png))$'
    if($Full -and $path -eq 'NpuDetect\NPUDetect.dll'){$extra=$true}
    if((!$extra -and $path -notmatch '^(?:[^\\]+\.dll|MCBot\.(?:exe|pri|deps\.json|runtimeconfig\.json)|(?:Views\\)?\w+\.xbf|backend\\mcbot-core.exe|Assets\\MCBot.ico|Assets\\FluentSystemIcons\\(?:ic_fluent_server_24_regular.svg|LICENSE.txt|SOURCE.md)|Licenses\\[^\\]+\.(?:txt|md))$') -or $path -match 'WebView2' -or (!$Full -and $path -match 'coreclr|Microsoft.UI.Xaml.dll')){
        throw "Unexpected payload $path"
    }
    (Get-FileHash -LiteralPath $file.FullName).Hash+' '+$path
}
[IO.File]::WriteAllLines($list,[string[]]$lines)
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory($Publish,$zip,[IO.Compression.CompressionLevel]::Optimal,$false)
$exe=Join-Path $work $(if($Full){'MCBot.exe'}else{'MCBot_lite.exe'})
$define=if($Full){'/define:FULL'}else{'/define:LITE'}
$csc=Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
& $csc $define /nologo /target:winexe /platform:x64 /optimize+ /codepage:65001 /r:System.Windows.Forms.dll /r:System.Drawing.dll /r:System.IO.Compression.dll /r:System.IO.Compression.FileSystem.dll /r:System.Net.Http.dll "/win32icon:$icon" "/win32manifest:$PSScriptRoot\..\MCBot.WinUI\app.manifest" "/resource:$zip,app.zip" "/resource:$list,files.txt" "/out:$exe" "$PSScriptRoot\Launcher.cs"
if($LASTEXITCODE){throw 'Launcher compilation failed'}
$null=New-Item -ItemType Directory -Force $Destination
Copy-Item -LiteralPath $exe -Destination $Destination -Force
Get-Item (Join-Path $Destination (Split-Path $exe -Leaf)) | Select-Object FullName,Length
