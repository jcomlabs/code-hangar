# Security policy

Code Hangar is an early preview for Windows. Security fixes are applied to the latest
`0.1.x` release; older preview builds may not receive backports.

## Report a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/jcomlabs/code-hangar/security/advisories/new)
for anything that could expose local files, credentials, AI-provider requests,
connected-app authority, backups, or destructive operations. Do not include
secrets, private project data, or exploit details in a public issue.

For a non-sensitive security question, open a
[public issue](https://github.com/jcomlabs/code-hangar/issues). This project has
no bug-bounty programme and cannot promise a fixed response time, but reports
will be acknowledged and triaged as promptly as possible.

## Security boundaries

- Code Hangar is built without the connector and outbound-network crates.
- Code Hangar AI Connector is opt-in and can contact only the local AI model or
  provider endpoint configured by the user.
- MCP uses a local child-process channel. One-click Connect grants every scope for
  the projects the person chose, file contents included; private and protected
  files stay hidden unless the person says yes in a Windows question, for one file
  or for a project until the window is closed. Reversible changes run only while
  "Let AI apps make changes" is on, comments only while their own switch is on,
  and neither while "Pause all AI changes" is on. Every call is project- and
  scope-gated and audited.
- Protected Zones and recognised credential files are excluded from preview and
  search. Detected secrets are hidden in what is shown and block an AI request.
  Detection can miss a secret.
- Fresh, exact confirmation is a mandatory safety boundary. Recovery's permanent
  removal also requires a verified recovery archive, which it keeps; deleting a
  backup has its own confirmation and makes no archive. Review & clean's Delete…
  offers back up then delete, sending to the Windows Recycle Bin, or an
  explicitly acknowledged delete with no backup. Permanent removal is
  never automatic: Recovery's Delete permanently and Review & clean's Delete…
  each need a fresh, exact-count confirmation by the person. A connected AI app
  can only ask. Its move and delete requests wait for the person's confirmation
  in Windows or in the request list. Its requests to delete permanently an item
  in a recovery folder or a backup wait under "Permanent deletes AI apps asked
  for", unless the person turned on "Let AI apps delete permanently
  (dangerous)", in which case Windows asks about each one at once.

The detailed implementation invariants and threat model are in
[`SECURITY_INVARIANTS.md`](SECURITY_INVARIANTS.md). A passing test suite is not a
claim of independent security review.

## Release integrity

Release installers are not signed with a publicly trusted certificate, so Windows
SmartScreen warns when they run. Every release comes with a `SHA256SUMS` file.
Verify the downloaded bytes before running an installer, as described in
[`docs/RELEASE_NOTES.md`](docs/RELEASE_NOTES.md).
