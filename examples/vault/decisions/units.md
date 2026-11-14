---
line: All levels are stored in millimetres as whole numbers.
overview: Water levels are saved in millimetres as integers, never as floats. Charts convert to metres only when drawing. This avoids rounding drift when readings are averaged.
---
# Units

A level of 1.234 m is stored as 1234. Averages are computed on the integers and rounded once at the end.
The chart code divides by 1000 when it draws the axis. No other code converts units.
