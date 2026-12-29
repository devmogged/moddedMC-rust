# Exercise staging and startup reporting without a Minecraft server or mod binaries.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$runRoot = [IO.Path]::GetFullPath((Join-Path $root 'run'))
$relative = "run/scenario-mod-staging-$([guid]::NewGuid().ToString('N'))"
$scratch = [IO.Path]::GetFullPath((Join-Path $root $relative))
if ([IO.Path]::GetDirectoryName($scratch) -ne $runRoot) { throw 'Test folder must be under run/' }

# Read the actual helper used by botstart, without executing the scenario script's main body.
function Test-BotReplacement {
    $tokens = $null
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'scenario.ps1'), [ref]$tokens, [ref]$errors)
    if ($errors.Count -ne 0) { throw "Runner has parse errors: $errors" }
    $functions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq 'Wait-PreviousBot'
    }, $true))
    if ($functions.Count -ne 1) { throw 'Expected one bot replacement guard' }
    . ([scriptblock]::Create($functions[0].Extent.Text))

    $shell = (Get-Process -Id $PID).Path
    $stub = @'
if ([Console]::ReadLine() -cne 'quit') { exit 42 }
MODE
'@
    foreach ($mode in 'active', 'delayed', 'timeout', 'failure', 'already-exited') {
        $body = switch ($mode) {
            'active' { 'exit 0' }
            'delayed' { 'Start-Sleep -Milliseconds 300; exit 0' }
            'timeout' { '[void][Console]::ReadLine(); exit 0' }
            'failure' { 'exit 7' }
            'already-exited' { 'exit 7' }
        }
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($stub.Replace('MODE', $body)))
        $psi = [Diagnostics.ProcessStartInfo]::new($shell, "-NoProfile -EncodedCommand $encoded")
        $psi.UseShellExecute = $false
        $psi.RedirectStandardInput = $true
        $child = [Diagnostics.Process]::new()
        $child.StartInfo = $psi
        $launched = $false
        try {
            $launched = $child.Start()
            if (-not $launched) { throw 'Could not start the local process fixture' }
            if ($mode -ne 'active') {
                $child.StandardInput.WriteLine('quit')
                $child.StandardInput.Flush()
            }
            if ($mode -eq 'already-exited' -and -not $child.WaitForExit(10000)) {
                throw 'Mock prior process did not finish'
            }
            $requestedQuit = $mode -notin 'active', 'already-exited'
            $expected = switch ($mode) {
                'active' { 'already running' }
                'timeout' { 'did not exit after quit' }
                'failure' { 'exited with code 7 after quit' }
                default { $null }
            }
            $limit = if ($mode -eq 'timeout') { 100 } else { 10000 }
            $failure = $null
            try { Wait-PreviousBot $child $requestedQuit 'fixture' $limit }
            catch { $failure = $_.Exception.Message }
            if ($expected -and ($failure -notmatch [regex]::Escape($expected))) {
                throw "Expected $mode to reject with $expected, got $failure"
            }
            if (-not $expected -and ($failure -or -not $child.HasExited)) {
                throw "Expected $mode to permit replacement only after exit: $failure"
            }
            if ($mode -in 'active', 'timeout' -and $child.HasExited) {
                throw "Guard unexpectedly stopped the $mode process"
            }
        } finally {
            if ($launched -and -not $child.HasExited) { $child.Kill() }
            if ($launched) { $child.WaitForExit() }
            $child.Dispose()
        }
    }
    Write-Host 'scenario bot replacement guard test passed'
}

# Read the actual terminal-rejection helpers without starting any process.
function Test-TerminalRejectGuards {
    $tokens = $null
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'scenario.ps1'), [ref]$tokens, [ref]$errors)
    if ($errors.Count) { throw "Runner has parse errors: $errors" }
    $functions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
            $node.Name -cin 'Get-TerminalRejectStart', 'Test-TerminalRejectDeferral', 'Get-ScenarioRejectMatches'
    }, $true))
    if ($functions.Count -ne 3) { throw 'Expected three terminal rejection helpers' }
    foreach ($function in $functions) {
        . ([scriptblock]::Create($function.Extent.Text))
    }

    $raw = @('start', 'reject-log earlier', 'cmd say later', 'stop',
        '  reject-log (?i)panicked', '# comment between', '',
        'REJECT-LOG (?-i:Failed to save)', '  # trailing comment', '   ')
    if ((Get-TerminalRejectStart $raw) -ne 4) {
        throw 'Only the final contiguous reject-log group may be deferred'
    }
    $mid = @('start', 'reject-log earlier', '# comment', 'stop', '', '# trailing')
    if ((Get-TerminalRejectStart $mid) -ne $mid.Count) {
        throw 'A mid-run reject-log must remain a point-in-time check'
    }
    $comments = @('', '# comment')
    if ((Get-TerminalRejectStart $comments) -ne $comments.Count) {
        throw 'A comment-only sequence must not create a terminal guard'
    }

    if (-not (Test-TerminalRejectDeferral 'reject-log' 4 4 $true $true)) {
        throw 'A terminal guard after a confirmed normal stop should defer'
    }
    if ((Test-TerminalRejectDeferral 'reject-log' 4 4 $false $false) -or
        (Test-TerminalRejectDeferral 'reject-log' 4 4 $false $true) -or
        (Test-TerminalRejectDeferral 'reject-log' 4 4 $true $false)) {
        throw 'An active, implicitly exited or unconfirmed server must retain the immediate reject path'
    }
    if ((Test-TerminalRejectDeferral 'reject-log' 1 4 $true $true) -or
        (Test-TerminalRejectDeferral 'reject' 4 4 $true $true)) {
        throw 'Mid-run and ordinary reject must not defer even after a stop'
    }

    $partial = @('ordinary boot ready', 'normal stop exit-code=0')
    $complete = $partial + @('[bot] error: final queued failure', 'Failed to save player data')
    if (@(Get-ScenarioRejectMatches $partial '\[bot\] error').Count -ne 0) {
        throw 'The pre-drain mock should not contain the late bot output'
    }
    $hits = @(Get-ScenarioRejectMatches $complete '\[BOT\] ERROR')
    if ($hits.Count -ne 1 -or $hits[0] -cne '[bot] error: final queued failure') {
        throw 'Terminal matching must see the exact late output and retain ordinary case policy'
    }
    $hits = @(Get-ScenarioRejectMatches ($complete + @('failed to save control')) '(?-i:Failed to save)')
    if ($hits.Count -ne 1 -or $hits[0] -cne 'Failed to save player data') {
        throw 'Terminal matching must preserve scoped regex case overrides'
    }
    if (@(Get-ScenarioRejectMatches $complete 'never present').Count -ne 0) {
        throw 'Terminal matching must not invent a late failure'
    }

    # The actual post-cleanup call must use the full retained stream, not the cursor slice.
    $calls = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.CommandAst] -and
            $node.GetCommandName() -ceq 'Get-ScenarioRejectMatches'
    }, $true))
    $afterLog = $ast.Extent.Text.IndexOf('$script:all | Set-Content -Encoding utf8 (Join-Path $RunDir ''scenario.log'')')
    if ($calls.Count -ne 1 -or $afterLog -lt 0 -or $calls[0].Extent.StartOffset -le $afterLog -or
        $calls[0].Extent.Text -cne 'Get-ScenarioRejectMatches $script:all.ToArray() $pattern') {
        throw 'Terminal rejection must read the full retained stream after final cleanup'
    }
    Write-Host 'scenario terminal reject guard test passed'
}

