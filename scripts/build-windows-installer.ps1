<#
由 183 编出的两个 exe 组装 Windows 交付件：免安装 zip、NSIS 安装程序与 SHA256SUMS.txt。
随附引擎按 scripts/sidecars.json 与 scripts/viewer-engine.json 核对压缩包和可执行文件摘要，
任何一项不符立即中止。
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$DesktopExe,
    [Parameter(Mandatory)][string]$CliExe,
    [Parameter(Mandatory)][string]$OutDir,
    [string]$Commit = "",
    [string]$Version = "0.1.0",
    [string]$SidecarArchiveDir = $env:SIDECAR_ARCHIVE_DIR,
    [string]$SolidcraftArchive = $env:SOLIDCRAFT_CLI_ARCHIVE,
    [string]$SkillsDir = "",
    [string]$MakeNsis = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$root = Split-Path -Parent $PSScriptRoot
$desktopSrc = Join-Path $root "apps/desktop-tauri"
$manifestPath = Join-Path $root "scripts/sidecars.json"
$viewerPath = Join-Path $root "scripts/viewer-engine.json"

function Get-Sha256([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Assert-Sha256([string]$Path, [string]$Expected, [string]$What) {
    $actual = Get-Sha256 $Path
    if ($actual -ne $Expected.ToLowerInvariant()) {
        throw "$What 的 SHA-256 不符：应为 $Expected，实际 $actual（$Path）"
    }
}

if (-not $Commit) {
    $Commit = (git -C $root log -1 --format=%h --abbrev=7 -- . ':(exclude).github').Trim()
}
if (-not $Commit) { throw "无法确定提交号，请用 -Commit 指定" }

$desktopExe = (Resolve-Path -LiteralPath $DesktopExe).Path
$cliExe = (Resolve-Path -LiteralPath $CliExe).Path
if (-not $SkillsDir) { $SkillsDir = Join-Path $root "skills" }
$SkillsDir = (Resolve-Path -LiteralPath $SkillsDir).Path
if (-not $SidecarArchiveDir) {
    $SidecarArchiveDir = Join-Path $root ".cache/sidecars"
}

if (-not $MakeNsis) {
    $command = Get-Command makensis.exe -ErrorAction SilentlyContinue
    if ($command) { $MakeNsis = $command.Source }
    elseif (Test-Path "${env:ProgramFiles(x86)}\NSIS\makensis.exe") {
        $MakeNsis = "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
    }
    else { throw "找不到 makensis.exe，请用 -MakeNsis 指定" }
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$name = "SOP-Studio-$Commit"
$portableName = "$name-portable"

$manifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding utf8 | ConvertFrom-Json
$entries = @($manifest.PSObject.Properties | ForEach-Object { $_.Value } | ForEach-Object { $_ })
$viewer = Get-Content -LiteralPath $viewerPath -Raw -Encoding utf8 | ConvertFrom-Json

$scratch = Join-Path ([IO.Path]::GetTempPath()) ("sop-pkg-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $scratch | Out-Null
$tar = Join-Path $env:SystemRoot "System32\tar.exe"
if (-not (Test-Path $tar)) { throw "找不到 Windows 自带的 tar：$tar" }

try {
    $engines = @{}
    foreach ($entry in $entries) {
        $file = [IO.Path]::GetFileName(([uri]$entry.archive.url).AbsolutePath)
        $archive = $null
        if ($entry.name -eq "solidcraft-cli" -and $SolidcraftArchive) { $archive = $SolidcraftArchive }
        elseif ($SidecarArchiveDir) { $archive = Join-Path $SidecarArchiveDir $file }
        if (-not $archive -or -not (Test-Path -LiteralPath $archive)) {
            throw "缺少 $($entry.name) 的压缩包：$file（可用 -SidecarArchiveDir / -SolidcraftArchive 指定）"
        }
        $archive = (Resolve-Path -LiteralPath $archive).Path
        Assert-Sha256 $archive $entry.archive.sha256 "$file"
        Write-Host "压缩包核对通过：$file"

        $dir = Join-Path $scratch $entry.name
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        & $tar -xf $archive -C $dir $entry.exe.path @($entry.licenses)
        if ($LASTEXITCODE -ne 0) { throw "解压 $file 失败" }

        $exe = Join-Path $dir $entry.exe.path
        Assert-Sha256 $exe $entry.exe.sha256 "$($entry.name) $($entry.version) 的可执行文件"
        $engines[$entry.name] = @{ Exe = $exe; Licenses = $dir; Version = $entry.version }
        Write-Host "可执行文件核对通过：$($entry.name) $($entry.version)"
    }

    if ($engines["solidcraft-cli"].Version -ne $viewer.version) {
        throw "viewer-engine.json 的版本与 sidecars.json 不一致"
    }
    Assert-Sha256 $engines["solidcraft-cli"].Exe $viewer.sha256 "viewer-engine.json 的 solidcraft-cli"

    $stage = Join-Path $scratch "stage"
    New-Item -ItemType Directory -Force -Path $stage | Out-Null
    Copy-Item -LiteralPath $desktopExe -Destination (Join-Path $stage "sop-studio-desktop.exe")
    $loader = Join-Path (Split-Path -Parent $desktopExe) "WebView2Loader.dll"
    if (-not (Test-Path -LiteralPath $loader)) { throw "缺少 WebView2Loader.dll：应位于 $loader" }
    Copy-Item -LiteralPath $loader -Destination (Join-Path $stage "WebView2Loader.dll")
    Copy-Item -LiteralPath $cliExe -Destination (Join-Path $stage "sop.exe")
    Copy-Item -LiteralPath $engines["rebon"].Exe -Destination (Join-Path $stage "rebon.exe")
    Copy-Item -LiteralPath $engines["solidcraft-cli"].Exe -Destination (Join-Path $stage "solidcraft-cli.exe")
    Copy-Item -LiteralPath $SkillsDir -Destination (Join-Path $stage "skills") -Recurse
    New-Item -ItemType Directory -Force -Path (Join-Path $stage "licenses") | Out-Null
    foreach ($entry in $entries) {
        $target = Join-Path $stage ("licenses/" + $entry.name)
        New-Item -ItemType Directory -Force -Path $target | Out-Null
        foreach ($license in $entry.licenses) {
            $path = Join-Path $engines[$entry.name].Licenses $license
            Copy-Item -LiteralPath $path -Destination (Join-Path $target ([IO.Path]::GetFileName($license)))
        }
    }
    Set-Content -LiteralPath (Join-Path $stage "BUILD-COMMIT.txt") -Value $Commit -NoNewline -Encoding ascii

    $portableRoot = Join-Path $OutDir $portableName
    if (Test-Path $portableRoot) { Remove-Item -LiteralPath $portableRoot -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $portableRoot | Out-Null
    Copy-Item -Path (Join-Path $stage "*") -Destination $portableRoot -Recurse
    $zip = Join-Path $OutDir "$portableName.zip"
    if (Test-Path $zip) { Remove-Item -LiteralPath $zip -Force }
    Compress-Archive -Path $portableRoot -DestinationPath $zip -CompressionLevel Optimal
    Write-Host "已生成便携包：$zip"

    $setup = Join-Path $OutDir "$name-setup.exe"
    if (Test-Path $setup) { Remove-Item -LiteralPath $setup -Force }
    $nsi = Join-Path $desktopSrc "installer/sop-studio.nsi"
    & $MakeNsis /V2 "/DSTAGE=$stage" "/DOUTFILE=$setup" "/DVERSION=$Version" "/DCOMMIT=$Commit" $nsi
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $setup)) { throw "makensis 失败，退出码 $LASTEXITCODE" }
    Write-Host "已生成安装程序：$setup"

    $sums = @($zip, $setup) | ForEach-Object {
        "{0}  {1}" -f (Get-Sha256 $_), (Split-Path -Leaf $_)
    }
    $sumsPath = Join-Path $OutDir "SHA256SUMS.txt"
    Set-Content -LiteralPath $sumsPath -Value $sums -Encoding ascii
    Get-Content -LiteralPath $sumsPath
}
finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}
