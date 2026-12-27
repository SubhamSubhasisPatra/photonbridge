# Experiments

Each folder isolates one modulation question. All of them use the same
simulated 4K camera (`crates/photon-benchmark/src/sim.rs`) and the real
encoder and decoder; **none of the results are hardware measurements**.

| Folder | Question | Short answer (simulation) |
|---|---|---|
| [`binary/`](binary/) | How small can black/white cells get? | 2 display pixels (3.6 camera pixels) up to blur sigma 1.5; 1 pixel never works |
| [`grayscale/`](grayscale/) | Do more grey levels pay? | No. 4 levels need 3-pixel cells, 8 and 16 levels fail under ordinary blur |
| [`multilevel/`](multilevel/) | 8 colours or 64? | 8 colours at 2-3 pixel cells is the best trade; 64 colours need 4-pixel cells unless the image is very sharp |
| [`visual-mimo/`](visual-mimo/) | How many parallel cells can the camera separate? | Rate grows as 1/cell^2 down to 2 pixels, then collapses |

Run one with `./experiments/<name>/run.sh` (add `--quick` for a short run).
Each writes `results/results.csv`, `results/RESULTS.md` and a chart.

The practical conclusion drawn from them: put the bits into **space and colour
channels, not into amplitude levels**. One bit per colour channel in small
cells beats several bits per channel in large cells, because blur and noise
eat level spacing much faster than they eat cell area. That is why the default
profile is 8 colours in 3-pixel cells.