# Extract the real initial-destination helper without executing the runner or staging files.
function Test-ConfigDestinations([string]$Folder) {
    $tokens = $null
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'scenario.ps1'), [ref]$tokens, [ref]$errors)
    $functions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq 'Add-ScenarioConfigDestination'
    }, $true))
    if ($errors.Count -or $functions.Count -ne 1) { throw 'Expected one config destination helper' }
    . ([scriptblock]::Create($functions[0].Extent.Text))

    $tree = [IO.Path]::Combine($Folder, 'tree')
    $upper = [IO.Path]::Combine($Folder, 'Tree')
    $leaf = [IO.Path]::Combine($tree, 'leaf.toml')
    $otherLeaf = [IO.Path]::Combine($tree, 'other.toml')
    $literalPrefix = [IO.Path]::Combine([IO.Path]::Combine($Folder, 'treehouse'), 'leaf.toml')
    $duplicate = 'config-file destination already staged: second'
    $overlap = 'overlapping config-file destinations: second'
    $cases = @(
        @{ First = $tree; Second = $leaf; Error = $overlap }
        @{ First = $leaf; Second = $tree; Error = $overlap }
        @{ First = $upper; Second = $leaf; Error = $overlap }
        @{ First = $leaf; Second = $upper; Error = $overlap }
        @{ First = $tree; Second = $tree; Error = $duplicate }
        @{ First = $upper; Second = $tree; Error = $duplicate }
    )
    foreach ($case in $cases) {
        $destinations = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        Add-ScenarioConfigDestination $destinations $case.First 'first'
        $rejected = $false
        try {
            Add-ScenarioConfigDestination $destinations $case.Second 'second'
        } catch {
            if ($_.Exception.Message -cne $case.Error) { throw }
            $rejected = $true
        }
        if (-not $rejected -or $destinations.Count -ne 1 -or -not $destinations.Contains($case.First)) {
            throw 'Invalid config destination did not leave the initial exact set unchanged'
        }
    }

    $destinations = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    Add-ScenarioConfigDestination $destinations $leaf 'leaf'
    Add-ScenarioConfigDestination $destinations $otherLeaf 'sibling'
    Add-ScenarioConfigDestination $destinations $literalPrefix 'literal-prefix'
    if ($destinations.Count -ne 3 -or -not $destinations.Contains($leaf) -or
        -not $destinations.Contains($otherLeaf) -or -not $destinations.Contains($literalPrefix) -or
        $destinations.Contains($tree)) {
        throw 'Valid siblings or literal non-component prefix changed exact config identities'
    }
    $literalSet = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    Add-ScenarioConfigDestination $literalSet $tree 'file'
    Add-ScenarioConfigDestination $literalSet $literalPrefix 'literal-prefix'
    if ($literalSet.Count -ne 2) { throw 'Literal prefix was treated as a parent component' }
}

