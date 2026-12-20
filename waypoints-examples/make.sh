#!/bin/bash
# make.sh: the before and after pictures of the three guide scenes (tests/scenes/guide_*.json) and of two
# scoots on dock, drawn from astar's own copper by draw.py. Needs target/release/astar and rsvg-convert. Run from the repo's top.
set -u
A=target/release/astar; D=waypoints-examples; T=$(mktemp -d)
pic() { # NAME SCENE TITLE [guide flags...]
    local name=$1 scene=$2 title=$3; shift 3
    if [ $# = 0 ]; then
        $A route tests/scenes/$scene.json $T/$name.json --nets S 2> $D/$name.txt
        python3 $D/draw.py tests/scenes/$scene.json $T/$name.json $D/$name.svg --title "$title"
    else
        $A guide tests/scenes/$scene.json $T/$name.json --net S --from S1.1 --to S2.1 "$@" 2> $D/$name.txt
        local marks=(); local on=0
        for a in "$@"; do case "$a" in --through) on=1 ;; --*) on=0 ;; *) [ $on = 1 ] && marks+=("$a") ;; esac; done
        python3 $D/draw.py tests/scenes/$scene.json $T/$name.json $D/$name.svg --title "$title" --mark "${marks[@]}"
    fi
    rsvg-convert -w 1100 $D/$name.svg -o $D/$name.png
}
pic 1-round-before guide_round "1 before: astar route --nets S. Round the wall's foot, on the front: 19.6 mm"
pic 1-round-after  guide_round "1 after: astar guide ... --through 10,3@B.Cu. Under the wall on the back: 16 mm, two vias" --through 10,3@B.Cu
pic 2-soft-before  guide_soft  "2 before: astar route --nets S. Below X1, across X1's way down to X2"
pic 2-soft-after   guide_soft  "2 after: astar guide ... --through 5,6 8,6. Checkpoint 2 is 0.1 mm off X1, inside its clearance" --through 5,6 8,6
pic 2-soft-moved   guide_soft  "2 moved: astar guide ... --through 8,6.4@F.Cu. Given on X1 itself: moved 0.6 mm to where a track can come" --through 8,6.4@F.Cu
pic 3-shut-before  guide_shut  "3 before: astar route --nets S. Round the ring of keep-out"
pic 3-shut-after   guide_shut  "3 after: astar guide ... --through 5,4 10,6 15,8. Leg 2 has no way: said, nothing laid, exit 1" --through 5,4 10,6 15,8

# scoot: dock as astar itself routes it, then a part and a stretch of a track moved aside (astar scoot).
# What the scoot changed is green, with its middle line; the rest is the board as it was.
$A route corpus/boards/dock/dock.kicad_pcb -o $T/dock.kicad_pcb 2> /dev/null
echo '{"nets":[],"notes":[]}' > $T/none.json
shot() { # NAME BOARD TITLE BOX ZOOM [BASE.scene.json]
    $A scene $2 -o $T/$1.scene.json 2> /dev/null
    python3 $D/draw.py $T/$1.scene.json $T/none.json $D/$1.svg --title "$3" --box $4 --zoom $5 ${6:+--base $6}
    rsvg-convert -w 1100 $D/$1.svg -o $D/$1.png
}
shot 4-scoot-part-before $T/dock.kicad_pcb "4 before: dock as astar routes it, round C1" 16.5,13.5,23,18.5 150
$A scoot $T/dock.kicad_pcb -o $T/c1.kicad_pcb --part C1 --by 0.5,0 2> $D/4-scoot-part-after.txt
shot 4-scoot-part-after $T/c1.kicad_pcb "4 after: astar scoot --part C1 --by 0.5,0. Three tracks cut 1 mm back and laid again; its ground via went with it" 16.5,13.5,23,18.5 150 $T/4-scoot-part-before.scene.json
shot 5-scoot-stretch-before $T/dock.kicad_pcb "5 before: HP_OUT_R on the back" 27,18.5,33,27.5 100
$A scoot $T/dock.kicad_pcb -o $T/hpr.kicad_pcb --net HP_OUT_R --at 30.05,23@B.Cu --by 0.4,0 --over 4 2> $D/5-scoot-stretch-after.txt
shot 5-scoot-stretch-after $T/hpr.kicad_pcb "5 after: astar scoot --net HP_OUT_R --at 30.05,23@B.Cu --by 0.4,0 --over 4" 27,18.5,33,27.5 100 $T/5-scoot-stretch-before.scene.json
$A scoot $T/dock.kicad_pcb -o $T/u1.kicad_pcb --part U1 --by 0.5,0 2> $D/6-scoot-refused.txt
sed -i '' "s|$T/||g" $D/4-scoot-part-after.txt $D/5-scoot-stretch-after.txt $D/6-scoot-refused.txt
rm -r "${T:?}"
