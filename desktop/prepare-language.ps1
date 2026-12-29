$ErrorActionPreference = 'Stop'
# Java 26.1.2 asset index 30, minecraft/lang/zh_cn.json.
$id = '9f450cda26dd5ecf227a049eaf23f9f5a28c10e7'
$sha = '836CDCD3E0C55B316602FC4E76441030359BA92B551C8D51F429ECA60BF2C2B5'
$cache = Join-Path $PSScriptRoot '../artifacts/languages'
$null = New-Item -ItemType Directory -Force $cache
$source = Join-Path $cache $id
if (!(Test-Path $source) -or (Get-FileHash $source).Hash -ne $sha) {
    $local = Join-Path $env:APPDATA ".minecraft/assets/objects/9f/$id"
    if ((Test-Path $local) -and (Get-FileHash $local).Hash -eq $sha) {
        Copy-Item $local $source -Force
    } else {
        Invoke-WebRequest "https://resources.download.minecraft.net/9f/$id" -OutFile $source -TimeoutSec 45
    }
}
if ((Get-FileHash $source).Hash -ne $sha) { throw 'Invalid Minecraft zh_cn asset checksum' }
$catalog = Get-Content $source -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
$chat = [ordered]@{}
foreach ($key in $catalog.Keys) {
    if ($key -cmatch '^(death|advancements|chat|multiplayer\.player|commands\.message\.display|entity\.minecraft|item\.minecraft|block\.minecraft|effect\.minecraft|enchantment\.minecraft|biome\.minecraft|dimension\.minecraft|stat\.minecraft)\.') {
        $chat[$key] = $catalog[$key]
    }
}
$chat | ConvertTo-Json -Compress | Set-Content (Join-Path $PSScriptRoot 'zh_cn.json') -Encoding utf8