# The real metadata guard sees only owned inert paths. Never stage through a link.
function Test-InitialConfigRedirects([string]$Folder) {
    $tokens = $null
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'scenario.ps1'), [ref]$tokens, [ref]$errors)
    $functions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq 'Assert-InitialConfigDestination'
    }, $true))
    if ($errors.Count -or $functions.Count -ne 1) { throw 'Expected one initial config metadata guard' }
    . ([scriptblock]::Create($functions[0].Extent.Text))

    $separator = [IO.Path]::DirectorySeparatorChar
    $config = Join-Path $Folder 'config-redirect-check'
    $target = Join-Path $Folder 'config-redirect-target'
    [void][IO.Directory]::CreateDirectory($config)
    [void][IO.Directory]::CreateDirectory($target)
    $configPrefix = $config.TrimEnd($separator) + $separator
    $normal = Join-Path $config 'ordinary.toml'
    [IO.File]::WriteAllText($normal, 'owned sentinel')
    Assert-InitialConfigDestination $configPrefix $normal 'ordinary.toml'
    $missing = Join-Path $config 'missing'
    Assert-InitialConfigDestination $configPrefix (Join-Path $missing 'leaf.toml') 'missing/leaf.toml'
    if ((Test-Path -LiteralPath $missing) -or [IO.File]::ReadAllText($normal) -cne 'owned sentinel') {
        throw 'Normal/missing metadata check changed the owned fixture'
    }
    $missingRoot = Join-Path $Folder 'absent-config-root'
    Assert-InitialConfigDestination ($missingRoot.TrimEnd($separator) + $separator) (Join-Path $missingRoot 'leaf.toml') 'leaf.toml'
    if (Test-Path -LiteralPath $missingRoot) { throw 'Metadata guard created an absent root' }

    $link = Join-Path $config 'redirected'
    $kind = if ($IsWindows -or $PSVersionTable.PSEdition -eq 'Desktop') { 'Junction' } else { 'SymbolicLink' }
    $created = $false
    try {
        New-Item -ItemType $kind -Path $link -Target $target -ErrorAction Stop | Out-Null
        $created = $true
        if (-not ([IO.File]::GetAttributes($link) -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Owned link did not expose its own reparse metadata'
        }
        $child = Join-Path $link 'leaf.toml'
        $cases = @(
            @{ Root = $configPrefix; Path = $link; Label = 'terminal' }
            @{ Root = $configPrefix; Path = $child; Label = 'ancestor' }
            @{ Root = ($link.TrimEnd($separator) + $separator); Path = $child; Label = 'root' }
        )
        foreach ($case in $cases) {
            $rejected = $false
            try {
                Assert-InitialConfigDestination $case.Root $case.Path $case.Label
            } catch {
                if ($_.Exception.Message -cne "config-file cannot follow a redirected target: $($case.Label)") { throw }
                $rejected = $true
            }
            if (-not $rejected) { throw "Metadata guard admitted a redirected $($case.Label)" }
        }
        if (@([IO.Directory]::EnumerateFileSystemEntries($target)).Count -ne 0) {
            throw 'Metadata guard wrote through the owned inert link'
        }
    } finally {
        if ($created) { [IO.Directory]::Delete($link, $false) }
    }
    if (-not ([IO.Directory]::Exists($target)) -or @([IO.Directory]::EnumerateFileSystemEntries($target)).Count -ne 0) {
        throw 'Removing the owned link changed its inert target'
    }
}

# Use the real resolver only; invalid device/dot names never become actual paths.
function Test-PortableConfigDestinations([string]$Folder) {
    $tokens = $null
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'scenario.ps1'), [ref]$tokens, [ref]$errors)
    $functions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq 'Resolve-ConfigDestination'
    }, $true))
    if ($errors.Count -or $functions.Count -ne 1) { throw 'Expected one config destination resolver' }
    . ([scriptblock]::Create($functions[0].Extent.Text))

    $previous = Get-Variable -Name configRoot -Scope Script -ErrorAction SilentlyContinue
    $hadPrevious = $null -ne $previous
    $previousValue = if ($hadPrevious) { $previous.Value } else { $null }
    $separator = [IO.Path]::DirectorySeparatorChar
    $config = [IO.Path]::GetFullPath((Join-Path $Folder 'portable-config'))
    $pathCmp = if ($IsWindows -or $PSVersionTable.PSEdition -eq 'Desktop') { [StringComparison]::OrdinalIgnoreCase } else { [StringComparison]::Ordinal }
    try {
        $script:configRoot = $config.TrimEnd($separator) + $separator
        foreach ($name in 'CON', 'prn.toml', 'dir/AuX.json', 'nul.txt', 'COM1', 'dir/com9.toml',
            'Lpt1.json', 'lpt9/file.toml', 'settings.', 'tree./leaf.toml', 'nested/leaf.') {
            $rejected = $false
            try {
                Resolve-ConfigDestination $name | Out-Null
            } catch {
                if ($_.Exception.Message -cne "config-file destination must use portable component names: $name") { throw }
                $rejected = $true
            }
            if (-not $rejected) { throw "Resolver admitted nonportable config destination: $name" }
        }
        # Preserve the prior parser grammar rather than broadening path admission.
        foreach ($name in '../escape.toml', '.hidden', 'name with space', 'dir\leaf.toml') {
            $rejected = $false
            try {
                Resolve-ConfigDestination $name | Out-Null
            } catch {
                if ($_.Exception.Message -cne "config-file destination must be a relative slash-separated path: $name") { throw }
                $rejected = $true
            }
            if (-not $rejected) { throw "Resolver admitted a path outside its original grammar: $name" }
        }
        foreach ($name in 'com0', 'COM10.toml', 'lpt0', 'LPT10.json', 'conifer/v1.2/settings.toml', 'ordinary.name.json') {
            $actual = Resolve-ConfigDestination $name
            $expected = [IO.Path]::GetFullPath((Join-Path $config $name))
            if ($actual -cne $expected) { throw "Valid portable config path changed: $name" }
        }
        if (Test-Path -LiteralPath $config) { throw 'Pure config resolver staged an actual path' }
    } finally {
        if ($hadPrevious) {
            Set-Variable -Name configRoot -Scope Script -Value $previousValue
        } else {
            Remove-Variable -Name configRoot -Scope Script -ErrorAction SilentlyContinue
        }
    }
}

