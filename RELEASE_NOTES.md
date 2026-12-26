## History

- Reverting an edit to a shared history entry no longer causes
  `append_new_to_file` to write an imported continuation a second time.
- On Unix, history appends respect the process umask when creating a file
  and leave existing file permissions unchanged.
