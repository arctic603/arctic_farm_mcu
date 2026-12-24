#!/usr/bin/env bash
# 全量重新导出：DRC / Gerber / Drill / Pos / BOM / Netlist / PDF / SVG
set -u
cd "$(dirname "$0")/.." || exit 1
K="F:/Kicad/bin/kicad-cli.exe"
LOG=_export.log
: > "$LOG"

run() { echo "### $*" >> "$LOG"; "$@" >> "$LOG" 2>&1; echo "  exit=$?" >> "$LOG"; }

run "$K" pcb drc --severity-all --format json -o _drc_final.json \
      --schematic-parity --refill-zones --save-board --all-track-errors pcb/Arctic603.kicad_pcb

run "$K" sch erc --severity-all --format json -o _erc_final.json pcb/Arctic603.kicad_sch

run "$K" pcb export gerbers -o fab/gerber \
      --layers "F.Cu,B.Cu,F.Silkscreen,B.Silkscreen,F.Mask,B.Mask,F.Paste,B.Paste,Edge.Cuts,F.Fab,B.Fab" \
      --generate-jobfile --check-zones --subtract-soldermask \
      pcb/Arctic603.kicad_pcb

run "$K" pcb export drill -o fab/drill --format excellon --excellon-separate-th \
      --excellon-units mm --generate-report --report-path fab/drill/Arctic603-drill-report.txt \
      pcb/Arctic603.kicad_pcb

run "$K" pcb export pos -o fab/pos/Arctic603-pos.csv --format csv --units mm --side both \
      pcb/Arctic603.kicad_pcb

run "$K" sch export bom -o fab/bom/Arctic603-bom.csv \
      --fields "Reference,Value,Footprint,Datasheet,QUANTITY" \
      --labels "Refs,Value,Footprint,Datasheet,Qty" \
      --group-by "Value,Footprint,Datasheet" --sort-field Reference \
      pcb/Arctic603.kicad_sch

run "$K" sch export netlist --format kicadxml -o fab/bom/Arctic603.net pcb/Arctic603.kicad_sch

run "$K" pcb export pdf -o docs/preview/Arctic603_v11.pdf \
      --mode-single --layers "F.Cu,B.Cu,F.Silkscreen,B.Silkscreen,F.Mask,B.Mask,Edge.Cuts" \
      pcb/Arctic603.kicad_pcb

run "$K" pcb export pdf -o docs/preview/Arctic603_v11_bottom.pdf \
      --mode-single --layers "B.Cu,B.Silkscreen,B.Mask,Edge.Cuts" \
      pcb/Arctic603.kicad_pcb

run "$K" pcb export svg -o docs/preview --side front --exclude-drawing-sheet \
      pcb/Arctic603.kicad_pcb

run "$K" pcb export svg -o docs/preview --side back --exclude-drawing-sheet \
      pcb/Arctic603.kicad_pcb

echo DONE >> "$LOG"