# Read the real source resolver without running staging or reading through a link.
function Test-ConfigFixtureSources([string]$Folder) {
    $tokens = $null
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'scenario.ps1'), [ref]$tokens, [ref]$errors)
    $functions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq 'Resolve-ScenarioFixture'
    }, $true))
    if ($errors.Count -or $functions.Count -ne 1) { throw 'Expected one config source resolver' }
    . ([scriptblock]::Create($functions[0].Extent.Text))

    $priorRoot = Get-Variable -Name testsRoot -Scope Script -ErrorAction SilentlyContinue
    $priorDirectory = Get-Variable -Name scenarioDirectory -Scope Script -ErrorAction SilentlyContinue
    $hadRoot = $null -ne $priorRoot
    $hadDirectory = $null -ne $priorDirectory
    $rootValue = if ($hadRoot) { $priorRoot.Value } else { $null }
    $directoryValue = if ($hadDirectory) { $priorDirectory.Value } else { $null }
    $separator = [IO.Path]::DirectorySeparatorChar
    $pathCmp = if ($IsWindows -or $PSVersionTable.PSEdition -eq 'Desktop') { [StringComparison]::OrdinalIgnoreCase } else { [StringComparison]::Ordinal }

    $owned = Join-Path $Folder 'source-path-check'
    $tests = Join-Path $owned 'tests'
    $scenario = Join-Path $tests 'scenarios'
    $fixtures = Join-Path $tests 'fixtures'
    $outside = Join-Path $owned 'inert-target'
    [void][IO.Directory]::CreateDirectory($scenario)
    [void][IO.Directory]::CreateDirectory($fixtures)
    [void][IO.Directory]::CreateDirectory($outside)
    $regular = Join-Path $fixtures 'fixture.toml'
    $outsideFile = Join-Path $outside 'marker.toml'
    [IO.File]::WriteAllText($regular, 'source-owned')
    [IO.File]::WriteAllText($outsideFile, 'outside-owned')
    $normalRoot = $tests.TrimEnd($separator) + $separator
    $link = Join-Path $fixtures 'redirected'
    $fileLink = Join-Path $fixtures 'linked.toml'
    $kind = if ($IsWindows -or $PSVersionTable.PSEdition -eq 'Desktop') { 'Junction' } else { 'SymbolicLink' }
    $dirCreated = $false
    $fileCreated = $false

    try {
        $script:testsRoot = $normalRoot
        $script:scenarioDirectory = $scenario
        if ((Resolve-ScenarioFixture '../fixtures/fixture.toml') -cne $regular) {
            throw 'Normal relative fixture source changed'
        }
        $reject = @(
            @{ Source = '../fixtures/absent.toml'; Error = 'config-file fixture not found: ../fixtures/absent.toml' }
            @{ Source = '../fixtures'; Error = 'config-file fixture not found: ../fixtures' }
            @{ Source = '../../inert-target/marker.toml'; Error = 'config-file source must resolve under tests/: ../../inert-target/marker.toml' }
            @{ Source = $outsideFile; Error = "config-file source must be relative to the scenario: $outsideFile" }
        )
        foreach ($case in $reject) {
            $rejected = $false
            try { Resolve-ScenarioFixture $case.Source | Out-Null } catch {
                if ($_.Exception.Message -cne $case.Error) { throw }
                $rejected = $true
            }
            if (-not $rejected) { throw 'Invalid fixture source was admitted' }
        }

        # This target is outside the lexical tests subtree but entirely inside
        # the owned synthetic scratch. Never read or stage its bytes via link.
        New-Item -ItemType $kind -Path $link -Target $outside -ErrorAction Stop | Out-Null
        $dirCreated = $true
        if (-not ([IO.File]::GetAttributes($link) -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Owned source link did not expose reparse metadata'
        }
        $linkedCases = @(
            @{ Root = $normalRoot; Directory = $scenario; Source = '../fixtures/redirected/marker.toml' }
            @{ Root = ($link.TrimEnd($separator) + $separator); Directory = $link; Source = 'marker.toml' }
        )
        # A file symlink is also a leaf even when its target is within tests.
        # POSIX supports this inert link without Windows symlink privileges.
        if ($kind -eq 'SymbolicLink') {
            New-Item -ItemType SymbolicLink -Path $fileLink -Target $regular -ErrorAction Stop | Out-Null
            $fileCreated = $true
            $linkedCases += @{ Root = $normalRoot; Directory = $scenario; Source = '../fixtures/linked.toml' }
        }
        foreach ($case in $linkedCases) {
            $script:testsRoot = $case.Root
            $script:scenarioDirectory = $case.Directory
            $rejected = $false
            try { Resolve-ScenarioFixture $case.Source | Out-Null } catch {
                if ($_.Exception.Message -cne "config-file cannot follow a redirected source: $($case.Source)") { throw }
                $rejected = $true
            }
            if (-not $rejected) { throw "Source resolver admitted an owned redirected fixture: $($case.Source)" }
        }
    } finally {
        if ($fileCreated) { [IO.File]::Delete($fileLink) }
        if ($dirCreated) { [IO.Directory]::Delete($link, $false) }
        if ($hadRoot) { Set-Variable -Name testsRoot -Scope Script -Value $rootValue }
        else { Remove-Variable -Name testsRoot -Scope Script -ErrorAction SilentlyContinue }
        if ($hadDirectory) { Set-Variable -Name scenarioDirectory -Scope Script -Value $directoryValue }
        else { Remove-Variable -Name scenarioDirectory -Scope Script -ErrorAction SilentlyContinue }
    }
    if ([IO.File]::ReadAllText($regular) -cne 'source-owned' -or [IO.File]::ReadAllText($outsideFile) -cne 'outside-owned') {
        throw 'Owned direct source contents changed'
    }
}

function Test-FrozenConfig([string]$Folder) {
    $tokens = $null
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'scenario.ps1'), [ref]$tokens, [ref]$errors)
    $functions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq 'Set-ScenarioConfig'
    }, $true))
    if ($errors.Count -or $functions.Count -ne 1) { throw 'Expected one config staging helper' }
    . ([scriptblock]::Create($functions[0].Extent.Text))
    $live = Join-Path $Folder 'live.conf'
    foreach ($value in 'initial', 'changed', 'reloaded') {
        $source = Join-Path $Folder "$value.conf"
        [IO.File]::WriteAllText($source, $value)
        (Get-Item -LiteralPath $source).IsReadOnly = $true
        Set-ScenarioConfig $source $live -Initial:($value -eq 'initial')
        if ([IO.File]::ReadAllText($live) -cne $value -or (Get-Item -LiteralPath $live).IsReadOnly -or
            -not (Get-Item -LiteralPath $source).IsReadOnly -or [IO.File]::ReadAllText($source) -cne $value) {
            throw "Frozen config staging failed for $value"
        }
    }
}

