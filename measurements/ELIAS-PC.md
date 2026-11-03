# Measurements: ELIAS-PC

2026-11-03, AMD Ryzen 5 9600X 6-Core Processor, 12 logical cores, 20 s per row, processor load at the start 13–20 %. Measured with `scripts\measure.ps1`.

- **skia-software:** these rows are from a second run at 22:26. In the first run (22:23) the pointer crossed the island during "still", which put that row at 4.2 % of a core.
- **The other rows** are from the first run.
- **Coucou** was measured as it was running, with its island folded.

| What | State | Memory (private WS) | % of one core | % of the CPU |
|---|---|---|---|---|
| Nimbus skia-software | still | 5.6 MB | 0.08 | 0.01 |
| Nimbus skia-software | still, no pointer poll | 5.6 MB | 0 | 0 |
| Nimbus skia-software | idle (breathing) | 5.7 MB | 2.42 | 0.2 |
| Nimbus skia-software | working (arc) | 5.8 MB | 2.66 | 0.22 |
| Nimbus skia-software | waiting (pulse) | 5.7 MB | 2.27 | 0.19 |
| Nimbus skia-software | open, waiting | 7.3 MB | 2.73 | 0.23 |
| Nimbus software | still | 4.6 MB | 0.31 | 0.03 |
| Nimbus software | still, no pointer poll | 4.6 MB | 0.16 | 0.01 |
| Nimbus software | idle (breathing) | 4.6 MB | 5 | 0.42 |
| Nimbus software | working (arc) | 4.6 MB | 1.95 | 0.16 |
| Nimbus software | waiting (pulse) | 4.6 MB | 1.88 | 0.16 |
| Nimbus software | open, waiting | 4.6 MB | 2.42 | 0.2 |
| Nimbus femtovg | still | 105.7 MB | 0.16 | 0.01 |
| Nimbus femtovg | still, no pointer poll | 105.4 MB | 0 | 0 |
| Nimbus femtovg | idle (breathing) | 113.7 MB | 12.11 | 1.01 |
| Nimbus femtovg | working (arc) | 113.3 MB | 12.58 | 1.05 |
| Nimbus femtovg | waiting (pulse) | 113.3 MB | 12.89 | 1.07 |
| Nimbus femtovg | open, waiting | 113.2 MB | 11.64 | 0.97 |
| Coucou (9 processes) | as it runs, folded | 160.9 MB | 0.08 | 0.01 |
