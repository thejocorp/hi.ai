---
line: Tidewatch stores readings in one SQLite file.
overview: |
  Tidewatch is a small app that logs harbour water levels. We chose a single SQLite file over a database server
  because one volunteer runs it on a laptop and needs no extra service. Backups are a file copy. Revisit this
  if more than one machine must write at the same time.
---
# Use SQLite

Tidewatch records a water level every ten minutes. At that rate a year is about fifty thousand rows, which
SQLite handles without tuning.

We looked at a server database and rejected it: it adds a service to install, secure and update for a project
with one maintainer. The file lives in the data folder and is copied nightly.

If two machines ever need to write at once, we move to a server database and keep the same table layout.
