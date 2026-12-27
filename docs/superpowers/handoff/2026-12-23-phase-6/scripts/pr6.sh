# usage: pr6.sh TASK BASE BODYFILE   (title = first commit subject after BASE)
set -e
cd <repo>
test -z "$(git status --porcelain --untracked-files=no)" || { echo "dirty tree"; git status -s; exit 1; }
b=$(git branch --show-current); case $b in feature/p6-t*) ;; *) echo "wrong branch $b"; exit 1;; esac
t=$(git log --reverse --format=%s $2..HEAD | head -1)
printf '\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)\n\nhttps://claude.ai/code/session_01Sbv2Sao3mZBh6KgK5We3vq\n' >> $3
git push -qu origin HEAD 2>/dev/null
u=$(gh pr create --base develop --title "$t" --body-file $3); echo $u
bash <scratch>/link6.sh $1 ${u##*/}
bash ~/.claude/plugins/cache/claude-plugins-official/superpowers/7.0.2/skills/subagent-driven-development/scripts/review-package docs/superpowers/plans/2026-12-22-phase-6-distribution.md $2 HEAD
