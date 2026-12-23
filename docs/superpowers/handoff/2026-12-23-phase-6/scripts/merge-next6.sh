# usage: merge-next6.sh PRNUM NEXTTASK SLUG
set -e
sleep 45
bash <scratch>/ci-wait6.sh $1
test "$(gh pr view $1 --json state -q .state)" = OPEN
gh pr merge $1 --merge --delete-branch
git switch -q develop && git pull -q
b=$(printf "feature/p6-t%02d-%s" $2 $3)
git switch -q -c $b
echo "BASE $(git rev-parse --short HEAD) $b"
bash ~/.claude/plugins/cache/claude-plugins-official/superpowers/7.0.2/skills/subagent-driven-development/scripts/task-brief docs/superpowers/plans/2026-12-22-phase-6-distribution.md $2
