# Skill: Vertical PR & Agent Workflow

Every change to a customer-vertical repository (`whagons-vertical-*`) ships through a clean, self-verified pull request. The agent owns its PR all the way to green and merge—do not dump broken or unmerged PRs onto a human.

## 1. Before opening a PR

1. Branch from up-to-date `origin/main` (`git fetch origin && git checkout -b <type>/<short-slug> origin/main`).
2. Run `vertical_check_repo` via MCP (or `whagons-mcp vertical check`) to catch hardcoded `collections`, hardcoded year lists, forbidden imports, or missing workflow files.
3. Run the repository's own test, typecheck, build, and security scanner scripts locally until every check is green.
4. Keep diffs focused and small—one logical change per PR. Never modify `overlay/` unless explicitly approved for a temporary exception; vertical features belong in `vertical/`.

## 2. Babysit your own PR to merge

1. Open a non-draft PR against `main` with a clear summary and test evidence.
2. Monitor all required checks (`PR check`, `AI Code Review`, `Security`, etc.) until they complete.
3. If `main` moved and caused conflicts, rebase cleanly onto `origin/main` and force-push with `--force-with-lease`.
4. Read every `AI Code Review` comment carefully:
   - Fix every valid finding in a follow-up commit and push.
   - Reply to each review thread explaining the fix (referencing the commit SHA) or why a finding is a false positive.
   - **Resolve every addressed review thread** via GitHub GraphQL `resolveReviewThread` (branch protection requires all review conversations to be resolved before merge!).
   ```bash
   gh api graphql -f query='
     mutation($id: ID!) {
       resolveReviewThread(input: { threadId: $id }) {
         thread { isResolved }
       }
     }' -f id="<PRRT_thread_node_id>"
   ```
5. Never use `--admin` or bypass branch protection. Once all required checks are green and all threads are resolved, squash-merge (`gh pr merge <num> --squash --delete-branch`).

## 3. Handle Cloudflare vs Staging backend lag gracefully

- Some vertical tenants run on isolated Cloudflare Workers stacks whose backend module is released on demand, while standard tenants run on the shared `staging`/`production` stacks behind `whagons-api-gateway`.
- If an MCP call reports that a newly added backend function is not yet deployed on a tenant's stack, do **not** work around it by hardcoding permissions in `vertical.json`—report the exact missing function so the operator can run a backend module release for that stack.
