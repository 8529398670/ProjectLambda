# Working in this repo

## Browser tests

- Use Chromium for browser tests while building: `scripts/test.sh browser` runs only Chromium, headless.
- Do not start Firefox or WebKit while building. They run once, in `scripts/test.sh full`, at the end of a step.
- Never run a browser test with `--headed` or `--ui`, or open a browser window for a test.