# The receipt consumes the actual raw-log reader, not a test reimplementation.
function Test-PackagedAssetReceipt([string]$Folder) {
    $tokens = $null
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'scenario.ps1'), [ref]$tokens, [ref]$errors)
    if ($errors.Count -ne 0) { throw "Runner has parse errors: $errors" }
    $functions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq 'Get-PackagedAssetReceipt'
    }, $true))
    if ($functions.Count -ne 1) { throw 'Expected one raw-log receipt reader' }
    . ([scriptblock]::Create($functions[0].Extent.Text))

    $log = Join-Path $Folder 'receipt.log'
    $first = @('[scenario] packaged-assets-only=1 boot=1',
               '12:34:56  INFO Started server; took 0.5s',
               'moddedmc: skipped 3 optional release-jar asset(s) across 1 namespace(s) without local asset jars',
               '[scenario] normal-stop exit-code=0')
    $second = @('[scenario] packaged-assets-only=1 boot=2', 'Started server; took 0s', '[scenario] normal-stop exit-code=0')
    ($first + $second) | Set-Content -LiteralPath $log -Encoding utf8
    $receipt = Get-PackagedAssetReceipt $log 2
    if ($receipt.Boots -ne 2 -or $receipt.LogSha256 -cne (Get-FileHash -LiteralPath $log).Hash) {
        throw 'Receipt does not identify the exact complete raw log'
    }
    $negatives = @{
        empty = @()
        missing_mode = $first[1..3] + $second
        duplicate_mode = @($first[0]) + $first + $second
        wrong_mode = @('[scenario] packaged-assets-only=0 boot=1') + $first[1..3] + $second
        wrong_number = $first + @('[scenario] packaged-assets-only=1 boot=3') + $second[1..2]
        missing_ready = @($first[0], $first[2], $first[3]) + $second
        duplicate_ready = @($first[0], $first[1], $first[1], $first[2], $first[3]) + $second
        vanilla_ready = @($first[0], 'Done (1s)!', $first[3]) + $second
        missing_stop = $first[0..2] + $second
        nonzero_stop = $first + $second[0..1] + @('[scenario] normal-stop exit-code=7')
        missing_boot = $first
        extra_boot = $first + $second + @('[scenario] packaged-assets-only=1 boot=3')
        filtered = @('  ok: moddedmc: loaded 2 mods in 1ms', 'all checks passed')
        admitted = @('12:34:55  INFO moddedmc: using local fixture-private-marker.jar resource assets') + $first + $second
        split_path = @('moddedmc: using local fixture-private-marker', '.jar resource assets') + $first + $second
        failed = $first + $second + @('12:34:57  WARN moddedmc: cannot read local asset JAR fixture-private-marker.jar')
    }
    foreach ($name in $negatives.Keys) {
        [IO.File]::WriteAllText($log, [string]($negatives[$name] -join [Environment]::NewLine))
        $failure = $null
        try { $null = Get-PackagedAssetReceipt $log 2 }
        catch { $failure = $_.Exception.Message }
        if (-not $failure) { throw "Raw-log reader accepted $name receipt" }
        if ($name -in 'admitted', 'split_path', 'failed' -and ($failure -notmatch 'Local asset JAR admission or failure' -or
              $failure -match 'fixture-private-marker')) { throw "Unexpected fallback diagnostic: $failure" }
    }
    # The exact current native storage messages must fail in either ordinary
    # boot and even in the tail after the final normal stop.
    $storageFailures = @(
        'Failed to save dimension during shutdown: fixture-private-detail',
        'Failed to save maps during shutdown: fixture-private-detail',
        'Failed to save level.dat: fixture-private-detail',
        'Failed to save level.dat for minecraft:overworld: fixture-private-detail',
        'Failed to save world info: fixture-private-detail',
        'Failed to save maps: fixture-private-detail',
        'Failed to save player data: fixture-private-detail',
        'Failed to save player advancements: fixture-private-detail',
        'Failed flushing chunk data: fixture-private-detail',
        'Failed flushing entity data: fixture-private-detail',
        'Failed flushing due regions: fixture-private-detail',
        'Failed syncing idle regions: fixture-private-detail',
        'Failed writing Chunk to disk fixture-private-detail',
        'Failed writing region file: fixture-private-detail',
        'Failed to join map save task: fixture-private-detail',
        'Failed to join map save task during shutdown: fixture-private-detail'
    )
    foreach ($message in $storageFailures) {
        $line = "12:34:57  ERROR $message"
        foreach ($placement in 'first', 'second', 'tail') {
            if ($placement -eq 'first') {
                $candidate = $first[0..2] + @($line, $first[3]) + $second
            } elseif ($placement -eq 'second') {
                $candidate = $first + $second[0..1] + @($line, $second[2])
            } else {
                $candidate = $first + $second + @($line)
            }
            $candidate | Set-Content -LiteralPath $log -Encoding utf8
            $failure = $null
            try { $null = Get-PackagedAssetReceipt $log 2 }
            catch { $failure = $_.Exception.Message }
            if ($failure -cne 'Native storage failure reported in raw packaged-only scenario log') {
                throw "Unexpected storage diagnostic for ${placement}: $failure"
            }
        }
    }

    # Preserve the other receipt semantics. These are not current native
    # storage messages, even though they resemble earlier generic patterns.
    $lookalikes = @(
        'Failed to flush packets for client 1: fixture-private-detail',
        'Failed to flush socket: fixture-private-detail',
        'Failed to write chunk data id: fixture-private-detail',
        'Failed to write chunk data: fixture-private-detail',
        'Failed to write region: fixture-private-detail',
        'failed flushing chunk data: fixture-private-detail',
        'Failed to join map save task runner: fixture-private-detail'
    )
    ($first + $second + $lookalikes) | Set-Content -LiteralPath $log -Encoding utf8
    $receipt = Get-PackagedAssetReceipt $log 2
    if ($receipt.Boots -ne 2 -or $receipt.LogSha256 -cne (Get-FileHash -LiteralPath $log).Hash) {
        throw 'Nonstorage lookalikes changed the exact raw-log receipt'
    }
    ($first + $second) | Set-Content -LiteralPath $log -Encoding utf8
    $failure = $null
    try { $null = Get-PackagedAssetReceipt $log 2 -MaxBytes 8 }
    catch { $failure = $_.Exception.Message }
    if ($failure -notmatch 'outside the receipt bound') { throw 'Raw-log size bound did not fail' }
    [IO.File]::WriteAllBytes($log, [byte[]]@(0xff, 0xfe, 0xff))
    $failure = $null
    try { $null = Get-PackagedAssetReceipt $log 1 }
    catch { $failure = $_.Exception.Message }
    if (-not $failure) { throw 'Raw-log reader accepted invalid UTF-8' }
    Write-Host 'scenario packaged asset receipt reader test passed'
}

