# Package the port with GUI textures from the owner's Easy Villagers 1.1.49+26.3 JAR.
param(
    [Parameter(Mandatory)] [string] $Jar,
    [string] $OutDir
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$staged = Join-Path ([IO.Path]::GetTempPath()) ("easy-villagers-" + [Guid]::NewGuid() + ".zip")
$jarZip = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $Jar).Path)
try {
    $metadata = $jarZip.GetEntry('META-INF/neoforge.mods.toml')
    if (!$metadata) { throw 'Easy Villagers NeoForge metadata missing' }
    $reader = [IO.StreamReader]::new($metadata.Open())
    try { $toml = $reader.ReadToEnd() } finally { $reader.Dispose() }
    if ($toml -notmatch '(?m)^modId\s*=\s*"easy_villagers"\s*$' -or
        $toml -notmatch '(?m)^version\s*=\s*"1\.1\.49\+26\.3"\s*$') {
        throw 'Expected Easy Villagers 1.1.49+26.3 for NeoForge'
    }
    $assetZip = [IO.Compression.ZipFile]::Open($staged, [IO.Compression.ZipArchiveMode]::Create)
    try {
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
            $assetZip, "$PSScriptRoot/../mods/easy-villagers/pack/screens.json",
            'assets/easy_villagers/moddedmc/screens.json'
        ) | Out-Null
        foreach ($name in 'arrow_button', 'auto_trader', 'auto_trader_arrows', 'input_output', 'output', 'villager_inventory') {
            $path = "assets/easy_villagers/textures/gui/container/$name.png"
            $source = $jarZip.GetEntry($path)
            if (!$source) { throw "Missing $path in the release JAR" }
            $inputStream = $source.Open()
            try {
                $outputStream = $assetZip.CreateEntry($path).Open()
                try { $inputStream.CopyTo($outputStream) } finally { $outputStream.Dispose() }
            } finally { $inputStream.Dispose() }
        }
    } finally { $assetZip.Dispose() }
    & "$PSScriptRoot/pack-mod.ps1" -Crate easy-villagers -OutDir $OutDir -AssetPack $staged -Features original-screen-art
} finally {
    $jarZip.Dispose()
    if (Test-Path -LiteralPath $staged) { Remove-Item -LiteralPath $staged }
}
