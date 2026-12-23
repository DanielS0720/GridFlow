# usage: ci-wait6.sh PR
# exit 0 = every check passed, or the only missing ones never got a runner after 3 tries (printed loudly).
# Reads each check's bucket: `gh pr checks` exits 0 when a check was cancelled.
R=repos/DanielS0720/GridFlow
q() { gh pr checks $1 --json name,bucket,link -q "$2"; }
try=1
while :; do
  gh pr checks $1 --watch --interval 30 >/dev/null 2>&1
  all=$(q $1 '.[]|"\(.bucket) \(.name) \(.link)"') || exit 1
  [ -n "$all" ] || { echo "no checks listed"; exit 1; }
  echo "$all"
  if echo "$all" | grep -q '^pending'; then sleep 30; continue; fi
  bad=$(echo "$all" | grep -v '^pass \|^skipping ' | awk '{print $NF}')
  [ -z "$bad" ] && { echo "ALL GREEN"; exit 0; }
  runs=""
  for l in $bad; do
    runner=$(gh api $R/actions/jobs/${l##*/} -q '.runner_name // ""') || exit 1
    [ -z "$runner" ] || { echo "REAL FAILURE (ran on $runner): $l"; exit 1; }
    runs="$runs $(echo $l | sed 's#.*/runs/\([0-9]*\)/.*#\1#')"
  done
  if echo "$all" | grep -v '^pass ' | grep -q ' lint \| test-linux '; then echo "REQUIRED CHECK NOT GREEN"; exit 1; fi
  if [ $try -ge 3 ]; then echo "NO RUNNER after 3 tries: $bad -> confirm on the develop run"; exit 0; fi
  try=$((try+1))
  for r in $(echo $runs | tr ' ' '\n' | sort -u); do echo "no runner, rerunning $r"; gh run rerun $r --failed || exit 1; done
  sleep 30
done
