# Update signatures

## Private releases, manual installation

ZapWell is a standalone, private project, not a fork of ZapFast. Its releases
are published from the private `wendellalves23/zapwell` repository and are
private assets for manual installation.

The in-app updater reads the public GitHub releases API without authentication,
so it cannot see a private repository's releases. Automatic update checks stay
off and are not supported for these releases. Do not put a GitHub token in the
client to work around this: the token would ship in every binary, and anyone
holding the binary could read the repository.

Every release publishes these assets:

- portable tarballs for Linux x86_64 and aarch64;
- DEB, RPM and AppImage packages for Linux x86_64 and aarch64;
- a Flatpak bundle for Linux x86_64;
- zip and MSI packages for Windows x86_64 and aarch64;
- the macOS universal DMG;
- `checksums.txt`, a plain SHA-256 list of every asset.

There is no `checksums.txt.sig` and no updater manifest. The release workflow
does not sign update metadata, does not read `ZAPWELL_UPDATE_SIGNING_KEY`, and
does not claim that an automatic update is available. Download the assets,
then check them from the directory that holds them:

```sh
sha256sum --check checksums.txt
```

Install the newer package over the old one. Settings, the session and the
encrypted archive stay outside the package.

## How the updater verifies a release

This private build trusts no publisher key. Its
[fastframe-update](https://github.com/crmne/fastframe/tree/main/crates/fastframe-update)
configuration has `publisher_key: None` and no additional keys, so it cannot
verify an automatic update. Update checks stay off and the user installs each
release by hand. Never add the ZapFast publisher key, the former upstream key,
or a key fetched from a release. Do not add an unsigned fallback to make the
updater work.

This describes the verification format for a future release that enables
automatic updates. It is not used by the private releases above.

ZapWell verifies `checksums.txt.sig`, a raw 64-byte Ed25519 signature over the
exact bytes of `checksums.txt`, before parsing checksums or downloading a
package. A future public release must embed a fresh 32-byte public key this
project controls as the `publisher_key` of the updater configuration. Missing,
truncated, or invalid signatures fail closed. There is no unsigned fallback,
runtime key override, or key fetched from the release being verified. Exact
filenames bind each signed checksum to its version and platform.

Do not reuse the ZapFast key, and do not configure the upstream secret in this
repository. These private releases publish no signature, so there is nothing
for an updater to verify. That is the intended state while the repository is
private.

## Enabling signed releases later

Only enable signing after the repository is public, or after moving publication
to a public repository, and after the app has been rebuilt with a public key
this project generated and controls. Generate a new key; do not import the
ZapFast key. The release workflow does not call the signing action today.

A future public release can use the `release-signing` environment with
`ZAPWELL_UPDATE_SIGNING_KEY` (an Ed25519 PKCS#8 PEM private key). Restrict the
environment to `v*` tags and require maintainer approval. Only the final
signing and publishing job may use it, never pull request builds or compilation.
Approve the candidate's exact commit and build results before allowing that job
to run. Do not bypass the approval gate.

GitHub does not enforce environment secrets and protection rules for private
repositories on the Free plan. A repository secret is not an acceptable
substitute for an offline key while the repository stays private.

The pinned `native-packages` `sign-release` action can generate the manifest,
check that the secret matches the embedded public key, check the artifact
hashes, sign the checksums, and verify its output. The key is read in-process;
no temporary private-key file is created. Never enable shell tracing in that
step or print the signing secret. See the
[shared signing guide](https://github.com/crmne/native-packages/blob/dc0cb1586894ca0239c53fd02d4da8064712671c/docs/_guides/release-signing.md).

## Key custody and rotation

Keep a protected backup of a future private key outside the checkout, in a
password manager or encrypted storage. GitHub does not permit retrieving an
uploaded secret. Never commit a private key, including a retired one.

A future updater build can keep the current key in
`assets/update-public-key.hex` and the next key in
`assets/update-public-key-next.hex`, both freshly generated for this project.
Before planned rotation, implement and test a backward-compatible
multi-key/signature transition. Ship an old-key-authorized bridge version that
also trusts the new key, and retain old-key signatures while older clients
migrate. Do not simply replace the secret: already-installed clients only trust
the key embedded in their binary.

If a signing key is lost or compromised, stop publishing automatic updates,
revoke the environment secret, investigate the affected builds, and publish an
independently verified manual installer with a new key. Old clients cannot
safely discover a replacement trust root from unsigned release metadata.

The initial signature-enforcing version must itself be obtained through a
trusted installation. Older clients that only checked hashes do not gain
signature protection until upgraded. This is separate from Apple notarization
and Windows Authenticode. CI-held signing also remains dependent on GitHub and
the protected workflow, unlike a genuinely offline signing authority.

## Artifact attestations

Build jobs publish GitHub artifact attestations for the release assets. These
identify the repository, workflow and commit that built each file; they do not
replace a publisher signature or prove the source is safe. With access to the
private repository, verify one with:

```sh
gh attestation verify FILE -R wendellalves23/zapwell
```

See
[GitHub's attestation documentation](https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations).