# Actual runner subprocesses carry no game or media bytes, and deliberately put
# a forbidden fallback line on the second boot's last output (stderr).
function Test-PackagedAssetsOnly([string]$Folder, [string]$Defaults, [string]$Scenario, [string]$Shell) {
    @('start', 'expect moddedmc: loaded sample ', 'stop') * 2 | Set-Content -LiteralPath $Scenario
    $stub = @'
if ($env:MODDEDMC_PACKAGED_ASSETS_ONLY -cne '1' -or $env:MODDEDMC_ASSET_JARS -or $env:RUST_LOG -cne 'info') { exit 41 }
$second = Test-Path -LiteralPath 'booted'
'yes' | Set-Content -LiteralPath 'booted'
New-Item -ItemType Directory -Force -Path 'mods/.cache' | Out-Null
[Console]::WriteLine('moddedmc: loaded sample 1.0 from mods/sample.mmc')
[Console]::WriteLine('moddedmc: loaded extra 1.0 from mods/extra.mmc')
[Console]::WriteLine('moddedmc: loaded 2 mods in 1ms')
[Console]::WriteLine('moddedmc: skipped 3 optional release-jar asset(s) across 1 namespace(s) without local asset jars')
[Console]::WriteLine('12:34:56  INFO Started server; took 0s')
if ([Console]::ReadLine() -cne 'stop') { exit 42 }
if ($second) {
    switch ('MODE') {
        'admitted' { [Console]::Error.WriteLine('moddedmc: using local fixture-private-marker.jar resource assets') }
        'failed' { [Console]::Error.WriteLine('moddedmc: cannot read local asset JAR fixture-private-marker.jar') }
    }
} else {
    switch ('MODE') {
        'raw' { [IO.File]::WriteAllText((Join-Path (Get-Location).Path 'mods/rogue.so'), 'synthetic text stub') }
        'directory' { New-Item -ItemType Directory -Path 'mods/rogue' | Out-Null }
    }
}
exit 0
'@
    $oldJars = $env:MODDEDMC_ASSET_JARS
    $oldMode = $env:MODDEDMC_PACKAGED_ASSETS_ONLY
    $oldLog = $env:RUST_LOG
    try {
        $env:MODDEDMC_ASSET_JARS = 'stock-provenance-test-never-open.jar'
        $env:MODDEDMC_PACKAGED_ASSETS_ONLY = 'parent-sentinel'
        $env:RUST_LOG = 'error'
        foreach ($mode in 'pass', 'admitted', 'failed') {
            $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($stub.Replace('MODE', $mode)))
            $options = @{
                Scenario = $Scenario; RunDir = "$relative/stock-$mode"; Exe = $Shell
                ExeArgs = "-NoProfile -EncodedCommand $encoded"; ModsDirectory = $Defaults
                RequiredMmcCount = 2; PackagedAssetsOnly = $true; Keep = $true
            }
            $report = @(& (Join-Path $PSScriptRoot 'scenario.ps1') @options 6>&1)
            $code = $LASTEXITCODE
            if ($env:MODDEDMC_ASSET_JARS -cne 'stock-provenance-test-never-open.jar' -or
                $env:MODDEDMC_PACKAGED_ASSETS_ONLY -cne 'parent-sentinel' -or $env:RUST_LOG -cne 'error') {
                throw 'Packaged-only runner changed the parent environment'
            }
            $raw = Join-Path (Join-Path $Folder "stock-$mode") 'scenario.log'
            $rawLines = Get-Content -LiteralPath $raw
            if (@($rawLines -match '^\[scenario\] packaged-assets-only=1 boot=').Count -ne 2 -or
                @($rawLines -cmatch '^\[scenario\] normal-stop exit-code=0$').Count -ne 2) {
                throw "Missing native boot/stop raw receipt in $mode"
            }
            if ($report -match 'fixture-private-marker' -or $report -match '\[scenario\] cached ') {
                throw "Packaged-only runner exposed an asset path or reused a cached receipt"
            }
            if ($mode -eq 'pass') {
                $hash = (Get-FileHash -LiteralPath $raw).Hash
                $expected = "[scenario] packaged-assets-only: 2 complete normal boots, 0 local asset JAR admission/failure lines, log SHA256=$hash"
                if ($code -ne 0 -or @($report | ForEach-Object { "$_" } | Where-Object { $_ -ceq $expected }).Count -ne 1) {
                    throw "Missing exact successful packaged-only receipt: $report"
                }
            } elseif ($code -ne 1 -or -not ($report -match 'FAIL: packaged asset receipt: Local asset JAR admission or failure') -or
                      -not ($rawLines -match 'fixture-private-marker.jar')) {
                throw "Expected raw-log fallback rejection for $mode"
            }
        }

        # A valid first boot may create the host's extraction cache, but not
        # introduce a raw native library or another direct mod-directory entry.
        foreach ($mode in 'raw', 'directory') {
            $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($stub.Replace('MODE', $mode)))
            $options.RunDir = "$relative/stock-$mode"
            $options.ExeArgs = "-NoProfile -EncodedCommand $encoded"
            $failure = $null
            try { & (Join-Path $PSScriptRoot 'scenario.ps1') @options 6>&1 | Out-Null }
            catch { $failure = $_.Exception.Message }
            $raw = Get-Content -LiteralPath (Join-Path $Folder "stock-$mode/scenario.log")
            if ($failure -notmatch 'exactly the declared regular .mmc archives' -or
                @($raw -match '^\[scenario\] packaged-assets-only=1 boot=').Count -ne 1 -or
                @($raw -cmatch '^\[scenario\] normal-stop exit-code=0$').Count -ne 1) {
                throw "Packaged-only runner admitted $mode after a valid first boot"
            }
        }

        # The runner must reject non-.mmc staging before starting or copying it;
        # this is a text stub, not a real archive.
        $jar = Join-Path $Folder 'not-an-archive.jar'
        [IO.File]::WriteAllText($jar, 'synthetic text stub')
        @("mods $relative/not-an-archive.jar", 'start', 'stop') | Set-Content -LiteralPath $Scenario
        $options.RunDir = "$relative/stock-reject-input"
        $failure = $null
        try { & (Join-Path $PSScriptRoot 'scenario.ps1') @options 6>&1 | Out-Null }
        catch { $failure = $_.Exception.Message }
        if ($failure -notmatch 'refuses non-regular or non-.mmc mod inputs' -or
            (Test-Path -LiteralPath (Join-Path $Folder 'stock-reject-input/mods/not-an-archive.jar'))) {
            throw 'Packaged-only runner admitted a non-.mmc mod input'
        }

        # Crash paths and unbalanced boot declarations cannot yield a receipt.
        foreach ($kind in 'crash', 'unbalanced') {
            $options.RunDir = "$relative/stock-$kind"
            $steps = if ($kind -eq 'crash') { @('start-crash host_before_durable_commit', 'await-crash') } else { @('start') }
            $steps | Set-Content -LiteralPath $Scenario
            $failure = $null
            try { & (Join-Path $PSScriptRoot 'scenario.ps1') @options 6>&1 | Out-Null }
            catch { $failure = $_.Exception.Message }
            if ($failure -notmatch 'requires.*normal start' -or
                  (Test-Path -LiteralPath (Join-Path $Folder "stock-$kind"))) {
                throw "Packaged-only runner admitted $kind boot declarations"
            }
        }

        # Existing worlds/cached receipts are never admitted, even with -Fresh.
        $options.RunDir = "$relative/stock-pass"
        $options.Fresh = $true
        $failure = $null
        try { & (Join-Path $PSScriptRoot 'scenario.ps1') @options 6>&1 | Out-Null }
        catch { $failure = $_.Exception.Message }
        if ($failure -notmatch 'fresh, absent RunDir' -or
            -not (Test-Path -LiteralPath (Join-Path $Folder 'stock-pass/scenario.log') -PathType Leaf)) {
            throw 'Packaged-only runner admitted or wiped an existing run'
        }
    } finally {
        $env:MODDEDMC_ASSET_JARS = $oldJars
        $env:MODDEDMC_PACKAGED_ASSETS_ONLY = $oldMode
        $env:RUST_LOG = $oldLog
    }
    Write-Host 'scenario packaged-only child environment and raw-log refusal test passed'
}

