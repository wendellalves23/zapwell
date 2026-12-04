# Update signatures

ZapWell signs its release metadata locally with an Ed25519 key this project
owns. Releases are still built on the maintainer's machines and published by
hand; no hosted runner and no GitHub secret is involved.

The app verifies `checksums.txt.sig`, a raw 64-byte Ed25519 signature over the
exact bytes of `checksums.txt`, before it parses checksums or downloads a
package. Missing, truncated, changed or invalid signatures fail closed. There
is no unsigned fallback, runtime key override, or key fetched from the release
being verified.

## Public key

The updater trusts this 32-byte public key, stored in
[`assets/update-public-key.hex`](../assets/update-public-key.hex):

```text
f5426b164b2b89c8785c3e0679df3ec1ec93b4d7f5cc66deaaecc1a48cd0e83b
```

SHA-256 fingerprint of the public key:

```text
067a4ef971f101f5641efd30e3dcb40b10729bb249de0806935e52870b405bb0
```

## Private key custody

The local private key is an Ed25519 PKCS#8 PEM at
`~/.local/share/zapwell-release-signing/update-signing-key.pem`, mode 600,
outside the repository. Its directory is mode 700.
`ZAPWELL_UPDATE_SIGNING_KEY_FILE` or `--key PATH` may name another file path
for a restore or a test. The key itself is never accepted through an
environment variable or a command-line argument, only as a file path.

The local file is a working copy, not the master. Keep an encrypted offline
backup in a password manager or encrypted storage, and keep the working copy
encrypted if that fits the machine. To encrypt a copy, OpenSSL prompts for a
passphrase:

```sh
openssl pkcs8 -topk8 -in ~/.local/share/zapwell-release-signing/update-signing-key.pem \
  -out ~/.local/share/zapwell-release-signing/update-signing-key.enc.pem \
  -v2 aes-256-cbc
```

Replace the working copy with the encrypted file when both are in place. The
signing scripts prompt for the passphrase. Signing on a separate machine is
recommended. Never commit the key, print it, copy it into a build directory,
or upload it to GitHub.

A stolen or leaked key can sign malicious updates for every user because this
scheme has no revocation. Treat any exposure as a compromise and follow the
rotation procedure below.

## Check the key

```sh
packaging/update-signing-key.sh --check
```

The check refuses a key inside the repository, a symlink, and any mode with
group or other access. It derives the public key only to compare it with
`assets/update-public-key.hex` and prints the public key and fingerprint, never
the private key. The key may be encrypted; OpenSSL prompts for the passphrase
on the terminal.

A fresh key can be created once outside a checkout with:

```sh
packaging/update-signing-key.sh --init
```

`--init` refuses to replace an existing key or a different production public
key. It creates the parent directory mode 700 and an unencrypted private key
mode 600, then prints the public key, its fingerprint and a backup warning.
Encrypt the working copy or move it to encrypted storage afterwards, and keep
the offline backup encrypted. Do not run it again for a release that already
has a key.

## Sign and verify a release

The default asset set is the current Linux x86_64 release: the portable
tarball, DEB, RPM, AppImage and Flatpak bundle. After
`packaging/linux/build-release.sh` writes `dist/linux-assets.txt`, sign and
verify with that list:

```sh
packaging/sign-release-assets.sh dist vX.Y.Z --assets dist/linux-assets.txt
packaging/verify-release-assets.sh --signed dist vX.Y.Z --assets dist/linux-assets.txt
```

When the directory holds exactly those five assets and no list file, the same
commands work without a selector:

```sh
packaging/sign-release-assets.sh dist vX.Y.Z
packaging/verify-release-assets.sh --signed dist vX.Y.Z
```

For a release that also includes Linux aarch64, macOS and Windows assets,
merge them into the same flat directory and use `--all`:

```sh
packaging/sign-release-assets.sh dist vX.Y.Z --all
packaging/verify-release-assets.sh --signed dist vX.Y.Z --all
```

Remove `dist/linux-assets.txt` before this if `build-release.sh` wrote it:
`--all` does not use the Linux-only list, and the verifier requires the release
directory to contain exactly the selected assets.

For another set, write one exact basename per line to a file and pass it:

```sh
packaging/sign-release-assets.sh dist vX.Y.Z --assets /path/to/assets.txt
packaging/verify-release-assets.sh --signed dist vX.Y.Z --assets /path/to/assets.txt
```

An asset list must contain only basenames, with no paths, duplicates,
`checksums.txt`, `checksums.txt.sig` or itself. Keep the list outside the
uploaded assets. When it lives in `DIST`, pass it with `--assets` so the
verifier treats it as an input: it is never listed in `checksums.txt` and must
not be uploaded.

