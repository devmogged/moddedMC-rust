# Resolve the local offline build before a new cohort records its immutable pin.
param([Parameter(Mandatory)] [string]$Java)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'client-companion-artifact.ps1')
$root = Split-Path $PSScriptRoot -Parent
$companion = Join-Path $root 'companion'
$jdk = Split-Path (Split-Path $Java -Parent) -Parent
if (-not (Test-Path -LiteralPath (Join-Path $jdk 'bin/javac') -PathType Leaf)) {
    throw 'Offline client requires the provisioned shared Java 25 JDK.'
}
$version = Get-StockJavaVersion $Java
$env:JAVA_HOME = $jdk
$offline = @(Get-StockOfflineGradleArgs $root $false)
$base = @(Get-StockGradleArgs (Join-Path $companion 'gradle/wrapper/gradle-wrapper.jar') $offline)
$lock = Enter-CompanionArtifactLock $companion
try {
    $artifact = Get-StockCompanionBuild $companion $jdk $version $true {
        param($GradleTasks)
        $arguments = $base + $GradleTasks
        & $Java @arguments | ForEach-Object { [Console]::Error.WriteLine($_) }
        return $LASTEXITCODE
    }
    [Console]::Error.WriteLine("Stock Companion $($artifact.Origin) before pinning.")
    $artifact.Record.jar_sha256
} finally { $lock.Dispose() }
