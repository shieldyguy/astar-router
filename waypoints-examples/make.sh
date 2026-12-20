#!/bin/bash
# make.sh: the before and after pictures of the three guide scenes (tests/scenes/guide_*.json), drawn from
# astar's own plans by draw.py. Needs target/release/astar and rsvg-convert. Run from the repo's top.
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
rm -r "${T:?}"
