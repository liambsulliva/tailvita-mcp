---
name: vita-release
description: Tag and publish a PS Vita homebrew release on GitHub, verify the workflow artifacts, and optionally sideload onto a Vita first.
argument-hint: "<tag, such as v1.0.0> [what changed]"
---

# Release a PS Vita app

Requested: $ARGUMENTS

A release tag is public and users install its assets, so confirm the tag and checks before pushing anything.

## 1. Settle the tag

1. Identify the default branch (`git symbolic-ref --short refs/remotes/origin/HEAD`) and read the repo's release docs and `.github/workflows/release.yml` if present. Repo-specific rules win where they differ.
2. Confirm the exact tag name (including any `-beta` or `-rc` suffix) with the user unless they typed it in full.
3. Verify the tag does not exist yet with `git ls-remote --tags origin` and `gh release view <tag>`.

## 2. Prepare on the default branch

Work from a clean checkout on the default branch, level with `origin`.

1. Bump the app version in the repo's build files (`Makefile`, `CMakeLists.txt`, `Cargo.toml`, or SFO generator) so it matches the tag.
2. Review `git log <last tag>..HEAD` and write release notes describing what changed for users in plain language, not internal function names.
3. Update the README if any known issue is now fixed.
4. Commit the release prep locally.

## 3. Check before tagging

1. Run the repo's unit tests and release build, and stop on any failure. Never report a check as passed if it did not run.
2. Offer to install and smoke-test the built `.vpk` on the Vita first using the `vita` skill.

## 4. Tag and push

Ask for the user's approval before pushing the branch and tag.

```bash
git push origin <default-branch>
git tag <tag>
git push origin <tag>
```

Push the branch first, then push only the single tag by name (never `--tags`).

## 5. Verify the release

1. Check the GitHub Actions release workflow with `gh run list -L 3`. If it fails, inspect `gh run view <id> --log-failed` and fix the cause.
2. Verify the published release with `gh release view <tag> --json name,isDraft,isPrerelease,assets,body`.
3. Download the release assets and verify their checksums (`sha256sum -c`) if a checksum or manifest file is included.
4. Report the release URL, commit SHA, and what was and was not tested on hardware.

## If something went wrong

- If the workflow failed before publishing, fix it on the branch and commit. Ask the user before moving or deleting a pushed tag.
- If a broken release is already public, publish a new patch tag rather than replacing assets on an existing tag.
