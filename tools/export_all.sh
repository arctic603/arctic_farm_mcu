#!/usr/bin/env bash
# 全量重新导出：DRC / ERC / Gerber / Drill / Pos / BOM / Netlist / PDF / SVG
# 用法：bash tools/export_all.sh（可在任意目录执行，脚本自动切到仓库根）
set -u
cd "$(dirname "$0")/.." || exit 1
K="F:/Kicad/bin/kicad-cli.exe"
PCB="hardware/pcb/Arctic603.kicad_pcb"
SCH="hardware/pcb/Arctic603.kicad_sch"
LOG=_export.log
: > "$LOG"

run() { echo "### $*" >> "$LOG"; "$@" >> "$LOG" 2>&1; echo "  exit=$?" >> "$LOG"; }

run "$K" pcb drc --severity-all --format json -o docs/drc_report.json \
      --schematic-parity --refill-zones --save-board --all-track-errors "$PCB"

run "$K" sch erc --severity-all --format json -o docs/erc_report.json "$SCH"

run "$K" pcb export gerbers -o fab/gerber \
      --layers "F.Cu,B.Cu,F.Silkscreen,B.Silkscreen,F.Mask,B.Mask,F.Paste,B.Paste,Edge.Cuts,F.Fab,B.Fab" \
      --generate-jobfile --check-zones --subtract-soldermask \
      "$PCB"

run "$K" pcb export drill -o fab/drill --format excellon --excellon-separate-th \
      --excellon-units mm --generate-report --report-path fab/drill/Arctic603-drill-report.txt \
      "$PCB"

run "$K" pcb export pos -o fab/pos/Arctic603-pos.csv --format csv --units mm --side both \
      "$PCB"

run "$K" sch export bom -o fab/bom/Arctic603-bom.csv \
      --fields "Reference,Value,Footprint,Datasheet,QUANTITY" \
      --labels "Refs,Value,Footprint,Datasheet,Qty" \
      --group-by "Value,Footprint,Datasheet" --sort-field Reference \
      "$SCH"

run "$K" sch export netlist --format kicadxml -o fab/bom/Arctic603.net "$SCH"

run "$K" pcb export pdf -o docs/preview/Arctic603_v12_front.pdf \
      --mode-single --layers "F.Cu,F.Silkscreen,F.Mask,Edge.Cuts" --subtract-soldermask \
      "$PCB"

run "$K" pcb export pdf -o docs/preview/Arctic603_v12_bottom.pdf \
      --mode-single --layers "B.Cu,B.Silkscreen,B.Mask,Edge.Cuts" --mirror \
      "$PCB"

run "$K" pcb export svg -o docs/preview --mode-single --page-size-mode 2 \
      --layers "F.Cu,F.Silkscreen,F.Mask,Edge.Cuts" --subtract-soldermask \
      --exclude-drawing-sheet "$PCB"

run "$K" pcb export svg -o docs/preview --mode-single --page-size-mode 2 \
      --layers "B.Cu,B.Silkscreen,B.Mask,Edge.Cuts" --subtract-soldermask \
      --mirror --exclude-drawing-sheet "$PCB"

echo DONE >> "$LOG"