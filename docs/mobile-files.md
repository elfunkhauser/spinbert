# Mobile file dialogs

Spinbert uses the same FIT, ZWO and SQLite code on phones and desktops. Mobile commands open documents through the native file picker and filesystem plugin. Android can read and write document-provider `content://` URIs. iOS accesses file URLs through the Files provider and releases the security scope after use. On Android, document providers may supply an opaque URI, so Spinbert displays a default filename in that case.

Workout imports use the same size limits and format validation on every platform. For mobile backup, Spinbert creates a SQLite snapshot in the private app cache. For restore, Spinbert stages the selected document in the private cache before handing it to the existing restore validator. Restore rejects backups larger than 1 GiB.

On iOS, Spinbert writes each export to the private app cache before Files copies it to the chosen destination. On Android, Spinbert writes to the selected document directly. If an Android provider reports a write failure, the selected document may be empty or incomplete. Desktop exports replace the destination atomically.

Local Files, iCloud Drive and third-party document providers still need device verification for imports, exports, cancellation and backup/restore.
