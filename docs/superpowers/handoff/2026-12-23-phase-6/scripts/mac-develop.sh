# usage: mac-develop.sh  -> waits for the newest develop run's macOS job, rerunning (max 6) while no runner takes it
G=repos/DanielS0720/GridFlow
for t in 1 2 3 4 5 6; do
  R=$(gh run list --workflow desktop-os.yml --branch develop --limit 1 --json databaseId -q '.[0].databaseId')
  gh run watch $R --interval 60 >/dev/null 2>&1
  o=$(gh api $G/actions/runs/$R/jobs -q '.jobs[]|select(.name|test("macos"))|[.conclusion,.runner_name,.head_sha[0:7]]|@tsv')
  echo "$(date +%H:%M) run $R try $t: $o"
  [ -n "$(echo "$o" | cut -f2)" ] && exit 0
  sleep 900
  N=$(gh run list --workflow desktop-os.yml --branch develop --limit 1 --json databaseId -q '.[0].databaseId')
  [ "$N" = "$R" ] && gh run rerun $R --failed && sleep 20
done
echo "STILL NO MAC RUNNER"
