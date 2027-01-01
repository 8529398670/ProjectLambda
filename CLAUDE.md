# Working in this repo

## How much to test

This is a prototype. Testing must not take longer than building.

- While building, run only the one or two tests for what was just changed. Fix what they find, run those again, and go on.
- Before a push, run the tests for what the push changes, and `node tests/kept.js`, which checks that existing data still opens. Nothing else.
- Never start the whole Rust suite, the whole browser suite or `scripts/test.sh full` without asking. When every piece of a step is built, tell the owner which full tests are worth it then, how long they take and what can go wrong by waiting. The owner decides whether they run then or only once everything is built.
- If a test fails that has nothing to do with the change, run it once more by itself. If it passes, go on.
- These rules come before anything in `PLAN/` that asks for more tests per piece or per push.

## Browser tests

- Use Chromium for browser tests while building: `scripts/test.sh browser` runs only Chromium, headless.
- Do not start Firefox or WebKit while building. They run only in `scripts/test.sh full`, when the owner has said yes to that.
- Never run a browser test with `--headed` or `--ui`, or open a browser window for a test.