Test-TerminalRejectGuards
Test-BotReplacement

try {
    $explicit = Join-Path $scratch 'explicit'
    $defaults = Join-Path $scratch 'defaults'
    New-Item -ItemType Directory -Path $explicit, $defaults -Force | Out-Null
    Test-ConfigDestinations $scratch
    Test-InitialConfigRedirects $scratch
    Test-PortableConfigDestinations $scratch
    Test-ConfigFixtureSources $scratch
    Test-FrozenConfig $scratch
    [IO.File]::WriteAllText((Join-Path $explicit 'sample.mmc'), 'explicit archive')
    [IO.File]::WriteAllText((Join-Path $defaults 'sample.mmc'), 'scenario archive')
    [IO.File]::WriteAllText((Join-Path $defaults 'extra.mmc'), 'extra archive')
    $scenario = Join-Path $scratch 'scenario.txt'
    @("mods $relative/defaults/*.mmc", 'start', 'probe items execute if entity @e[type=minecraft:item]',
      'probe orbs execute if entity @e[type=minecraft:experience_orb]', 'stop') | Set-Content -LiteralPath $scenario

    $shell = (Get-Process -Id $PID).Path
    $stub = @'
[Console]::WriteLine('Started server; took 0s')
if ([Console]::ReadLine() -ne 'execute if entity @e[type=minecraft:item]') { exit 1 }
[Console]::WriteLine('System chat: Test passed. Count: 8750')
if ([Console]::ReadLine() -ne 'execute if entity @e[type=minecraft:experience_orb]') { exit 1 }
[Console]::WriteLine('Test passed, count: 1000')
if ([Console]::ReadLine() -ne 'stop') { exit 1 }
'@
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($stub))
    foreach ($mode in 'explicit', 'scenario') {
        $options = @{
            Scenario = $scenario
            RunDir = "$relative/$mode-run"
            Exe = $shell
            ExeArgs = "-NoProfile -EncodedCommand $encoded"
            Keep = $true
            NoCache = $true
        }
        if ($mode -eq 'explicit') { $options.ModsDirectory = $explicit }
        & (Join-Path $PSScriptRoot 'scenario.ps1') @options
        if ($LASTEXITCODE -ne 0) { throw "Scenario runner failed in $mode mode" }

        $output = Join-Path $root $options.RunDir
        $sampleSource = if ($mode -eq 'explicit') { $explicit } else { $defaults }
        $log = Get-Content -LiteralPath (Join-Path $output 'scenario.log')
        if ($log -notcontains '[probe] items=8750' -or $log -notcontains '[probe] orbs=1000') {
            throw 'Lost an entity count from a successful command'
        }
        foreach ($name in 'sample.mmc', 'extra.mmc') {
            $source = if ($name -eq 'sample.mmc') { $sampleSource } else { $defaults }
            $expected = (Get-FileHash -LiteralPath (Join-Path $source $name)).Hash
            $actual = (Get-FileHash -LiteralPath (Join-Path $output "mods/$name")).Hash
            if ($actual -cne $expected) { throw "$mode/$name staged SHA256 $actual, expected $expected" }
            if ($log -cnotcontains "[mods] SHA256 $actual $name") {
                throw "$mode/$name staged SHA256 $actual is missing from scenario.log"
            }
            Write-Host "$mode/$name staged and reported SHA256 $actual"
        }
    }
    $driver = Join-Path $PSScriptRoot 'survival-playthrough.ps1'
    $artifacts = @{ Harness = $shell; ServerJar = $shell; Subject = $shell; Bot = $shell }
    try {
        & $driver @artifacts -Stage enchanting
        throw 'Headless enchanting silently passed'
    } catch {
        if ($_.Exception.Message -notmatch 'enchanting requires -Client') { throw }
    }

    # Exercise an actual restart-stage dispatch outside the old allowlist.
    # Intercept the child command here; the real scenario runner is tested below.
    $dispatch = @{ folder = $null; count = 0 }
    function powershell.exe {
        $path = $args[[array]::IndexOf($args, '-Scenario') + 1]
        $dispatch.folder = Split-Path $path -Parent
        $dispatch.count = $args[[array]::IndexOf($args, '-RequiredMmcCount') + 1]
        $global:LASTEXITCODE = 0
    }
    try {
        & $driver @artifacts -Stage villager-trade -Mods $defaults
        if ($dispatch.count -ne 2) { throw 'Restart stage omitted its two-package guard' }
    } finally {
        if ($dispatch.folder -and (Split-Path $dispatch.folder -Parent) -eq (Join-Path $root 'run/survival-playthrough') -and
            (Split-Path $dispatch.folder -Leaf) -match '^\d{8}-\d{6}-[a-f0-9]{8}$') {
            Remove-Item -LiteralPath $dispatch.folder -Recurse -Force
        }
    }

    # A good first boot cannot cover a missing or substituted package on
    # restart. Checking the package list must leave the fixture's cursor intact.
    @('start', 'expect moddedmc: loaded sample ', 'stop') * 2 | Set-Content -LiteralPath $scenario
    $stub = @'
