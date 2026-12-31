# client/scripts/live-queue.sh, sourced: what a live run's walks queued for this Mac's GPU slots behind other checkouts'
# runs, from the `ccm-gpu-slot:` lines they print (`slot_line` in ccm-app/tests/support/live.rs).

# Walks overlap and follow each other, so their waits do not add up: `queued` moves each walk's end to where it would be
# had nothing queued, and says how much sooner the last of them would end.
QUEUE_AWK='
  function queued(now,   name, end, own, last, due_last) {
    for (name in started) {
      end = (name in freed) ? freed[name] : now
      own = (name in freed) ? due[name] : started[name] + ((name in held) ? now - held[name] : 0)
      if (end > last) last = end
      if (own > due_last) due_last = own
    }
    return last - due_last
  }
  /^ *Running / { split("", started); split("", held); split("", freed); split("", due) }
  match($0, /ccm-gpu-slot: [^ ]+ (asks [0-9.]+ [^ ]+|holds [0-9.]+|frees [0-9.]+)/) {
    split(substr($0, RSTART, RLENGTH), said, " ")
    name = said[2]; at = said[4] + 0
    if (said[3] == "asks") {
      end = own = 0
      for (i = split(said[5], after, ","); i > 0; i--) if (after[i] in freed) {
        if (freed[after[i]] > end) end = freed[after[i]]
        if (due[after[i]] > own) own = due[after[i]]
      }
      started[name] = end ? own + at - end : at
    } else if (said[3] == "holds") held[name] = at
    else { freed[name] = at; due[name] = started[name] + at - held[name] }
  }'

# queued_by NOW LOG: the seconds the target LOG ends in has queued by NOW (epoch seconds), for a run still under way.
queued_by() {
  awk -v now="$1" "$QUEUE_AWK"' END { printf "%.2f\n", queued(now) }' "$2"
}

# slowest LOG...: `RAN QUEUED FINISHED` of the target that ran longest, where FINISHED is libtest's `finished in` and RAN
# is that less QUEUED; nothing when no target printed one.
slowest() {
  awk "$QUEUE_AWK"'
    /^test result: .*finished in [0-9.]+s$/ {
      finished = $NF; sub(/s$/, "", finished)
      waited = queued(0)
      ran = waited < 0.005 ? finished : sprintf("%.2f", finished - waited)
      if (top == "" || ran + 0 > top + 0) { top = ran; line = sprintf("%s %.2f %s", ran, waited, finished) }
    }
    END { if (top != "") print line }' "$@"
}
