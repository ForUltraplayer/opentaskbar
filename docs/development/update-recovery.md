# Update recovery

The portable updater writes a versioned, bounded journal beside the installed
executable. Both the Rust application and native helper validate every field
and the phase, result and error combination. Unknown protocol versions and
malformed records block replacement until they can be inspected. Store builds
do not use this updater.

## Interruption handling

| Interruption | Recovery |
| --- | --- |
| Download or verification | The staging lease protects active files. Abandoned staging records are retained for seven days and reclaimed on a later update attempt. No installed image has been changed. |
| Before or during shutdown | A safe startup of the original version and its matching digest resolves the journal as failed. |
| During replacement | The journal remains in Installing. The verified original backup and recovery helper are preserved. An identified image can be resolved after a safe startup. A missing image requires the recovery helper. |
| Before startup acknowledgement | The updater waits for the launched process and its inherited, unnamed event. On timeout it requests graceful close and restores only when that process has exited. |
| During rollback | The original backup remains until the restored image acknowledges startup and the terminal journal is durable. A later safe startup of the original resolves RolledBack. A later safe startup of the matching new image resolves Completed. |
| After acknowledgement or during cleanup | A later safe startup resolves the pending record and removes only artifacts whose digests match that record. The native updater also reclaims verified artifacts before replacing a terminal record. |

The journal stores a transaction ID, versions, process ID and SHA-256 digests
for the old image, new image and recovery helper. Backup names are derived from
the journal. Unrecognized images and locked files are preserved. A new update
cannot overwrite an unresolved record. The startup check retries a busy lock
through the existing poll timer for at most 90 ticks, without repeatedly
hashing the executable while the lock is busy.

## Manual recovery

Before closing the application, the updater creates a verified recovery helper
beside the installation, named `<executable>.update-recovery.<transaction-id>.exe`.
If the executable is missing, its own startup cannot run. In that case, or
when the journal remains unresolved, inspect `<executable>.update-state` and
preserve the journal and all backup files.

Close OpenTaskbar first. In a trusted installation directory, run the matching
recovery helper with `--recover="<absolute path to executable>"`. The helper
checks its location and digest against the journal, verifies the backup, and
refuses to overwrite an unrecognized image. It launches the restored image and
requires the same dock readiness acknowledgement before recording RolledBack.
An exit code of 4 indicates a lock conflict, 8 indicates unresolved recovery,
and 10 indicates that a suitable desktop token could not be obtained. If the
installation directory requires elevation, use an authorized administrator.
The helper uses the interactive user's non-elevated token for the desktop
application. If the token or privileges are unavailable, recovery stops.

The journal is a local integrity record and does not authenticate an
untrusted installation directory. If the helper, journal or backup may have
been modified by another party, use a trusted installer or verified release
instead. Preserve unknown files for inspection. A protected installation can
require administrator access to write the terminal journal or reclaim files.

## Display profiles and recovery

The main dock remains the owner of global hotkeys and native taskbar
replacement even when a saved secondary profile requests Disabled. Secondary
profiles are applied only to a confirmed stable display identity. When CCD
identity is temporarily unavailable, legacy global display settings apply
and saved profiles remain untouched. Existing widget placement rules select
the dock or Dynamic Island. An optional secondary dock can receive the main
dock's trailing widgets that exceed its available resting width. Routing is
temporary and preserves the saved placements. If the target is unavailable,
or if the destination also overflows, the existing compaction and scrolling
behavior remains available. Widgets are not moved automatically into the island.