$second = Test-Path -LiteralPath 'booted'
'yes' | Set-Content -LiteralPath 'booted'
$mode = if ($second) { 'MODE' } else { 'pass' }
[Console]::WriteLine('moddedmc: loaded sample 1.0 from mods/sample.mmc')
if ($mode -ne 'missing') {
    $file = if ($mode -eq 'wrong') { 'other.mmc' } else { 'extra.mmc' }
    [Console]::WriteLine("moddedmc: loaded extra 1.0 from mods/$file")
}
$count = if ($mode -eq 'total') { 1 } else { 2 }
[Console]::WriteLine("moddedmc: loaded $count mods in 1ms")
[Console]::WriteLine('Started server; took 0s')
if ([Console]::ReadLine() -ne 'stop') { exit 1 }
if ($mode -eq 'inactive') { [Console]::WriteLine('moddedmc: extra failed to register (code 1); its content is disabled') }
'@
    $failures = @{
        missing = 'Missing packages: extra\.mmc'
        wrong = 'Unexpected or repeated package: other\.mmc'
        total = 'Expected 2 loaded mods this boot'
        inactive = 'moddedmc: extra failed to register'
    }
    foreach ($mode in 'pass', 'missing', 'wrong', 'total', 'inactive') {
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($stub.Replace('MODE', $mode)))
        $options = @{
            Scenario = $scenario; RunDir = "$relative/boot-$mode"; Exe = $shell
            ExeArgs = "-NoProfile -EncodedCommand $encoded"; ModsDirectory = $defaults
            RequiredMmcCount = 2; NoCache = $true
        }
        $report = @(& (Join-Path $PSScriptRoot 'scenario.ps1') @options 6>&1)
        if ($mode -eq 'pass' -and $LASTEXITCODE -eq 0 -and @($report -match 'ok: .*loaded sample ').Count -eq 2) { continue }
        if ($mode -ne 'pass' -and $LASTEXITCODE -eq 1 -and ($report -match "FAIL: $($failures[$mode])")) { continue }
        throw "Unexpected registration result for ${mode}: $report"
    }
    Test-PackagedAssetReceipt $scratch
    Test-PackagedAssetsOnly $scratch $defaults $scenario $shell
    Write-Host 'scenario mod staging test passed'
} finally {
    if (Test-Path -LiteralPath $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
}
