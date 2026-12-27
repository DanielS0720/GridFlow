#!/usr/bin/env bash
# Whether a built app has the code of `--self-check --update`, which works in the real folders of the
# user and is only for packaging/test-update.sh. Usage: check-program.sh <program>
#
# It ends with 0 if the program has none, 1 if it has that code, and 2 if it cannot tell. The text that
# it looks for is the user in crates/desktop/src/self_check/update.rs.
set -euo pipefail

if [[ $# -ne 1 || -z $1 ]]; then
  echo "usage: $0 <program>" >&2
  exit 2
fi

# has <text>: also when the text is not in valid lines, as in a program.
has() {
  local status=0
  LC_ALL=C grep -aqF -e "$1" "$program" || status=$?
  if [[ $status -gt 1 ]]; then
    echo "$program cannot be read" >&2
    exit 2
  fi
  return "$status"
}
program=$1

# In every build of the app, from its log. Without it this is another file, or a packed one where no
# text can be found.
if ! has 'gridflow_desktop::controller::startup'; then
  echo "$program does not look like the app of GridFlow" >&2
  exit 2
fi
if has 'gridflow-update-test-user'; then
  echo "$program has the code of the update test: never ship it"
  exit 1
fi
echo "$program has no code of the update test"
