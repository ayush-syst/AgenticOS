# How to build a feature
- Write the acceptance tests from SPEC.md before the code: correctness, edge cases, end to end. If they still fail after 3 fix attempts, stop and ask me.
- If the same mistake happens twice, find the root cause and propose one short rule for this file. Wait for my approval.
- A test must not depend on how fast or busy the computer is.

# Before you say a feature is done
- Run the tests (`cargo test`) and show the output.
- Run /code-review on the change. Fix real bugs and skip style.
- If the change touches login, user data, payments, file uploads or an API, run /security-review too.

# Keep important things in files
- Save the spec as SPEC.md in the project root. Update it when a decision changes.
- When the project first has a test command, add it to this file and propose a Stop hook that runs it.
