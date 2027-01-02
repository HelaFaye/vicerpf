# Belobug CI runner integration

This public repository hosts the GitHub Actions workflow that validates the
private `HelaFaye/Belobug-VIctory` source and its private RPF test
bundles. Belobug intentionally contains **no GitHub Actions workflow files or
CI jobs**.

## Required repository secret

Add a repository Actions secret in this repository:

- Name: `BELOBUG_READ_TOKEN`
- Value: a fine-grained personal access token owned by `HelaFaye`
- Repository access: only `HelaFaye/Belobug-VIctory`
- Repository permission: **Contents: read** (Metadata read is automatic)

Do not grant Contents write, Actions write, Administration, or access to other
private repositories. The same read-only credential is used for the private
source checkout and private release download.

The workflow uses `actions/checkout` with `persist-credentials: false`.
The token is not supplied to Rust builds, test scripts, or the vicerpf parser.
The private bundle is downloaded directly to the ephemeral Windows runner's
`RUNNER_TEMP`; the ZIP, executable, archives, extracted resource and XML
conversion are never uploaded as artifacts. Only the validator's sanitized
summary and runner hardware metadata are written to the GitHub Actions run
summary. No workflow artifacts are uploaded, avoiding artifact-storage use.

## Trigger a source-only validation

From a checkout of the private Belobug repository, after pushing the commit:

```bash
SOURCE_SHA=$(git rev-parse HEAD)
gh workflow run belobug-validation.yml \
  --repo HelaFaye/vicerpf \
  --ref main \
  --field source_sha="$SOURCE_SHA"
```

The workflow accepts an exact 40-character commit SHA. It checks that the
source repository is still private and that the commit exists before any
build jobs start.

The Windows diagnostics job also runs the recorder/replayer integration
test separately with `VICTORY_WARP=1` and `--nocapture`. That explicitly
selects DXGI's WARP software adapter (rather than trusting the default adapter)
and prints whether the adapter was created; the test fails instead of silently
skipping when explicitly requested WARP creation fails. This is the replay
fixture gate, not a substitute for testing on the owner's Vega under Wine.

## Trigger source validation plus the private bundle test

The local Belobug publisher performs this dispatch automatically after both
private release assets have been uploaded and the draft release is published.
For a manual retry:

```bash
gh workflow run belobug-validation.yml \
  --repo HelaFaye/vicerpf \
  --ref main \
  --field source_sha="$SOURCE_SHA" \
  --field bundle_tag="asset-bundle-gta6-map-smoke-..."
```

Only tags with the `asset-bundle-gta6-map-smoke-` prefix are accepted for
the proprietary-data job. The private-source and private-bundle jobs run only
on `workflow_dispatch`. The separate `pull_request` trigger runs only
actionlint against the public workflow; it does not check out Belobug or use
the secret. Public fork pull requests cannot start the private-data test.

## Runner billing

Use standard GitHub-hosted runners such as `ubuntu-latest` and
`windows-latest`. Standard GitHub-hosted runner compute in a public repository is free; do not
select larger runners. The workflow also avoids Actions artifact uploads;
its small sanitized report and hardware record are placed in the run summary.

## Upstream moderation workflow boundary

The upstream v0.19.0 snapshot included its
[malware-guard Actions workflow](https://github.com/0x000NULL/vicerpf/blob/d7a513201dffb42936201e0b7abfaf3c6a4d1caf/.github/workflows/malware-guard.yml).
This fork intentionally omits that workflow from the sync until its behavior
can be independently pinned and reviewed.

The imported workflow called
`0x000NULL/vicehook/.github/workflows/malware-guard.yml@main` with
`issues: write`, `pull-requests: write`, and `discussions: write`.
That reusable workflow also checks out the moderation script from
`vicehook:main`, so pinning only the caller would not make the behavior
immutable. The script can hide comments, delete comments and discussions, and
close and lock issues based on heuristic matches. This is not a claim that the
maintainer or script is malicious; it is a supply-chain and moderation-authority
boundary.

Do not restore the workflow without an immutable revision for both the
reusable workflow and script, a fresh rule/test review, and permissions reduced
to the minimum required behavior.
