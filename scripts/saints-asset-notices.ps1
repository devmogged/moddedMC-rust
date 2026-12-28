# Include the 1.0.0c source distribution's license and third-party credits.
# Both the preview overlay and the baked .mmc must carry these exact documents.
function Add-SaintsAssetNotices([IO.Compression.ZipArchive]$Pack, [string]$ModRoot) {
    foreach ($name in 'LICENSE', 'CREDIT') {
        $source = Join-Path $ModRoot "$name.md"
        $path = 'assets/saints-dragons/moddedmc/notices/' + $name.ToLowerInvariant() + '.txt'
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($Pack, $source, $path) | Out-Null
    }
}
