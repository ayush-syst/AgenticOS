#!/bin/sh
# Claude Code runs this each time it finishes (see .claude/settings.json).
# It runs all tests, unless the code is the same as when they last passed.
cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0
input=$(tr -d ' \n')
code=$(git ls-files -co --exclude-standard -z -- crates Cargo.toml Cargo.lock | xargs -0 tail -n +1 2>/dev/null | git hash-object --stdin)
[ "$code" = "$(cat target/tests-passed 2>/dev/null)" ] && exit 0

if out=$(cargo test --workspace --no-fail-fast 2>&1); then
    echo "$code" > target/tests-passed
    exit 0
fi

# Claude was already sent back once. Let it stop, but tell the user.
case $input in *'"stop_hook_active":true'*)
    echo '{"systemMessage":"cargo test still fails. The work is not done."}'
    exit 0 ;;
esac
{
    echo "cargo test failed. Fix it before you finish, or tell the user what fails."
    printf '%s\n' "$out" | grep -E '^error|FAILED|panicked at' | head -30
    printf '%s\n' "$out" | tail -25
} >&2
exit 2
