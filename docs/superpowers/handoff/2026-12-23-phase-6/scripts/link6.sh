# usage: link6.sh TASKNUM PRNUM  (links the Phase 6 task row and pushes)
test $# -eq 2 || { echo "usage: link6.sh TASKNUM PRNUM"; exit 2; }
set -e
s=$(grep -n '^## Fase 6 — detalle' docs/ROADMAP.md | cut -d: -f1)
n=$(awk -v s=$s -v t="| T$1 | " 'NR>s && index($0,t)==1 {print NR; exit}' docs/ROADMAP.md)
sed -i "${n}s/| — |/| [#$2](https:\/\/github.com\/DanielS0720\/GridFlow\/pull\/$2) |/" docs/ROADMAP.md
git commit -qam "docs: link P6 T$1 PR in roadmap

Co-Authored-By: Claude Code <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01Sbv2Sao3mZBh6KgK5We3vq"
git push -q
