# Stroke Latency

How long one pointer sample takes to become paint, and what one dab costs, measured by
`crates/editor-core/tests/stroke_latency.rs`. The numbers recorded here were taken before any
optimisation work, so a later change can be compared against something real instead of a guess.

## Running it

```bash
make bench
# or, equivalently
cargo test --release --offline -p imagebear-editor-core --test stroke_latency -- --ignored --nocapture
```

The test is `#[ignore]`d and reports numbers instead of asserting, so it never runs in `make gate`.
Run it in a release build only: a debug build is many times slower and describes nothing a painter
would feel.

## What is measured

- Canvas: 2480 x 3508 (A4 at 300 dpi, 8.7 Mpx), white background.
- Brush: diameter 48, hardness 0.60, flow 0.80, spacing 0.12, Charcoal tip, texture 0.85,
  scatter 0.35, no smoothing, no pressure. Scatter and grain are the per-pixel costs a realistic
  brush adds on top of the dab mask, so they are both switched on.
- `first dab`: `StrokeSession::begin` on an empty page.
- `per sample`: one `continue_to` call along a 600-sample meander across the page, which is what
  the UI thread pays for each pointer event.
- `stroke total`: all 600 samples, with `finish` outside the timed section.
- `per dab`: 300 independent `dab_at` calls at separate spots, so the cost is the dab itself and
  not the path walking around it.
- `idle sample`: 600 one-pixel moves, too short to stamp a dab, which isolates the per-sample
  dispatch overhead.

Everything is single-threaded. Tile allocation on first touch is included, so this is the worst
case an artist meets at the start of a stroke on a fresh page.

## Baseline

Three consecutive runs on the machine below. All times in milliseconds.

| run | first dab | per sample mean | p50 | p95 | max | stroke total | per dab mean | per dab p95 | idle sample mean |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 0.136 | 0.271 | 0.270 | 0.574 | 1.313 | 162.9 | 0.092 | 0.189 | 0.011 |
| 2 | 0.366 | 0.239 | 0.259 | 0.411 | 2.008 | 143.5 | 0.095 | 0.206 | 0.021 |
| 3 | 0.124 | 0.311 | 0.273 | 0.801 | 1.272 | 186.8 | 0.080 | 0.184 | 0.010 |

Machine: AMD Ryzen AI 9 HX 370 (8+16 cores), 30 GiB RAM, Linux 6.18 (CachyOS), rustc 1.100.1,
release build. Run-to-run spread is about 20 percent, mostly allocator and scheduler noise, so
treat any difference smaller than that as noise.

## Reading it

- One sample at 0.24 to 0.31 ms sits well inside a 16.7 ms frame at 60 Hz. The app's compositing
  and texture upload are separate costs this measurement does not include.
- At the mean, the engine absorbs 3,200 to 4,200 samples per second, several times what a tablet
  reports.
- A sample that stamps no dab costs 0.01 to 0.02 ms, so almost all of the per-sample time is the
  dab itself. On this path a 5.76 px dab step works out to roughly two to three dabs per sample,
  and 2.75 x 0.09 ms accounts for the measured per-sample cost.
- The single-digit millisecond maxima are first-touch page faults and allocator growth on a fresh
  page, not steady-state work.

## Keeping it honest

Add a row when you re-measure; do not edit the rows already here. A run that changes behaviour has
to show its numbers next to the baseline, on the same machine, with the same brush.
