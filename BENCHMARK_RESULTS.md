# Aegis-VX benchmark results

## Crash recovery

- Trials: 10
- Median: 2153.5 ms
- p95: 2249 ms
- Worst: 2249 ms
- Per-trial recovery times: 2050, 2249, 2133, 2218, 2161, 2163, 2146, 2143, 2102, 2248 ms.

## Hang recovery

- Trials: 10
- Median: 39717.5 ms
- p95: 40349 ms
- Worst: 40349 ms
- Per-trial recovery times: 38088, 31580, 39086, 40344, 40342, 40349, 34078, 40342, 39093, 40344 ms.

## Matrix B writer stress

- Writer rows: 2200
- Acknowledged rows: 2181
- Uncertain rows: 19
- Acknowledged values rolled back: 26
- Final counter: 2213

## Matrix C capture timing

- Trials: 20
- Best: 376.469514 ms
- Median: 604.0974155 ms
- p95: 640.008395 ms
- Worst: 671.351811 ms

## Matrix C poll timing

- Running poll: 15000 attempts, 15000 ok, max success gap 76.43405 ms, max attempt interval 47.149043 ms.
- Stopped poll: 15000 attempts, 15000 ok, max success gap 53.375387 ms, max attempt interval 36.894084 ms.

All p95 values use the nearest-rank rule.
