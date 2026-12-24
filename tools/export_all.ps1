$ErrorActionPreference = 'Continue'
$base = "C:\Users\yixuan.sun\WorkBuddy\2026-12-23-09-07-52\Arctic603_v11"
$k    = "F:\Kicad\bin\kicad-cli.exe"
$pcb  = Join-Path $base "pcb\Arctic603.kicad_pcb"
$sch  = Join-Path $base "pcb\Arctic603.kicad_sch"

function Step($label, [scriptblock]$sb) {
    Write-Output "===== $label ====="
    & $sb
    Write-Output "rc=$LASTEXITCODE"
    Write-Output ""
}

Step "DRC" {
    & $k pcb drc --severity-all --format json -o (Join-Path $base '_drc_final.json') --schematic-parity --refill-zones --save-board --all-track-errors $pcb
}
Step "ERC" {
    & $k sch erc --severity-all --format json -o (Join-Path $base '_erc_final.json') $sch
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
Step "PDF-FRONT" {
    & $k pcb export pdf -o (Join-Path $base 'docs\preview\Arctic603_v11.pdf') --mode-single --layers "F.Cu,F.Silkscreen,F.Mask,Edge.Cuts" --subtract-soldermask $pcb
}
Step "PDF-BOTTOM" {
    & $k pcb export pdf -o (Join-Path $base 'docs\preview\Arctic603_v11_bottom.pdf') --mode-single --layers "B.Cu,B.Silkscreen,B.Mask,Edge.Cuts" --mirror $pcb
}
Step "SVG-FRONT" {
    & $k pcb export svg --mode-single -o (Join-Path $base 'docs\preview\front.svg') --layers "F.Cu,F.Silkscreen,F.Mask,Edge.Cuts" --subtract-soldermask --page-size-mode 2 --exclude-drawing-sheet $pcb
}
Step "SVG-BACK" {
    & $k pcb export svg --mode-single -o (Join-Path $base 'docs\preview\back.svg') --layers "B.Cu,B.Silkscreen,B.Mask,Edge.Cuts" --subtract-soldermask --mirror --page-size-mode 2 --exclude-drawing-sheet $pcb
}

Write-Output "===== RESULT FILES ====="
foreach ($d in @('fab\gerber','fab\drill','fab\pos','fab\bom','docs\preview')) {
    Write-Output "--- $d ---"
    Get-ChildItem (Join-Path $base $d) | Select-Object Name, Length, LastWriteTime | Format-Table -AutoSize | Out-String | Write-Output
}
Write-Output "ALL DONE"