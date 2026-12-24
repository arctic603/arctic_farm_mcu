# Arctic603 一键重导：DRC / ERC / Gerber / Drill / Pos / BOM / Netlist
# 用法：powershell -ExecutionPolicy Bypass -File tools/export_v12.ps1
# 所有路径相对仓库根目录，克隆到任意位置均可直接运行。
$ErrorActionPreference = 'Continue'
$base = Split-Path -Parent $PSScriptRoot          # 仓库根目录
$k    = "F:\Kicad\bin\kicad-cli.exe"
$pcb  = Join-Path $base "hardware\pcb\Arctic603.kicad_pcb"
$sch  = Join-Path $base "hardware\pcb\Arctic603.kicad_sch"

function Step($label, [scriptblock]$sb) {
    Write-Output "===== $label ====="
    & $sb
    Write-Output "rc=$LASTEXITCODE"
    Write-Output ""
}

Step "DRC" {
    & $k pcb drc --severity-all --format json -o (Join-Path $base 'docs\drc_report.json') --schematic-parity --refill-zones --save-board --all-track-errors $pcb
}
Step "ERC" {
    & $k sch erc --severity-all --format json -o (Join-Path $base 'docs\erc_report.json') $sch
}
Step "GERBERS" {
    & $k pcb export gerbers -o (Join-Path $base 'fab\gerber') --layers "F.Cu,B.Cu,F.Silkscreen,B.Silkscreen,F.Mask,B.Mask,F.Paste,B.Paste,Edge.Cuts,F.Fab,B.Fab" --check-zones --subtract-soldermask $pcb
}
Step "DRILL" {
    & $k pcb export drill -o (Join-Path $base 'fab\drill') --format excellon --excellon-separate-th --excellon-units mm --generate-report --report-path (Join-Path $base 'fab\drill\Arctic603-drill-report.txt') $pcb
}
Step "POS" {
    & $k pcb export pos -o (Join-Path $base 'fab\pos\Arctic603-pos.csv') --format csv --units mm --side both $pcb
}
Step "BOM" {
    & $k sch export bom -o (Join-Path $base 'fab\bom\Arctic603-bom.csv') --fields "Reference,Value,Footprint,Datasheet,QUANTITY" --labels "Refs,Value,Footprint,Datasheet,Qty" --group-by "Value,Footprint,Datasheet" --sort-field Reference $sch
}
Step "NETLIST" {
    & $k sch export netlist --format kicadxml -o (Join-Path $base 'fab\bom\Arctic603.net') $sch
}

Write-Output "===== RESULT FILES ====="
foreach ($d in @('fab\gerber','fab\drill','fab\pos','fab\bom')) {
    Write-Output "--- $d ---"
    Get-ChildItem (Join-Path $base $d) | Select-Object Name, Length, LastWriteTime | Format-Table -AutoSize | Out-String | Write-Output
}
Write-Output "ALL DONE"