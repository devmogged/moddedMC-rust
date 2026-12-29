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
function New-BundleFixtureJar([string]$Path, [string]$Kind, [switch]$MissingClass, [switch]$WrongMetadata, [switch]$AmbiguousMetadata, [string]$Minecraft = '26.3') {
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
            depends = @{ minecraft = $Minecraft; fabricloader = '>=0.20.1'; java = '>=25' }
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
    if ($PSVersionTable.PSEdition -ceq 'Core' -and -not $IsWindows) {
        # The synthetic bytes/hash are valid; only the selected file's custody changes.
        # Either hardlink name must refuse. Unflagged toolchain/checkout checks retain
        # their former behavior, and unlinking the alias restores the regular control.
        $linkCommand = (Get-Command ln -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
        $alias = Join-Path $parent 'hard-bundle.zip'
        & $linkCommand $bundle $alias
        Assert-Bundle ($LASTEXITCODE -eq 0) 'Could not create the owned hardlink bundle fixture.'
        try {
            $stat = (Get-Item -LiteralPath $alias -Force).UnixStat
            Assert-Bundle ([string]$stat.ItemType -ceq 'File' -and $stat.HardlinkCount -eq 2) 'Not an actual regular hardlink fixture.'
            Assert-Bundle ((Get-ClientBundlePlainPath $alias $false) -ceq $alias) 'Unflagged plain-path behavior changed.'
            $linkedRun = Join-Path $parent 'run-hardlink'
            [void][IO.Directory]::CreateDirectory($linkedRun)
            foreach ($raw in @($alias, $bundle)) {
                $failure = $null
                try {
                    $null = Import-ClientBundle $raw $published.bundle_sha256 $manifest.companion_commit $manifest.testkit_commit $linkedRun $runtime
                } catch { $failure = $_.Exception.Message }
                Assert-Bundle ($failure -ceq 'Client bundle Unix artifact must be a regular file with exactly one link.') 'Hardlinked raw bundle did not refuse at custody.'
                Assert-Bundle (@(Get-ChildItem -LiteralPath $linkedRun -Force).Count -eq 0) 'Hardlinked bundle staged a file or receipt.'
            }
            Assert-Bundle ((Get-BundleFixtureHash $bundle) -ceq $published.bundle_sha256) 'Hardlink refusal changed original bundle.'
        } finally { [IO.File]::Delete($alias) }

        foreach ($kind in @('companion','testkit')) {
            $original = if ($kind -ceq 'companion') { $companion } else { $testkit }
            $hash = Get-BundleFixtureHash $original
            Assert-Bundle ((Get-ClientBundlePlainPath $original $false -ExclusiveArtifact) -ceq $original) 'Exclusive regular JAR was refused.'
            $alias = Join-Path $parent "hard-$kind.jar"
            & $linkCommand $original $alias
            Assert-Bundle ($LASTEXITCODE -eq 0) "Could not create the owned $kind hardlink fixture."
            try {
                # The producer validates its freshly built raw JAR before copying it.
                foreach ($raw in @($alias, $original)) {
                    $custodyFailure = $null
                    try { $null = Get-ClientBundlePlainPath $raw $false -ExclusiveArtifact }
                    catch { $custodyFailure = $_.Exception.Message }
                    Assert-Bundle ($custodyFailure -ceq 'Client bundle Unix artifact must be a regular file with exactly one link.') "Hardlinked raw $kind JAR passed the producer's custody check."
                }
                $candidateCompanion = if ($kind -ceq 'companion') { $alias } else { $companion }
                $candidateTestkit = if ($kind -ceq 'testkit') { $alias } else { $testkit }
                $blocked = Join-Path $parent "blocked-$kind.zip"
                $failure = $null
                try {
                    $null = New-ClientBundleArchive $blocked $candidateCompanion $candidateTestkit $manifest
                } catch { $failure = $_.Exception.Message }
                Assert-Bundle ($failure -ceq 'Client bundle Unix artifact must be a regular file with exactly one link.') "Hardlinked $kind JAR did not refuse at custody."
                Assert-Bundle (-not (Test-Path -LiteralPath $blocked)) 'Hardlinked JAR published an output archive.'
                Assert-Bundle (@(Get-ChildItem -LiteralPath $parent -Filter '.client-bundle-*.tmp' -Force).Count -eq 0) 'Hardlinked JAR staged a temporary archive.'
                Assert-Bundle ((Get-BundleFixtureHash $original) -ceq $hash) 'Hardlink refusal changed original JAR.'
            } finally { [IO.File]::Delete($alias) }
        }

        # Metadata only: never open the pipe even if a broken helper returns it.
        if ($IsLinux) {
            $fifoCommand = (Get-Command mkfifo -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
            $fifo = Join-Path $parent 'special-input.zip'
            & $fifoCommand $fifo
            Assert-Bundle ($LASTEXITCODE -eq 0) 'Could not create the owned FIFO fixture.'
            try {
                $fifoStat = (Get-Item -LiteralPath $fifo -Force).UnixStat
                Assert-Bundle ([string]$fifoStat.ItemType -ceq 'NamedPipe') 'Not an actual FIFO fixture.'
                $failure = $null
                try { $null = Get-ClientBundlePlainPath $fifo $false -ExclusiveArtifact }
                catch { $failure = $_.Exception.Message }
                Assert-Bundle ($failure -ceq 'Client bundle Unix artifact must be a regular file with exactly one link.') 'Special artifact did not refuse before opening.'
            } finally { [IO.File]::Delete($fifo) }
        }
    }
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

    # The migrated current checkout and its real stock dependency tuple must
    # be eligible without treating an old manifest as current. All jars and
    # archives here remain synthetic; nothing runs Java or Gradle.
    # Ordinary Scripts CI checks out scripts, not the Java projects. Reproduce
    # both reviewed current gradle.properties in disposable fixture folders;
    # when source files are present, require their actual values to match.
    $currentCompanionProject = Join-Path $parent 'current-companion-project'
    $currentTestkitProject = Join-Path $parent 'current-testkit-project'
    $currentProperties = "minecraft_version=26.4.1`nloader_version=0.20.1`nloom_version=1.20.2`nfabric_api_version=0.170.0+26.4.1`n"
    foreach ($project in @($currentCompanionProject, $currentTestkitProject)) {
        [void][IO.Directory]::CreateDirectory($project)
        [IO.File]::WriteAllText((Join-Path $project 'gradle.properties'), $currentProperties)
    }
    $currentRuntime = Get-ClientBundleRuntime $currentCompanionProject $currentTestkitProject
    $repo = Split-Path $PSScriptRoot -Parent
    $sourceCompanion = Join-Path $repo 'companion'
    $sourceTestkit = Join-Path $repo 'client-testkit'
    $hasCompanion = Test-Path -LiteralPath (Join-Path $sourceCompanion 'gradle.properties')
    $hasTestkit = Test-Path -LiteralPath (Join-Path $sourceTestkit 'gradle.properties')
    Assert-Bundle ($hasCompanion -eq $hasTestkit) 'Partial stock source project properties present.'
    if ($hasCompanion) {
        $sourceRuntime = Get-ClientBundleRuntime $sourceCompanion $sourceTestkit
        foreach ($key in @('minecraft','loader','loom','fabric_api')) {
            Assert-Bundle ($sourceRuntime.$key -ceq $currentRuntime.$key) "Stock source runtime differs from reviewed fixture: $key."
        }
    }
    $testkitProperties = Join-Path $currentTestkitProject 'gradle.properties'
    [IO.File]::WriteAllText($testkitProperties, $currentProperties.Replace('loader_version=0.20.1','loader_version=0.20.2'))
    Assert-BundleThrows { Get-ClientBundleRuntime $currentCompanionProject $currentTestkitProject } 'Different project loader versions accepted.'
    [IO.File]::WriteAllText($testkitProperties, $currentProperties)
    Assert-Bundle ($currentRuntime.minecraft -ceq '26.4.1' -and $currentRuntime.loader -ceq '0.20.1' -and
        $currentRuntime.loom -ceq '1.20.2' -and $currentRuntime.fabric_api -ceq '0.170.0+26.4.1') 'Wrong current stock tuple.'
    Assert-Bundle ((Get-ClientBundleRuntimeId $runtime.minecraft) -ceq 'stock-26.3-v1') 'Legacy runtime ID changed.'
    Assert-Bundle ((Get-ClientBundleRuntimeId $currentRuntime.minecraft) -ceq 'stock-26.4.1-v1') 'Wrong current runtime ID.'
    Assert-BundleThrows { Get-ClientBundleRuntimeId '26.4.2' } 'Unknown Minecraft runtime accepted.'

    $currentCompanion = Join-Path $parent 'current-companion.jar'
    $currentTestkit = Join-Path $parent 'current-testkit.jar'
    New-BundleFixtureJar $currentCompanion 'companion' -Minecraft $currentRuntime.minecraft
    New-BundleFixtureJar $currentTestkit 'testkit' -Minecraft $currentRuntime.minecraft
    $currentManifest = [pscustomobject]@{
        schema=1; runtime='stock-26.4.1-v1'; minecraft=$currentRuntime.minecraft
        loader=$currentRuntime.loader; loom=$currentRuntime.loom; fabric_api=$currentRuntime.fabric_api
        companion_commit=('a'*40); testkit_commit=('b'*40)
        companion_input_sha256=('c'*64); testkit_input_sha256=('d'*64)
        companion_version='0.1.0'; testkit_version='0.1.0'
        companion_sha256=(Get-BundleFixtureHash $currentCompanion)
        testkit_sha256=(Get-BundleFixtureHash $currentTestkit)
        companion_bytes=(Get-Item -LiteralPath $currentCompanion).Length
        testkit_bytes=(Get-Item -LiteralPath $currentTestkit).Length
    }
    $currentBundle = Join-Path $parent 'current.zip'
    $currentPublished = New-ClientBundleArchive $currentBundle $currentCompanion $currentTestkit $currentManifest
    $currentRun = Join-Path $parent 'run-current'
    [void][IO.Directory]::CreateDirectory($currentRun)
    $currentStaged = Import-ClientBundle $currentBundle $currentPublished.bundle_sha256 $currentManifest.companion_commit $currentManifest.testkit_commit $currentRun $currentRuntime
    Assert-Bundle ((Get-BundleFixtureHash $currentStaged.CompanionJar) -ceq $currentManifest.companion_sha256) 'Current Companion bytes changed.'
    Assert-Bundle ((Get-BundleFixtureHash $currentStaged.TestkitJar) -ceq $currentManifest.testkit_sha256) 'Current testkit bytes changed.'
    $currentReceipt = Get-Content -LiteralPath (Join-Path $currentRun 'client-bundle.json') -Raw | ConvertFrom-Json
    Assert-Bundle ($currentReceipt.minecraft -ceq $currentRuntime.minecraft -and $currentReceipt.loader -ceq $currentRuntime.loader -and
        $currentReceipt.loom -ceq $currentRuntime.loom -and $currentReceipt.fabric_api -ceq $currentRuntime.fabric_api -and
        $currentReceipt.bundle_sha256 -ceq $currentPublished.bundle_sha256 -and
        $currentReceipt.companion_commit -ceq $currentManifest.companion_commit -and $currentReceipt.testkit_commit -ceq $currentManifest.testkit_commit) 'Missing current exact runtime provenance.'

    $crossRun = Join-Path $parent 'run-cross-runtime'
    [void][IO.Directory]::CreateDirectory($crossRun)
    Assert-BundleThrows { Import-ClientBundle $bundle $published.bundle_sha256 $manifest.companion_commit $manifest.testkit_commit $crossRun $currentRuntime } 'Legacy bundle accepted on current runtime.'
    Assert-BundleThrows { Import-ClientBundle $currentBundle $currentPublished.bundle_sha256 $currentManifest.companion_commit $currentManifest.testkit_commit $crossRun $runtime } 'Current bundle accepted on legacy runtime.'
    $currentCanonical = ConvertTo-ClientBundleManifest $currentManifest
    $mixedBundle = Join-Path $parent 'mixed-runtime.zip'
    Write-BundleFixtureZip $mixedBundle ($currentCanonical.Replace('stock-26.4.1-v1','stock-26.3-v1')) $currentCompanion $currentTestkit
    Assert-BundleThrows { Import-ClientBundle $mixedBundle (Get-BundleFixtureHash $mixedBundle) $currentManifest.companion_commit $currentManifest.testkit_commit $crossRun $currentRuntime } 'Current manifest with legacy runtime ID accepted.'
    $mixedLegacy = Join-Path $parent 'mixed-legacy.zip'
    Write-BundleFixtureZip $mixedLegacy ((ConvertTo-ClientBundleManifest $manifest).Replace('stock-26.3-v1','stock-26.4.1-v1')) $companion $testkit
    Assert-BundleThrows { Import-ClientBundle $mixedLegacy (Get-BundleFixtureHash $mixedLegacy) $manifest.companion_commit $manifest.testkit_commit $crossRun $runtime } 'Legacy manifest with current runtime ID accepted.'
    $unknownBundle = Join-Path $parent 'unknown-runtime.zip'
    Write-BundleFixtureZip $unknownBundle ($currentCanonical.Replace('26.4.1','26.4.2')) $currentCompanion $currentTestkit
    Assert-BundleThrows { Import-ClientBundle $unknownBundle (Get-BundleFixtureHash $unknownBundle) $currentManifest.companion_commit $currentManifest.testkit_commit $crossRun $currentRuntime } 'Unknown bundle runtime accepted.'
    Assert-Bundle (-not (Test-Path -LiteralPath (Join-Path $crossRun 'client-bundle')) -and
        -not (Test-Path -LiteralPath (Join-Path $crossRun 'client-bundle.json'))) 'Runtime mismatch staged artifacts or receipt.'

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

    # Pure exit/output predicate: no Git command, config, filter or checkout.
    Assert-ClientBundleGitFilterClear 1 @()
    $filterCases = @(
        @{Status=0; Output=@('filter.fixture.clean')}
        @{Status=0; Output=@('filter.fixture.process')}
        @{Status=0; Output=@()}
        @{Status=1; Output=@('synthetic query diagnostic')}
        @{Status=128; Output=@()}
        @{Status=128; Output=@('synthetic query diagnostic')}
    )
    foreach ($case in $filterCases) {
        $failure = $null
        try { Assert-ClientBundleGitFilterClear $case.Status $case.Output }
        catch { $failure = $_.Exception.Message }
        Assert-Bundle ($failure -ceq 'Bundle source has effective Git clean/process filters or the filter query failed.') 'Unexpected filter query accepted or diagnostic changed.'
    }

    foreach ($name in @('client-bundle.ps1','prepare-client-bundle.ps1','client.ps1')) {
        $tokens = $null; $parseErrors = $null
        $ast = [System.Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot $name),[ref]$tokens,[ref]$parseErrors)
        Assert-Bundle ($parseErrors.Count -eq 0) "PowerShell syntax error in $name."
        if ($name -ceq 'prepare-client-bundle.ps1') {
            # Inspect the exact producer Git argv without invoking Git or reading a checkout.
            $gitCalls = @($ast.FindAll({
                param($node)
                $node -is [System.Management.Automation.Language.CommandAst] -and
                    $node.GetCommandName() -ceq 'git'
            }, $true))
            $actualGitArgv = @($gitCalls | ForEach-Object {
                $argv = @($_.CommandElements | ForEach-Object {
                    if ($_ -is [System.Management.Automation.Language.StringConstantExpressionAst]) { $_.Value }
                    else { $_.Extent.Text }
                })
                $argv -join '|'
            })
            $expectedGitArgv = @(
                'git|--no-replace-objects|-C|$source|rev-parse|--show-toplevel'
                'git|--no-replace-objects|-C|$source|rev-parse|--verify|HEAD'
                'git|--no-replace-objects|-c|core.fsmonitor=|-C|$source|config|--includes|--name-only|--get-regexp|^filter\..*\.(clean|process)$'
                'git|--no-replace-objects|-c|core.fsmonitor=|-C|$source|status|--porcelain=v1|--untracked-files=all|--ignore-submodules=all'
                'git|--no-replace-objects|-c|core.fsmonitor=|-C|$source|ls-files|-v|--|companion|client-testkit'
                'git|--no-replace-objects|-c|core.fsmonitor=|-C|$source|ls-files|--others|--ignored|--exclude-standard|--|companion|client-testkit'
            )
            Assert-Bundle ($actualGitArgv.Count -eq $expectedGitArgv.Count) 'Unexpected producer Git call count.'
            for ($i = 0; $i -lt $expectedGitArgv.Count; $i++) {
                Assert-Bundle ($actualGitArgv[$i] -ceq $expectedGitArgv[$i]) 'Producer Git argv or monitor override changed.'
            }

            # The actual names-only query is captured with stderr, and its
            # exact predicate consumes that result before the existing status.
            $filterGuards = @($ast.FindAll({
                param($node)
                $node -is [System.Management.Automation.Language.CommandAst] -and
                    $node.GetCommandName() -ceq 'Assert-ClientBundleGitFilterClear'
            }, $true))
            Assert-Bundle ($filterGuards.Count -eq 1) 'Missing unique producer Git filter result guard.'
            $guardArgv = @($filterGuards[0].CommandElements | ForEach-Object { $_.Extent.Text }) -join '|'
            Assert-Bundle ($guardArgv -ceq 'Assert-ClientBundleGitFilterClear|$LASTEXITCODE|$filters') 'Producer Git filter guard changed.'
            $filterAssignment = @($ast.FindAll({
                param($node)
                $node -is [System.Management.Automation.Language.AssignmentStatementAst] -and
                    $node.Left.Extent.Text -ceq '$filters'
            }, $true))
            Assert-Bundle ($filterAssignment.Count -eq 1) 'Missing unique captured producer Git filter query.'
            Assert-Bundle ($gitCalls[2].Redirections.Count -eq 1 -and
                $gitCalls[2].Redirections[0].Extent.Text -ceq '2>&1') 'Producer Git filter query does not capture stderr.'
            Assert-Bundle ($filterAssignment[0].Extent.StartOffset -lt $gitCalls[2].Extent.StartOffset -and
                $filterAssignment[0].Extent.EndOffset -ge $gitCalls[2].Extent.EndOffset -and
                $filterAssignment[0].Extent.EndOffset -lt $filterGuards[0].Extent.StartOffset -and
                $filterGuards[0].Extent.EndOffset -lt $gitCalls[3].Extent.StartOffset) 'Producer Git filter check must precede status.'

            # Inspect the actual producer call, without running its build or opening any artifact.
            $artifactLookups = @($ast.FindAll({
                param($node)
                $node -is [System.Management.Automation.Language.CommandAst] -and
                    $node.GetCommandName() -ceq 'Get-ClientBundlePlainPath' -and
                    $node.Extent.Text.Contains('build/libs/moddedmc-$kind-$version.jar')
            }, $true))
            Assert-Bundle ($artifactLookups.Count -eq 1) 'Missing unique built JAR custody check.'
            $exclusive = @($artifactLookups[0].CommandElements | Where-Object {
                $_ -is [System.Management.Automation.Language.CommandParameterAst] -and
                    $_.ParameterName -ceq 'ExclusiveArtifact'
            })
            Assert-Bundle ($exclusive.Count -eq 1) 'Built JAR custody check is not exclusive.'
            $artifactReads = @($ast.FindAll({
                param($node)
                if ($node -is [System.Management.Automation.Language.CommandAst]) {
                    return ((@('Get-ClientBundleJarMetadata','Get-CompanionFileHash') -ccontains $node.GetCommandName()) -and
                        $node.CommandElements.Count -ge 2 -and $node.CommandElements[1].Extent.Text -ceq '$original')
                }
                if ($node -is [System.Management.Automation.Language.InvokeMemberExpressionAst]) {
                    return ($node.Expression.Extent.Text -ceq '[IO.File]' -and
                        $node.Member.Extent.Text -ceq 'Open' -and $node.Arguments.Count -ge 1 -and
                        $node.Arguments[0].Extent.Text -ceq '$original')
                }
                return $false
            }, $true))
            Assert-Bundle ($artifactReads.Count -eq 3) 'Built JAR metadata/hash/copy boundaries changed.'
            foreach ($read in $artifactReads) {
                Assert-Bundle ($artifactLookups[0].Extent.EndOffset -lt $read.Extent.StartOffset) 'Built JAR read precedes its custody check.'
            }
        }
    }
    Write-Host 'Client bundle synthetic provenance, path and binary rejection controls passed.'
} finally { Remove-Item -LiteralPath $parent -Recurse -Force }
