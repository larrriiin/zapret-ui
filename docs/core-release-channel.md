# Managed stable core channel

`core-channel/stable.json` serves Flowseal 1.x to older clients. Builds with zapret2 support prefer `core-channel/stable-zapret2.json` and use the 1.x channel while the 2.x manifest returns HTTP 404. Each manifest requires its matching detached `.json.sig` minisign signature. Network errors and invalid signatures are reported to the client.

## Manual promotion

1. Select a Flowseal release candidate and test it manually on Windows.
2. Run `npm run promote-core-stable -- --version <version> --url <https-url> [--url <mirror>]`.
3. The script downloads every exact artifact byte stream and calculates its SHA-256. It rejects HTTP and writes the manifest atomically.
4. Sign the generated manifest with `npm run tauri -- signer sign <manifest-path>`. The command uses the same `TAURI_SIGNING_PRIVATE_KEY` identity as application updates.
5. Review the generated manifest and its `.sig` file, including the URL, version, checksum, and signature.
6. Open a separate pull request containing the manifest promotion. The script deliberately does not commit, push, merge, or publish.
7. Once merged to `main`, clients receive the approved version without a new application release.

To raise the `minUiVersion` requirement for Flowseal 2.x, publish a compatible ZAPRET UI release first, then pass `--min-ui-version <x.y.z>` to the promotion script before signing the manifest. The legacy 1.x channel uses its original manifest format so older clients can continue reading it.

Before approving the first 2.x promotion, verify a fresh 2.x installation and a 1.10.4-to-2.x upgrade that is later rolled back. Exercise temporary and Windows service launches with YouTube WS off by default and with a mode selected manually. A test of every strategy in an extracted package can also be run with `cargo test validates_official_zapret2_strategies -- --ignored --nocapture` from `src-tauri` after setting `ZAPRET_FLOWSEAL_TEST_DIR` to the extracted package directory.

## Automated Flowseal release check

The `Check Flowseal stable release` workflow checks the latest published, non-prerelease GitHub Release from `Flowseal/zapret-discord-youtube` every day at 06:17 UTC. It selects the release asset whose name exactly matches the normalized release version, then uses the same promotion script to download it and calculate its SHA-256. If the managed channel already contains that version and has a signature file, the workflow exits without creating a branch or pull request.

Maintainers can also run the check on demand from **Actions → Check Flowseal stable release → Run workflow**. The repository secret `FLOWSEAL_UPDATE_TOKEN` must contain a token that can push a branch and open a pull request; using that token ensures the resulting `pull_request` event runs the repository's normal checks. Maintainers should rotate or renew this token periodically before it expires.

For a new version, the workflow generates the manifest for that Flowseal major version, signs it, pushes both files to an automation branch, and opens a pull request against `main`. A missing signature on an existing manifest triggers a signature-only promotion. After manually testing Windows installation, launch modes, strategy and user-list persistence, rollback, and restart behavior, merge the pull request to make the approved core available to clients.

For the first Flowseal 2.x promotion, the workflow sets `minUiVersion` to `26.12.1`. Later promotions inherit the value from `core-channel/stable-zapret2.json` on `main`. The pull request description shows the value under **Minimum ZAPRET UI version**. To override it, follow [Manual promotion](#manual-promotion) with `--min-ui-version`, since **Run workflow** has no version input.
