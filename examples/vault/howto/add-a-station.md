---
line: Add a new station by creating its folder and one config line.
overview: |
  To add a station, create a folder under stations with its name, add one line to stations.toml with the
  sensor count, and restart the logger. The first reading creates the table rows. Do not rename a station
  later.
---
# Add a station

1. Pick a name in the style from the naming note.
2. Create `stations/<name>/` and leave it empty.
3. Add `<name> = { sensors = 2 }` to `stations.toml`.
4. Restart the logger. The first reading creates the rows.

If the logger refuses to start, check that the name has no capital letters.
