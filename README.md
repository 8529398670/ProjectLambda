# ProjectLambda

A self-hosted serverless host. It holds the parts every app shares (sign-in, sessions, users, sharing and storage), so each app is just its lambdas and UI pages.

**Status:** step 1 of [the plan](PLAN/README.md) is being built. [Its progress](PLAN/steps/1.md#progress) says what is done. There is no app to use yet.

`scripts/run.sh` builds the host and runs it at http://localhost:7363, and `scripts/test.sh` runs the tests.
