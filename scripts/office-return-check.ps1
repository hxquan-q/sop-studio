<#
Excel 回收验收：从配方生成一个修订，用办公软件打开改存后收回，看门禁是否给出应有结论。

需要：已构建的 sop 命令行、导出夹具目录、本机 WPS（COM 名 KET.Application）；
给出 -Soffice 时另测 LibreOffice 直接另存。

  .\scripts\office-return-check.ps1 -Fixtures <夹具目录> -Work <临时目录> [-Soffice <soffice.com>]

四种情形及应有结论：
  WPS 仅保存          门禁 Ready，复审 Pass（包内部重排不算改动）
  LibreOffice 仅保存  门禁 NeedsConfirmation，只列出真实的列宽和形状位置变化
  WPS 改一段文字      新文字保留，复审 NeedsReview，需确认后才能署名
  WPS 删工艺参数      门禁 Blocked
#>
param(
  [Parameter(Mandatory)] [string] $Fixtures,
  [Parameter(Mandatory)] [string] $Work,
  [string] $Sop,
  [string] $Soffice,
  [string] $Sheet = 'A05',
  [string] $TextCell = 'A38',
  [string] $ParameterCell = 'M38'
)
$ErrorActionPreference = 'Stop'
$Fixtures = (Resolve-Path -LiteralPath $Fixtures).Path
if (-not $Sop) { $Sop = Join-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) '..\target\debug\sop.exe' }
$Sop = (Resolve-Path -LiteralPath $Sop).Path
$project = (Get-Content -Raw -Encoding utf8 (Join-Path $Fixtures 'project.json') | ConvertFrom-Json).id
if (Test-Path -LiteralPath $Work) { Remove-Item -LiteralPath $Work -Recurse -Force }
New-Item -ItemType Directory -Path $Work | Out-Null
$Work = (Resolve-Path -LiteralPath $Work).Path

function New-Generated([string] $name) {
  $store = Join-Path $Work "$name-store"
  & $Sop import --store $store $Fixtures | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "导入失败：$name" }
  $out = & $Sop generate --store $store $project
  if ($LASTEXITCODE -ne 0) { throw "生成失败：$name" }
  $sha = [regex]::Match(($out -join "`n"), '修订 \d+\s+([0-9a-f]{64})').Groups[1].Value
  $file = Get-ChildItem -LiteralPath (Join-Path $store 'projects') -Recurse -Filter "$sha.xlsx" | Select-Object -First 1
  @{ Store = $store; File = $file.FullName }
}

function Save-WithWps([string] $src, [string] $dst, [scriptblock] $edit) {
  $app = New-Object -ComObject KET.Application
  $app.Visible = $false
  $app.DisplayAlerts = $false
  try {
    $wb = $app.Workbooks.Open($src)
    if ($edit) { & $edit $wb.Worksheets.Item($Sheet) }
    $wb.SaveAs($dst, 51)
    $wb.Close($false)
  } finally {
    $app.Quit()
    [void][Runtime.InteropServices.Marshal]::ReleaseComObject($app)
  }
}

function Submit-Return($generated, [string] $file, [string] $title) {
  Write-Output "== $title"
  & $Sop upload --store $generated.Store $project $file | ForEach-Object { $_ -replace '[0-9a-f]{64}', '<sha>' }
}

$g = New-Generated 'wps-save'
Save-WithWps $g.File (Join-Path $Work 'wps-save.xlsx') $null
Submit-Return $g (Join-Path $Work 'wps-save.xlsx') 'WPS 仅保存'

if ($Soffice) {
  $g = New-Generated 'lo-save'
  $outDir = Join-Path $Work 'lo'
  $loProfile = ([Uri](Join-Path $Work 'lo-profile')).AbsoluteUri
  & $Soffice --headless --norestore "-env:UserInstallation=$loProfile" --convert-to 'xlsx:Calc MS Excel 2007 XML' --outdir $outDir $g.File | Out-Null
  $converted = Get-ChildItem -LiteralPath $outDir -Filter *.xlsx | Select-Object -First 1
  Submit-Return $g $converted.FullName 'LibreOffice 仅保存'
}

$g = New-Generated 'wps-edit'
Save-WithWps $g.File (Join-Path $Work 'wps-edit.xlsx') { param($ws) $c = $ws.Range($TextCell); $c.Value2 = [string]$c.Value2 + '（复核追加）' }
Submit-Return $g (Join-Path $Work 'wps-edit.xlsx') 'WPS 改一段文字'

$g = New-Generated 'wps-delete'
Save-WithWps $g.File (Join-Path $Work 'wps-delete.xlsx') { param($ws) $ws.Range($ParameterCell).Value2 = '' }
Submit-Return $g (Join-Path $Work 'wps-delete.xlsx') 'WPS 删工艺参数'
