# 094: The update key is rotated, and the app trusts a list of keys

Status: Accepted

## Decision

preman's update-signing key is replaced. A new Ed25519 key pair signs every manifest from 0.12.0
on; its private half is the `release` environment's `PREMAN_UPDATE_KEY` secret, and its public half
is the only entry in `UPDATE_PUBLIC_KEYS` (`apps/desktop/src/update/manifest.rs`).

The app now trusts a list of public keys instead of exactly one: a manifest is accepted when any
key in the list verifies its signature. The first key is dropped from the list, not kept beside the
new one.

## Rationale

The private key 054 made preman's distribution root was lost. The `PREMAN_UPDATE_KEY` secret was
replaced on 2026-12-03 with a value that is not a PEM key, so the 0.11.0 release job failed at
signing and published nothing, and no copy of the original key could be found: GitHub never shows a
secret again, and a scan of the release machine found no key whose public half matched. Without a
private key for the shipped public key no release can be published at all, so the choice was
between rotating and not releasing.

Keeping the old public key in the list would buy nothing, since nobody can sign with it, and would
leave a key trusted whose whereabouts are unknown.

A list is what makes the next rotation cheap. A build that trusts one key can only move to another
by stranding every install, as this one does. A build that trusts a list can be sent the new key in
an update signed by the old one, and only then does the release job switch keys; installs that took
that update never notice.

## Consequences

**Every install on 0.10.1 or earlier is stranded once.** Those builds trust only the lost key, so
they reject the 0.12.0 manifest as `signature` and Settings → Updates says "This update could not be
verified." until the user downloads 0.12.0 from the release page and installs it by hand. Their
profile, and with it their workspaces and settings, is untouched. This is the cost 054 named for a
rotation, paid once.

**The new private key needs custody that the old one did not get.** It is kept outside the
repository in a file only its owner can read, and belongs in a password manager; losing it again
means stranding every install again.

**A future rotation is two releases.** The first adds the new public key to `UPDATE_PUBLIC_KEYS`
and is still signed with the old key; the second, once that has reached installs, switches the
secret and drops the old key from the list.
