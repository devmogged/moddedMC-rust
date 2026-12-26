# Synthetic local ZIP/manifest/JAR fixtures; never launch Java, Gradle or a game.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'client-bundle.ps1')

function Assert-Bundle([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}
function Assert-BundleThrows([scriptblock]$Action, [string]$Message) {
    $failed = $false
    try { & $Action | Out-Null } catch { $failed = $true }
    Assert-Bundle $failed $Message
}
function Write-BundleFixtureText($Zip, [string]$Name, [string]$Text) {
    $entry = $Zip.CreateEntry($Name)
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes($Text)
    $writer = $entry.Open()
    try { $writer.Write($bytes, 0, $bytes.Length) } finally { $writer.Dispose() }
}
function New-BundleFixtureJar([string]$Path, [string]$Kind, [switch]$MissingClass, [switch]$WrongMetadata, [switch]$AmbiguousMetadata) {
    $archive = [IO.Compression.ZipFile]::Open($Path,[IO.Compression.ZipArchiveMode]::Create)
    try {
        $id = if ($Kind -ceq 'companion') { 'moddedmc-companion' } else { 'moddedmc_testkit' }
        $class = if ($Kind -ceq 'companion') { 'dev.moddedmc.companion.Companion' } else { 'dev.moddedmc.testkit.Testkit' }
        $entry = if ($Kind -ceq 'companion') { 'client' } else { 'fabric-client-gametest' }
        if ($WrongMetadata) { $id = 'unrelated-fixture' }
        if ($AmbiguousMetadata) { $id = @($id) }
        $entrypoints = @{}
        $entrypoints[$entry] = @($class)
        $metadata = @{
            id = $id
            version = '0.1.0'
            environment = 'client'
            entrypoints = $entrypoints
            depends = @{ minecraft = '26.3'; fabricloader = '>=0.20.1'; java = '>=25' }
        } | ConvertTo-Json -Depth 5 -Compress
        Write-BundleFixtureText $archive 'fabric.mod.json' $metadata
        if (-not $MissingClass) { Write-BundleFixtureText $archive ($class.Replace('.', '/') + '.class') 'synthetic class bytes' }
    } finally { $archive.Dispose() }
}
function Get-BundleFixtureHash([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}
function Write-BundleFixtureZip([string]$Path, [string]$Text, [string]$Companion, [string]$Testkit,
        [string]$CompanionName = 'companion.jar', [switch]$Duplicate) {
    $archive = [IO.Compression.ZipFile]::Open($Path,[IO.Compression.ZipArchiveMode]::Create)
    try {
        Write-BundleFixtureText $archive 'bundle.json' $Text
        foreach ($pair in @(@($CompanionName,$Companion), @('testkit.jar',$Testkit))) {
            $entry = $archive.CreateEntry($pair[0])
            $reader = [IO.File]::OpenRead($pair[1])
            try {
                $writer = $entry.Open()
                try { $reader.CopyTo($writer) } finally { $writer.Dispose() }
            } finally { $reader.Dispose() }
        }
        if ($Duplicate) { Write-BundleFixtureText $archive 'testkit.jar' 'duplicate' }
    } finally { $archive.Dispose() }
}

$parent = Join-Path ([IO.Path]::GetTempPath()) ('moddedmc-bundle-test-[literal]-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($parent)
try {
    $companion = Join-Path $parent 'original-companion.jar'
    $testkit = Join-Path $parent 'original-testkit.jar'
    New-BundleFixtureJar $companion 'companion'
    New-BundleFixtureJar $testkit 'testkit'
    $wrongType = $null
    try { $null = Get-ClientBundlePlainPath $companion $true }
    catch { $wrongType = $_.Exception.Message }
    Assert-Bundle ($wrongType -ceq "Client bundle path component 'original-companion.jar' has an unexpected type; expected directory.") 'Missing exact type diagnostic.'
    if ($env:OS -ne 'Windows_NT') {
        # A linked leaf must still fail. Do not resolve it inside the input verifier.
        $linked = Join-Path $parent 'linked-companion.jar'
        [void][IO.File]::CreateSymbolicLink($linked, $companion)
        $linkError = $null
        try { $null = Get-ClientBundlePlainPath $linked $false }
        catch { $linkError = $_.Exception.Message }
        Assert-Bundle ($linkError -ceq "Client bundle path component 'linked-companion.jar' is linked; supply the physical local path.") 'Linked input accepted or missing diagnostic.'
        [IO.File]::Delete($linked)
    }
    $runtime = [pscustomobject]@{ minecraft='26.3'; loader='0.20.1'; loom='1.19.6'; fabric_api='0.166.2+26.3' }
    $manifest = [pscustomobject]@{
        schema=1; runtime='stock-26.3-v1'; minecraft=$runtime.minecraft
        loader=$runtime.loader; loom=$runtime.loom; fabric_api=$runtime.fabric_api
        companion_commit=('a'*40); testkit_commit=('b'*40)
        companion_input_sha256=('c'*64); testkit_input_sha256=('d'*64)
        companion_version='0.1.0'; testkit_version='0.1.0'
        companion_sha256=(Get-BundleFixtureHash $companion)
        testkit_sha256=(Get-BundleFixtureHash $testkit)
        companion_bytes=(Get-Item -LiteralPath $companion).Length
        testkit_bytes=(Get-Item -LiteralPath $testkit).Length
    }
    $bundle = Join-Path $parent 'fixture.zip'
    $published = New-ClientBundleArchive $bundle $companion $testkit $manifest
    Assert-Bundle ($published.bundle_sha256 -ceq (Get-BundleFixtureHash $bundle)) 'Bundle checksum not exact.'
    $run = Join-Path $parent 'run-good'
    [void][IO.Directory]::CreateDirectory($run)
    $staged = Import-ClientBundle $bundle $published.bundle_sha256 $manifest.companion_commit $manifest.testkit_commit $run $runtime
    Assert-Bundle ((Get-BundleFixtureHash $staged.CompanionJar) -ceq $manifest.companion_sha256) 'Companion bytes changed.'
    Assert-Bundle ((Get-BundleFixtureHash $staged.TestkitJar) -ceq $manifest.testkit_sha256) 'Testkit bytes changed.'
    $receipt = Get-Content -LiteralPath (Join-Path $run 'client-bundle.json') -Raw | ConvertFrom-Json
    Assert-Bundle ($receipt.bundle_sha256 -ceq $published.bundle_sha256 -and $receipt.companion_commit -ceq $manifest.companion_commit -and
        $receipt.testkit_commit -ceq $manifest.testkit_commit -and $receipt.origin -ceq 'prebuilt-bundle') 'Missing exact run provenance.'
    Assert-BundleThrows { Import-ClientBundle $bundle $published.bundle_sha256 $manifest.companion_commit $manifest.testkit_commit $run $runtime } 'Existing run stage accepted.'
    Assert-BundleThrows { New-ClientBundleArchive $bundle $companion $testkit $manifest } 'Existing bundle overwritten.'

    $badRun = Join-Path $parent 'run-negative'
    [void][IO.Directory]::CreateDirectory($badRun)
    Assert-BundleThrows { Import-ClientBundle $bundle ('e'*64) $manifest.companion_commit $manifest.testkit_commit $badRun $runtime } 'Wrong archive digest accepted.'
    Assert-BundleThrows { Import-ClientBundle $bundle $published.bundle_sha256 ('f'*40) $manifest.testkit_commit $badRun $runtime } 'Wrong source commit accepted.'
    $wrongRuntime = [pscustomobject]@{ minecraft='26.3'; loader='0.20.2'; loom='1.19.6'; fabric_api='0.166.2+26.3' }
    Assert-BundleThrows { Import-ClientBundle $bundle $published.bundle_sha256 $manifest.companion_commit $manifest.testkit_commit $badRun $wrongRuntime } 'Wrong runtime accepted.'
    Assert-Bundle (-not (Test-Path -LiteralPath (Join-Path $badRun 'client-bundle'))) 'Preflight failure staged artifacts.'

    $canonical = ConvertTo-ClientBundleManifest $manifest
    $duplicate = Join-Path $parent 'duplicate.zip'
    Write-BundleFixtureZip $duplicate $canonical $companion $testkit -Duplicate
    Assert-BundleThrows { Import-ClientBundle $duplicate (Get-BundleFixtureHash $duplicate) $manifest.companion_commit $manifest.testkit_commit $badRun $runtime } 'Duplicate ZIP member accepted.'
    $traversal = Join-Path $parent 'traversal.zip'
    Write-BundleFixtureZip $traversal $canonical $companion $testkit -CompanionName '../companion.jar'
    Assert-BundleThrows { Import-ClientBundle $traversal (Get-BundleFixtureHash $traversal) $manifest.companion_commit $manifest.testkit_commit $badRun $runtime } 'Unexpected ZIP path accepted.'
    $ambiguous = Join-Path $parent 'ambiguous.zip'
    Write-BundleFixtureZip $ambiguous ('{"schema":1,' + $canonical.Substring(1)) $companion $testkit
    Assert-BundleThrows { Import-ClientBundle $ambiguous (Get-BundleFixtureHash $ambiguous) $manifest.companion_commit $manifest.testkit_commit $badRun $runtime } 'Duplicate manifest key accepted.'

    $mismatch = Join-Path $parent 'mismatch.zip'
    $altered = $canonical.Replace($manifest.testkit_sha256, ('e'*64))
    Write-BundleFixtureZip $mismatch $altered $companion $testkit
    Assert-BundleThrows { Import-ClientBundle $mismatch (Get-BundleFixtureHash $mismatch) $manifest.companion_commit $manifest.testkit_commit $badRun $runtime } 'Mismatched member hash accepted.'
    Assert-Bundle (-not (Test-Path -LiteralPath (Join-Path $badRun 'client-bundle.json'))) 'Failed import wrote success receipt.'

    $wrongJar = Join-Path $parent 'wrong.jar'
    New-BundleFixtureJar $wrongJar 'testkit' -WrongMetadata
    $manifest.testkit_sha256 = Get-BundleFixtureHash $wrongJar
    $manifest.testkit_bytes = (Get-Item -LiteralPath $wrongJar).Length
    $wrongBundle = Join-Path $parent 'wrong-mod.zip'
    Write-BundleFixtureZip $wrongBundle (ConvertTo-ClientBundleManifest $manifest) $companion $wrongJar
    $badJarRun = Join-Path $parent 'run-wrong-jar'
    [void][IO.Directory]::CreateDirectory($badJarRun)
    Assert-BundleThrows { Import-ClientBundle $wrongBundle (Get-BundleFixtureHash $wrongBundle) $manifest.companion_commit $manifest.testkit_commit $badJarRun $runtime } 'Wrong testkit mod metadata accepted.'

    $arrayJar = Join-Path $parent 'array-metadata.jar'
    New-BundleFixtureJar $arrayJar 'testkit' -AmbiguousMetadata
    $manifest.testkit_sha256 = Get-BundleFixtureHash $arrayJar
    $manifest.testkit_bytes = (Get-Item -LiteralPath $arrayJar).Length
    $arrayBundle = Join-Path $parent 'array-mod.zip'
    Write-BundleFixtureZip $arrayBundle (ConvertTo-ClientBundleManifest $manifest) $companion $arrayJar
    $arrayRun = Join-Path $parent 'run-array-jar'
    [void][IO.Directory]::CreateDirectory($arrayRun)
    Assert-BundleThrows { Import-ClientBundle $arrayBundle (Get-BundleFixtureHash $arrayBundle) $manifest.companion_commit $manifest.testkit_commit $arrayRun $runtime } 'Array-valued mod ID accepted.'

    $root = Join-Path $parent 'trusted-checkout'
    $source = Join-Path $root 'client-testkit'
    [void][IO.Directory]::CreateDirectory($source)
    foreach ($name in @('build.gradle','settings.gradle','gradle.properties')) {
        [IO.File]::WriteAllText((Join-Path $source $name), "trusted $name")
    }
    $launchProject = New-ClientBundleLaunchProject $root $run
    Assert-Bundle ((Get-ChildItem -LiteralPath $launchProject -Force).Count -eq 3) 'Unexpected launch project inputs.'
    Assert-Bundle (-not (Test-Path -LiteralPath (Join-Path $launchProject 'src'))) 'Prebuilt launch project has source.'
    Assert-Bundle ([IO.File]::ReadAllText((Join-Path $launchProject 'build.gradle')) -ceq 'trusted build.gradle') 'Launch script did not come from trusted checkout.'
    Assert-BundleThrows { New-ClientBundleLaunchProject $root $run } 'Existing prebuilt project accepted.'

    foreach ($name in @('client-bundle.ps1','prepare-client-bundle.ps1','client.ps1')) {
        $tokens = $null; $parseErrors = $null
        [void][System.Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot $name),[ref]$tokens,[ref]$parseErrors)
        Assert-Bundle ($parseErrors.Count -eq 0) "PowerShell syntax error in $name."
    }
    # Exercise the actual launcher lookup without starting Openbox or a client.
    $launcherAst = [System.Management.Automation.Language.Parser]::ParseFile(
        (Join-Path $PSScriptRoot 'client.ps1'), [ref]$tokens, [ref]$parseErrors)
    $wmAst = $launcherAst.Find({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
            $node.Name -ceq 'Start-StockWindowManager'
    }, $true)
    $lookups = @($wmAst.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.AssignmentStatementAst] -and
            $node.Left.Extent.Text -ceq '$openbox' -and
            $node.Right.Extent.Text.Contains('Get-Command openbox')
    }, $true))
    Assert-Bundle ($lookups.Count -eq 1) 'Expected the actual installed Openbox lookup.'
    $lookup = [scriptblock]::Create($lookups[0].Extent.Text)
    $selected = & {
        function Get-Command {
            param($Name, $CommandType, $ErrorAction)
            if ($Name -cne 'openbox' -or $CommandType -cne 'Application') {
                throw 'Unexpected installed Openbox lookup.'
            }
            [pscustomobject]@{ Source = '/usr/bin/openbox' }
            [pscustomobject]@{ Source = '/bin/openbox' }
        }
        . $lookup
        $openbox
    }
    Assert-Bundle ($selected -is [string] -and $selected -ceq '/usr/bin/openbox') 'Installed Openbox must select one PATH executable.'
    $missing = & {
        function Get-Command { param($Name, $CommandType, $ErrorAction) }
        . $lookup
        $openbox
    }
    Assert-Bundle ($null -eq $missing) 'Missing installed Openbox must reach the existing guard.'
    Write-Host 'Client bundle synthetic provenance, path and binary rejection controls passed.'
} finally { Remove-Item -LiteralPath $parent -Recurse -Force }
