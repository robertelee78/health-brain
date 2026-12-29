# The oracle hashes were calculated independently from the ordered SQLite
# child IDs and the original UTF-8 Markdown slice, not from a browse response.
browse() (
    cd "$HOME"
    unset CARGO_HOME CARGO_TARGET_DIR RUSTUP_HOME
    PATH=$fixture/tools exec "$link" browse "$installed" --limit 2 "$@"
)
browse --passage home-physician:0219 > pair
child=$(jq -er '.items[1] | select(.path[-2]=="Acute Bronchitis in Young Children") | .handle' pair)
page=$(jq -er '.items[1].first_page' pair)
scope=${child%:n:*}
wide=$scope:n:1780
: > child-ids
browse "$wide" > batch
first=$(jq -er .after batch)
for turn in $(seq 1 48); do
    jq -e --arg parent "$wide" '.entry.children==95 and (.items|length)<=2 and all(.items[]; .parent==$parent)' batch >/dev/null
    jq -r '.items[].handle | split(":")[-1]' batch >> child-ids
    if test "$turn" = 48; then
        jq -e '.more==false and .after==null and (.items|length)==1' batch >/dev/null
    else
        cursor=$(jq -er 'select(.more==true and (.items|length)==2) | .after' batch)
        test "$cursor" = "$wide:after:$(tail -1 child-ids)"
        browse "$wide" --after "$cursor" > batch
    fi
done
test "$(sha child-ids)" = 0e2e948a5f9065e2a07049754382536da107aef312c8ff79a8893bd960a033f9
reject 'stale revision' browse hb1-stale:n:1780
reject 'wrong cursor parent' browse "$child" --after "$first"
reject 'stale cursor revision' browse "$wide" --after "hb1-stale:n:1780:after:1785"
reject 'last child outside section' browse "$wide" --after "$wide:after:348"
browse "$child" > excerpt
browse "$page" > citation
jq -e --slurpfile source citation --arg page "$page" '
    .more==false and .after==null and (.items|length)==1 and
    $source[0].scan==139 and $source[0].start==0 and
    ($source[0].text[:616] | contains("Water enough")) and
    (.items[0] | .page==$page and .start==616 and .end==1106 and
        .text==$source[0].text[616:1106] and (.text|contains("Water enough")|not))' excerpt >/dev/null
jq -jr '.items[0].text' excerpt > child.txt
test "$(sha child.txt)" = 6ebab595bf087580f578a9699e354c1910cd982ec816c340041f12b33716298d
echo "reviewed navigation passed: $target 95 children in 48 batches ids=$(sha child-ids) 0219 PDF 139 [616,1106) excerpt=$(sha child.txt)"
