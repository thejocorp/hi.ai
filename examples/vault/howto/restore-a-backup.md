---
line: Restore readings from the nightly copy of the database file.
overview: Stop the logger, copy the newest file from the backup folder over data/tidewatch.db, then start the logger again. Readings taken since that backup are lost, so note the time first.
---
# Restore a backup

Stop the logger first, otherwise it keeps the old file open. Pick the newest file in `backups/`, check its
size is not zero, and copy it over `data/tidewatch.db`. Start the logger. Open the chart for the last day to
confirm the gap is only the hours since the backup.