`sign-release-assets.sh` regenerates `checksums.txt` from the selected assets,
removes any stale `checksums.txt.sig`, checks the private key and its public
key, signs the exact checksum bytes, and verifies the 64-byte signature with
`openssl pkeyutl`. It then runs the signed verifier as the final gate. The
final merged manifest is the only file that is signed; never sign a Linux-only
intermediate for a release that contains more platforms.

`verify-release-assets.sh --signed` changes nothing. It requires the selected
assets, `checksums.txt` and `checksums.txt.sig` in one flat directory, rechecks
every checksum, requires a signature of exactly 64 bytes, and verifies it with
the project public key. A missing, truncated, altered or invalid signature
fails with a clear error. The unsigned form regenerates checksums for a local
build and removes any stale signature:

```sh
packaging/verify-release-assets.sh dist vX.Y.Z
```

It never signs. Do not edit `checksums.txt` after signing.

## Release assets

A Linux x86_64 release publishes these files:

- the five Linux x86_64 packages: portable tarball, DEB, RPM, AppImage and
  Flatpak bundle;
- `checksums.txt`, a plain SHA-256 list of those five packages;
- `checksums.txt.sig`, the raw Ed25519 signature over `checksums.txt`.

A full release adds the Linux aarch64 tarball, DEB, RPM and AppImage, the macOS
universal DMG, and the Windows x86_64 and aarch64 zip and MSI packages. The
default full set does not include an aarch64 Flatpak bundle.

`checksums.txt` lists only the selected release assets. It never lists itself,
`checksums.txt.sig`, or the asset list file. Upload `checksums.txt` and
`checksums.txt.sig` as separate release assets beside every package. For a
manual download of the packages, check the hashes from the directory that
holds them:

```sh
sha256sum --check --strict checksums.txt
```

## Check the uploaded files

After `gh release create` and the screenshot uploads, download the two checksum
files from the published release and verify the exact uploaded bytes:

```sh
tmp=$(mktemp -d)
gh release download vX.Y.Z --pattern checksums.txt --pattern checksums.txt.sig --dir "$tmp"
packaging/verify-release-assets.sh --signed --checksums-only \
  --assets dist/linux-assets.txt "$tmp" vX.Y.Z
rm -rf "$tmp"
```

Use `--all` instead of `--assets` for a full release. The checksums-only mode
does not need the package files; it checks that the uploaded `checksums.txt`
names exactly the selected assets and that the uploaded signature verifies
over those exact bytes. The release must contain both `checksums.txt` and
`checksums.txt.sig`; a missing or altered one fails.

## Bootstrap and package-managed installs

ZapWell 0.24.2 and older are pre-1.0 clients with no publisher key and keep
automatic update checks off. They cannot verify a signed release. The first
signed release is trust-on-first-use for those users and must be installed and
verified manually, using the hashes and signature above. From that version on,
the AppImage and portable tarball self-update with verified releases.

DEB, RPM, Flatpak, Nix and Cargo installations are owned by their package
manager or build system and do not self-update. Update them with the system
package manager, or switch to the AppImage or portable tarball to receive
in-app updates. A Fedora RPM installation needs a manual install of the next
package, or a switch to the AppImage or portable tarball.

## Key loss, compromise and rotation

If the private key is lost, stop publishing automatic updates from it. Existing
clients cannot discover a replacement trust root from unsigned release
metadata. Publish a manually verified installer for the next version and tell
users to install it once.

If the key is compromised, a stolen key can sign malicious updates for
everyone because there is no revocation. Stop signing with it, publish a
security note, and rotate. The updater configuration supports more than one
trusted key through `additional_publisher_keys` in `src/updates.rs`:

1. Generate the new key and record its public key and fingerprint here.
2. Add the new public key to `additional_publisher_keys` and ship a bridge
   release signed by the current key.
3. Sign the next release with the new key. Clients running the bridge accept
   it because they already trust the new key.
4. Keep the old key trusted until the supported upgrade window closes, then
   remove it in a later release.

Never replace the only trusted key in one step: installed clients still trust
the key embedded in their binary. For a planned rotation, use the same bridge
sequence. Sign the bridge with the old key, and keep both keys in the release
that introduces the new trust root.

## What this setup does not do

- No unsigned fallback: a release without a valid signature is not offered as
  an update.
- No runtime key override and no key fetched from release metadata.
- No GitHub token in the client.
- No hosted signing and no signing secret in GitHub.
- No GitHub artifact attestations. `checksums.txt` and `checksums.txt.sig` are
  the verification; an attestation would not replace the publisher signature.

The Windows Authenticode signature and the macOS Developer ID signature are
separate from this update signature. They protect those installers on their own
platforms and do not replace `checksums.txt.sig`.
