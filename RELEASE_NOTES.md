## History

- If a history file read fails partway through, `load_file` leaves your
  existing history unchanged, even without an entry limit.
- Reverting an edit after a joined history range import no longer causes
  `append_new_to_file` to write an imported continuation a second time.
- On Unix, history appends respect the process umask when creating a file
  and leave existing file permissions unchanged. Full writes and truncations
  set permissions directly on the temporary file they created.
